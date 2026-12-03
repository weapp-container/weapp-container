impl ControlLedger {
    pub fn new(run_id: String, client_id: String, limits: ControlLimits) -> Result<Self> {
        valid_identifier(&run_id, 128)?;
        valid_identifier(&client_id, 64)?;
        for limit in [limits.normal, limits.cleanup] {
            if limit.max_entries == 0
                || limit.max_entries > 65_536
                || limit.max_bytes < ENTRY_OVERHEAD + MAX_CONTROL_FINAL_BYTES
                || limit.max_bytes > 256 * 1024 * 1024
            {
                return Err(ControlError::Invalid("finite lane limits"));
            }
        }
        Ok(Self {
            run_id,
            client_id,
            normal_highest: WireU64::new(0),
            cleanup_highest: WireU64::new(0),
            entries: BTreeMap::new(),
            limits,
            normal: LaneUsage::default(),
            cleanup: LaneUsage::default(),
            normal_retirement: RetirementState::default(),
            cleanup_retirement: RetirementState::default(),
        })
    }
    pub fn usage(&self, lane: Lane) -> LaneUsage {
        match lane {
            Lane::Normal => self.normal,
            Lane::Cleanup => self.cleanup,
        }
    }
    /// Read-only delivery cleanup gate over both original lanes. An empty
    /// ledger or acknowledged/compacted finals may remain; neither querying
    /// this gate nor dropping a response acknowledges or retires an entry.
    ///
    /// NeverExecuted proves absence of execution, but has no acknowledged
    /// final, so it still blocks delivery cleanup. Queued, executing, prepared,
    /// unacknowledged final and execution-uncertain entries also remain blocked.
    pub fn cleanup_ready(&self) -> bool {
        self.entries.values().all(|entry| {
            matches!(&entry.state, EntryState::Tombstone(tombstone)
                if tombstone.kind == TombstoneKind::FinalCompacted)
        })
    }
    pub fn seen_through(&self, lane: Lane) -> WireU64 {
        match lane {
            Lane::Normal => self.normal_highest,
            Lane::Cleanup => self.cleanup_highest,
        }
    }
    fn lane_mut(&mut self, lane: Lane) -> &mut LaneUsage {
        match lane {
            Lane::Normal => &mut self.normal,
            Lane::Cleanup => &mut self.cleanup,
        }
    }
    fn bind(&self, run_id: &str, bytes: &[u8]) -> Result<BoundRequest> {
        if run_id != self.run_id {
            return Err(ControlError::WrongIdentity);
        }
        if bytes.len() > MAX_CONTROL_REQUEST_BYTES {
            return Err(ControlError::TooLarge);
        }
        let unique: UniqueValue =
            serde_json::from_slice(bytes).map_err(|_| ControlError::Invalid("control request"))?;
        let request: IncomingRequest = serde_json::from_value(unique.0)
            .map_err(|_| ControlError::Invalid("control request envelope"))?;
        if request.version != BROWSER_DEV_VERSION {
            return Err(ControlError::Invalid("version"));
        }
        let prefix = format!("{}:{}-", self.client_id, request.command.lane().namespace());
        let suffix = request
            .request_id
            .strip_prefix(&prefix)
            .ok_or(ControlError::WrongIdentity)?;
        let serial = suffix
            .parse::<u64>()
            .map_err(|_| ControlError::Invalid("request serial"))?;
        if serial == 0 || serial.to_string() != suffix {
            return Err(ControlError::Invalid("canonical positive request serial"));
        }
        let mut nodes = 0;
        check_json(&request.payload, 0, &mut nodes)?;
        // Decode now, before reserving capacity or advancing high-water. Full
        // coordinator authority/receipt validation still belongs to owner loop.
        decode_payload(request.command, request.payload.clone())?;
        let payload_bytes =
            encode_bounded(&CanonicalValue(&request.payload), MAX_CONTROL_REQUEST_BYTES)?;
        let payload_sha256 = container_ir::hex_digest(&payload_bytes);
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct CanonicalRequest<'a> {
            version: &'static str,
            request_id: &'a str,
            command: ControlCommand,
            payload: CanonicalValue<'a>,
        }
        let canonical = encode_bounded(
            &CanonicalRequest {
                version: BROWSER_DEV_VERSION,
                request_id: &request.request_id,
                command: request.command,
                payload: CanonicalValue(&request.payload),
            },
            MAX_CONTROL_REQUEST_BYTES,
        )?;
        Ok(BoundRequest {
            identity: ControlIdentity {
                version: BROWSER_DEV_VERSION,
                run_id: self.run_id.clone(),
                request_id: request.request_id,
                command: request.command,
                payload_sha256,
                serial: WireU64::new(serial),
            },
            canonical: Arc::from(canonical),
        })
    }
    /// New admission or exact retained replay. Conflicts/retired misses never
    /// enqueue, advance high-water, mint owner IDs or allocate another owner.
    pub fn admit(&mut self, run_id: &str, bytes: &[u8]) -> Result<ControlLookup> {
        let request = self.bind(run_id, bytes)?;
        let serial = request.identity.serial.get();
        let lane = request.identity.command.lane();
        let key = (lane, serial);
        if let Some(entry) = self.entries.get(&key) {
            if entry.request.identity != request.identity
                || entry.request.canonical != request.canonical
            {
                return Err(ControlError::Conflict);
            }
            return Ok(entry.lookup());
        }
        if serial <= self.seen_through(lane).get() {
            return Err(ControlError::RetiredOrUnseen);
        }
        let limit = match lane {
            Lane::Normal => self.limits.normal,
            Lane::Cleanup => self.limits.cleanup,
        };
        let usage = self.usage(lane);
        let charge = ENTRY_OVERHEAD + request.canonical.len() + MAX_CONTROL_FINAL_BYTES;
        if usage.entries >= limit.max_entries
            || usage
                .bytes
                .checked_add(charge)
                .is_none_or(|n| n > limit.max_bytes)
        {
            return Err(ControlError::Capacity);
        }
        let receipt = request.queued();
        self.entries.insert(
            key,
            Entry {
                request,
                state: EntryState::Queued,
                charge,
            },
        );
        match lane {
            Lane::Normal => self.normal_highest = WireU64::new(serial),
            Lane::Cleanup => self.cleanup_highest = WireU64::new(serial),
        };
        let usage = self.lane_mut(lane);
        usage.entries += 1;
        usage.bytes += charge;
        Ok(ControlLookup::Queued(receipt))
    }
    /// Exact replay lookup is read-only and cannot admit an unseen command.
    pub fn lookup(&self, run_id: &str, bytes: &[u8]) -> Result<ControlLookup> {
        let request = self.bind(run_id, bytes)?;
        let entry = self
            .entries
            .get(&(
                request.identity.command.lane(),
                request.identity.serial.get(),
            ))
            .ok_or(ControlError::RetiredOrUnseen)?;
        if entry.request.identity != request.identity
            || entry.request.canonical != request.canonical
        {
            return Err(ControlError::Conflict);
        }
        Ok(entry.lookup())
    }
    fn exact(&self, identity: &ControlIdentity) -> Result<&Entry> {
        if identity.run_id != self.run_id {
            return Err(ControlError::WrongIdentity);
        }
        let entry = self
            .entries
            .get(&(identity.command.lane(), identity.serial.get()))
            .ok_or(ControlError::RetiredOrUnseen)?;
        if entry.request.identity != *identity {
            return Err(ControlError::Conflict);
        }
        Ok(entry)
    }
    pub fn begin(&mut self, identity: &ControlIdentity) -> Result<BegunControl> {
        let entry = self.exact(identity)?;
        if !matches!(entry.state, EntryState::Queued) {
            return Err(ControlError::NotQueued);
        }
        let operation = entry.request.decode()?;
        self.entries
            .get_mut(&(identity.command.lane(), identity.serial.get()))
            .expect("checked exact entry")
            .state = EntryState::Executing;
        Ok(BegunControl {
            ticket: ExecutionTicket {
                identity: identity.clone(),
            },
            operation,
        })
    }
    fn final_bytes(
        &self,
        identity: &ControlIdentity,
        final_value: &FinalDraft,
    ) -> Result<Arc<Vec<u8>>> {
        if final_value.snapshot.version != BROWSER_DEV_VERSION
            || final_value.snapshot.run_id != self.run_id
        {
            return Err(ControlError::WrongIdentity);
        }
        let (status, result, error) = match &final_value.outcome {
            FinalOutcome::Ok(boxed) => {
                let value = boxed.as_ref();
                if !value.matches(identity.command) {
                    return Err(ControlError::Invalid("command/result pairing"));
                }
                if let ControlResult::IssueActivation(permit) = value {
                    if permit.control_revision != final_value.snapshot.control_revision {
                        return Err(ControlError::Invalid("permit/final revision"));
                    }
                }
                if let ControlResult::Snapshot(snapshot) = value {
                    if encode_bounded(snapshot, MAX_CONTROL_FINAL_BYTES)?
                        != encode_bounded(&final_value.snapshot, MAX_CONTROL_FINAL_BYTES)?
                    {
                        return Err(ControlError::Invalid("snapshot result projection"));
                    }
                }
                ("ok", Some(value), None)
            }
            FinalOutcome::Error(value) => {
                value.validate()?;
                ("error", None, Some(value))
            }
        };
        Ok(Arc::new(encode_bounded(
            &FinalEnvelope {
                version: BROWSER_DEV_VERSION,
                request_id: &identity.request_id,
                command: identity.command,
                status,
                snapshot: &final_value.snapshot,
                result,
                error,
            },
            MAX_CONTROL_FINAL_BYTES,
        )?))
    }
    /// Optional preflight while the caller still owns uncommitted candidate work.
    /// Normal trusted coordinator DTOs are bounded far below the reserved final
    /// cap; this also fails closed if future DTO growth violates that boundary.
    pub fn prepare_final(
        &mut self,
        ticket: &ExecutionTicket,
        final_value: FinalDraft,
    ) -> Result<PreparedFinal> {
        if !matches!(self.exact(&ticket.identity)?.state, EntryState::Executing) {
            return Err(ControlError::NotExecuting);
        }
        let bytes = self.final_bytes(&ticket.identity, &final_value)?;
        self.entries
            .get_mut(&(ticket.identity.command.lane(), ticket.identity.serial.get()))
            .expect("checked execution")
            .state = EntryState::Prepared(bytes);
        Ok(PreparedFinal {
            ticket: ticket.clone(),
        })
    }
    /// Retain before emitting any HTTP/SSE response. The returned Arc and all
    /// exact replays reference the same immutable bytes, including old snapshot.
    pub fn commit_prepared_final(&mut self, prepared: PreparedFinal) -> Result<Arc<Vec<u8>>> {
        self.commit_retained_final(&prepared.ticket)
    }
    /// Recover a lost PreparedFinal token using the exact original execution
    /// ticket. Only the already serialized bytes can commit; no mutation is
    /// decoded or executed again and an executing/uncertain slot is refused.
    pub fn commit_retained_final(&mut self, ticket: &ExecutionTicket) -> Result<Arc<Vec<u8>>> {
        let identity = &ticket.identity;
        let EntryState::Prepared(bytes) = &self.exact(identity)?.state else {
            return Err(ControlError::NotExecuting);
        };
        let bytes = Arc::clone(bytes);
        self.replace_state(identity, EntryState::Final(Arc::clone(&bytes)));
        Ok(bytes)
    }
    pub fn finish(
        &mut self,
        ticket: &ExecutionTicket,
        final_value: FinalDraft,
    ) -> Result<Arc<Vec<u8>>> {
        let prepared = self.prepare_final(ticket, final_value)?;
        self.commit_prepared_final(prepared)
    }
    /// Caller-provided expiry/cancel, only while never executed. A serialization
    /// failure still seals a never-executed tombstone; late begin cannot mutate.
    pub fn cancel_queued(
        &mut self,
        identity: &ControlIdentity,
        snapshot: CoordinatorSnapshot,
        error: ErrorFact,
    ) -> Result<Arc<Vec<u8>>> {
        error.validate()?;
        if error.code != "ERR_CANCELLED" && error.code != "ERR_TIMEOUT" {
            return Err(ControlError::Invalid("queue cancel code"));
        }
        if !matches!(self.exact(identity)?.state, EntryState::Queued) {
            return Err(ControlError::NotQueued);
        }
        let bytes = self.final_bytes(
            identity,
            &FinalDraft {
                snapshot,
                outcome: FinalOutcome::Error(error.clone()),
            },
        );
        match bytes {
            Ok(bytes) => {
                self.replace_state(identity, EntryState::Final(Arc::clone(&bytes)));
                Ok(bytes)
            }
            Err(failure) => {
                self.replace_state(
                    identity,
                    EntryState::Tombstone(ControlTombstone {
                        identity: identity.clone(),
                        kind: TombstoneKind::NeverExecuted,
                        error,
                        final_sha256: None,
                    }),
                );
                Err(failure)
            }
        }
    }
    /// No retry transition exists. A timeout after begin may be uncertain; only
    /// exact late finish while still Executing may produce a final. Once sealed
    /// uncertain, reconciliation is external and can never create a new owner.
    pub fn mark_uncertain(&mut self, ticket: &ExecutionTicket, error: ErrorFact) -> Result<()> {
        error.validate()?;
        if !matches!(self.exact(&ticket.identity)?.state, EntryState::Executing) {
            return Err(ControlError::NotExecuting);
        }
        self.replace_state(
            &ticket.identity,
            EntryState::Tombstone(ControlTombstone {
                identity: ticket.identity.clone(),
                kind: TombstoneKind::ExecutionUncertain,
                error,
                final_sha256: None,
            }),
        );
        Ok(())
    }
    fn replace_state(&mut self, identity: &ControlIdentity, state: EntryState) {
        let entry = self
            .entries
            .get_mut(&(identity.command.lane(), identity.serial.get()))
            .expect("caller checked exact entry");
        let retained = match &state {
            EntryState::Final(bytes) => bytes.len(),
            EntryState::Tombstone(_) => 0,
            _ => MAX_CONTROL_FINAL_BYTES,
        };
        let charge = ENTRY_OVERHEAD + entry.request.canonical.len() + retained;
        let old = entry.charge;
        entry.charge = charge;
        entry.state = state;
        let usage = self.lane_mut(identity.command.lane());
        usage.bytes = usage.bytes - old + charge;
    }
    /// Bind an authenticated client's original request without a second identity
    /// store. The client must first retain and adopt the exact raw final for its
    /// lifetime; transport delivery alone is never an acknowledgement.
    ///
    /// Retries match the original compacted tombstone's SHA. This method does
    /// not retire entries: high-water alone cannot verify a retired final hash.
    pub fn acknowledge_final(
        &mut self,
        authenticated_run_id: &str,
        original_request_bytes: &[u8],
        exact_raw_final_sha256: &str,
    ) -> Result<FinalAckOutcome> {
        let request = self.bind(authenticated_run_id, original_request_bytes)?;
        if exact_raw_final_sha256.len() != 64
            || !exact_raw_final_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err(ControlError::Invalid(
                "canonical final acknowledgement SHA-256",
            ));
        }
        let entry = self.exact(&request.identity)?;
        if entry.request.canonical != request.canonical {
            return Err(ControlError::Conflict);
        }
        match &entry.state {
            EntryState::Final(_) => {}
            EntryState::Tombstone(tombstone)
                if tombstone.kind == TombstoneKind::FinalCompacted
                    && tombstone.final_sha256.as_deref() == Some(exact_raw_final_sha256) =>
            {
                return Ok(FinalAckOutcome::AlreadyCompacted);
            }
            _ => return Err(ControlError::AckMismatch),
        }
        // Do not use lookup(): its cloned Final Arc would itself prevent the
        // original compact_final strong-count barrier from ever succeeding.
        self.compact_final(&FinalAcknowledgement {
            identity: request.identity,
            final_sha256: exact_raw_final_sha256.to_owned(),
        })?;
        Ok(FinalAckOutcome::Compacted)
    }

    /// Only call after an authenticated, exact client acknowledgement that its
    /// immutable final is durably retained for this client lifetime. Disconnect,
    /// SSE delivery, timeout and a newer snapshot are never acknowledgements.
    pub fn compact_final(&mut self, ack: &FinalAcknowledgement) -> Result<()> {
        let entry = self.exact(&ack.identity)?;
        let EntryState::Final(bytes) = &entry.state else {
            return Err(ControlError::AckMismatch);
        };
        // A pending HTTP response can retain the same body after server/client
        // acknowledgement. Do not free its byte charge while it is borrowed.
        if Arc::strong_count(bytes) != 1 {
            return Err(ControlError::Capacity);
        }
        let digest = container_ir::hex_digest(bytes.as_slice());
        if digest != ack.final_sha256 {
            return Err(ControlError::AckMismatch);
        }
        self.replace_state(
            &ack.identity,
            EntryState::Tombstone(ControlTombstone {
                identity: ack.identity.clone(),
                kind: TombstoneKind::FinalCompacted,
                error: ErrorFact::new(
                    "ERR_CANCELLED",
                    "exact acknowledged final compacted; never replay mutation",
                )?,
                final_sha256: Some(digest),
            }),
        );
        Ok(())
    }
    /// Atomically forget one acknowledged prefix. Cursor and latest exact
    /// transaction survive independently of admission high-water. Numeric gaps
    /// below high-water are already permanently inadmissible, never new work.
    pub fn retire_prefix(
        &mut self,
        authenticated_run_id: &str,
        request: &ControlRetirementRequest,
    ) -> Result<ControlRetirementReply> {
        if authenticated_run_id != self.run_id {
            return Err(ControlError::WrongIdentity);
        }
        request.validate()?;
        let state = match request.lane {
            Lane::Normal => &self.normal_retirement,
            Lane::Cleanup => &self.cleanup_retirement,
        };
        if let Some((original, reply)) = &state.latest {
            if original == request {
                return Ok(reply.clone());
            }
        }
        if request.previous_through.get() != state.through {
            return Err(ControlError::RetiredOrUnseen);
        }
        let through = request.through_serial.get();
        if through > self.seen_through(request.lane).get() {
            return Err(ControlError::RetiredOrUnseen);
        }
        let lane_name = match request.lane {
            Lane::Normal => "normal",
            Lane::Cleanup => "cleanup",
        };
        let mut digest = Sha256::new();
        digest.update(format!(
            "weapp-control-retirement-v1\n{}\n{}\n{lane_name}\n{}\n{through}\n",
            self.run_id,
            self.client_id,
            request.previous_through.get(),
        ));
        let mut keys = Vec::with_capacity(MAX_CONTROL_RETIREMENT_ENTRIES);
        for (&key, entry) in self
            .entries
            .range((request.lane, request.previous_through.get() + 1)..=(request.lane, through))
        {
            if keys.len() == MAX_CONTROL_RETIREMENT_ENTRIES {
                return Err(ControlError::TooLarge);
            }
            let EntryState::Tombstone(tombstone) = &entry.state else {
                return Err(ControlError::AckMismatch);
            };
            let Some(final_sha256) = tombstone
                .final_sha256
                .as_deref()
                .filter(|_| tombstone.kind == TombstoneKind::FinalCompacted)
            else {
                return Err(ControlError::AckMismatch);
            };
            digest.update(format!(
                "{}:{final_sha256}\n",
                entry.request.identity.request_id
            ));
            keys.push(key);
        }
        if keys.last().map(|key| key.1) != Some(through) {
            return Err(ControlError::RetiredOrUnseen);
        }
        if container_ir::hex_encode(&digest.finalize()) != request.prefix_sha256 {
            return Err(ControlError::AckMismatch);
        }
        let reply = ControlRetirementReply {
            version: BROWSER_DEV_VERSION,
            run_id: self.run_id.clone(),
            client_id: self.client_id.clone(),
            lane: request.lane,
            previous_through: request.previous_through,
            through_serial: request.through_serial,
            prefix_sha256: request.prefix_sha256.clone(),
            retired_count: keys.len(),
            outcome: "retired",
        };
        // Bound both retained wire projections before deleting a single entry.
        // Two lanes reserve at most four <=4 KiB projections, independently of
        // the mutation ledger's reclaimed byte and entry charges.
        encode_bounded(request, MAX_CONTROL_RETIREMENT_BYTES)?;
        encode_bounded(&reply, MAX_CONTROL_RETIREMENT_BYTES)?;
        let mut reclaimed = 0;
        for key in &keys {
            reclaimed += self
                .entries
                .remove(key)
                .expect("preflighted prefix entry")
                .charge;
        }
        let usage = self.lane_mut(request.lane);
        usage.entries -= keys.len();
        usage.bytes -= reclaimed;
        let state = match request.lane {
            Lane::Normal => &mut self.normal_retirement,
            Lane::Cleanup => &mut self.cleanup_retirement,
        };
        state.through = through;
        state.latest = Some((request.clone(), reply.clone()));
        Ok(reply)
    }

    pub fn retired_through(&self, lane: Lane) -> WireU64 {
        WireU64::new(match lane {
            Lane::Normal => self.normal_retirement.through,
            Lane::Cleanup => self.cleanup_retirement.through,
        })
    }

    /// Free an already acknowledged final tombstone. High-water persists, so a
    /// forgotten old ID (even with a new payload) is refused, never new work.
    /// ExecutionUncertain/NeverExecuted tombstones have no such retirement path.
    pub fn retire_compacted(&mut self, identity: &ControlIdentity) -> Result<()> {
        if !matches!(&self.exact(identity)?.state,
            EntryState::Tombstone(value) if value.kind == TombstoneKind::FinalCompacted)
        {
            return Err(ControlError::AckMismatch);
        }
        let entry = self
            .entries
            .remove(&(identity.command.lane(), identity.serial.get()))
            .expect("checked exact entry");
        let usage = self.lane_mut(identity.command.lane());
        usage.entries -= 1;
        usage.bytes -= entry.charge;
        Ok(())
    }
}

impl StaticRuntimeStore {
    pub(crate) fn new() -> Result<Self, StoreFailure> {
        Self::with_source_policy(false, false)
    }

    pub(crate) fn with_sources() -> Result<Self, StoreFailure> {
        Self::with_source_policy(true, false)
    }

    pub(crate) fn with_stages() -> Result<Self, StoreFailure> {
        Self::with_source_policy(true, true)
    }

    fn with_source_policy(managed: bool, stages: bool) -> Result<Self, StoreFailure> {
        let store = NEXT_STORE
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| StoreFailure::Invariant("store identity space exhausted"))?;
        let mut entries = Vec::new();
        let runtime_slots = if managed { 1 } else { MAX_NAMESPACES };
        entries
            .try_reserve_exact(runtime_slots)
            .map_err(|_| StoreFailure::Invariant("cannot reserve cleanup entry array"))?;
        for _ in 0..runtime_slots {
            entries.push(None);
        }
        let mut store = Self {
            ledger: Ledger {
                store,
                next_serial: 0,
                used: Capacity::default(),
                limit: if stages {
                    STAGE_LIMIT
                } else if managed {
                    SOURCE_LIMIT
                } else {
                    LIMIT
                },
            },
            entries,
            sources: None,
            source_root: None,
            stages: if stages {
                Some(stage_store::StageStore::new()?)
            } else {
                None
            },
        };
        if managed {
            store.source_root = Some(
                store
                    .ledger
                    .reserve_source(SOURCE_ROOT_CHARGE)
                    .map_err(|_| StoreFailure::Invariant("source root admission rejected"))?,
            );
        }
        Ok(store)
    }

    pub(crate) fn source_root_policy(&self) -> Option<Capacity> {
        self.source_root
            .as_ref()
            .map(|reservation| reservation.remaining)
    }

    pub(crate) fn capacity(&self) -> (Capacity, Capacity) {
        (self.ledger.used, self.ledger.limit)
    }

    pub(crate) fn install_sources(
        &mut self,
        root: PathBuf,
        run: String,
        compiler: String,
    ) -> io::Result<()> {
        if self.source_root.is_none() || self.sources.is_some() {
            return Err(io::Error::other(
                "source policy was not admitted or already installed",
            ));
        }
        self.sources = Some(source_credit::SourceCredits::new(root, run, compiler)?);
        Ok(())
    }

    fn sources(&self) -> io::Result<&source_credit::SourceCredits> {
        self.sources
            .as_ref()
            .ok_or_else(|| io::Error::other("source registry not installed"))
    }
    fn sources_mut(&mut self) -> io::Result<&mut source_credit::SourceCredits> {
        self.sources
            .as_mut()
            .ok_or_else(|| io::Error::other("source registry not installed"))
    }
    pub(crate) fn issue_raw(&mut self) -> Result<NamespaceId, Box<SourceStartRejection>> {
        self.sources
            .as_mut()
            .expect("admitted source registry")
            .issue_raw(&mut self.ledger)
    }
    pub(crate) fn source_status(&self) -> io::Result<Option<CreditStatus>> {
        self.sources()?.read_status()
    }
    pub(crate) fn accept_raw(&mut self, status: &CreditStatus) -> io::Result<NamespaceId> {
        self.sources_mut()?.accept_raw_status(status)
    }
    pub(crate) fn source_borrow(&mut self, id: NamespaceId) -> io::Result<SourceInputLease> {
        self.sources_mut()?.borrow(id)
    }
    pub(crate) fn portable_input(&mut self, id: NamespaceId) -> io::Result<PortableInputLease> {
        self.sources_mut()?.borrow_portable(id)
    }
    pub(crate) fn start_source_pack(
        &mut self,
        intent: PackStart,
        input: PackSourceInput,
    ) -> Result<NamespaceId, Box<SourceStartRejection>> {
        self.sources
            .as_mut()
            .expect("admitted source registry")
            .start_pack(&mut self.ledger, intent, input)
    }
    pub(crate) fn poll_source_pack(&mut self, id: NamespaceId) -> io::Result<SourceStep> {
        self.sources
            .as_mut()
            .ok_or_else(|| io::Error::other("source registry not installed"))?
            .poll_pack(&mut self.ledger, id)
    }
    pub(crate) fn source_report(
        &self,
        id: NamespaceId,
    ) -> io::Result<&crate::dev::PortablePackReport> {
        self.sources()?.portable_report(id)
    }
    pub(crate) fn source_step(&self, id: NamespaceId) -> io::Result<SourceStep> {
        self.sources()?.step(id)
    }
    pub(crate) fn source_diagnostic(&self, id: NamespaceId) -> io::Result<Option<&str>> {
        self.sources()?.diagnostic(id)
    }
    pub(crate) fn retire_source(&mut self, id: NamespaceId) -> io::Result<()> {
        self.sources_mut()?.retire(id)
    }
    pub(crate) fn cleanup_source(&mut self, id: NamespaceId) -> io::Result<SourceStep> {
        self.sources
            .as_mut()
            .ok_or_else(|| io::Error::other("source registry not installed"))?
            .cleanup(&mut self.ledger, id)
    }
    pub(crate) fn source_ids(&self) -> Vec<NamespaceId> {
        self.sources
            .as_ref()
            .map_or_else(Vec::new, |source| source.ids())
    }
    pub(crate) fn spawn_source_watcher(
        &mut self,
        command: &mut std::process::Command,
    ) -> io::Result<()> {
        self.sources_mut()?.spawn_watcher(command)
    }
    pub(crate) fn source_stdout(&mut self) -> Option<std::process::ChildStdout> {
        self.sources.as_mut()?.take_watcher_stdout()
    }
    pub(crate) fn source_stderr(&mut self) -> Option<std::process::ChildStderr> {
        self.sources.as_mut()?.take_watcher_stderr()
    }
    pub(crate) fn poll_source_watcher(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        self.sources_mut()?.poll_watcher()
    }
    pub(crate) fn stop_source_watcher(&mut self) -> io::Result<bool> {
        match self.sources.as_mut() {
            Some(source) => source.try_stop_watcher(),
            None => Ok(true),
        }
    }

    pub(crate) fn start_stage(
        &mut self,
        config: ArtifactJobConfig,
        input: StageStartInput,
    ) -> Result<(NamespaceId, Step), Box<StageStartRejection>> {
        match self.stages.as_mut() {
            Some(stages) => stages.start(&mut self.ledger, config, input),
            None => Err(Box::new(StageStartRejection {
                cause: AdmissionError::InvalidInput,
                config,
                input,
            })),
        }
    }

    pub(crate) fn poll_stage(&mut self, id: NamespaceId) -> Result<Step, AccessError> {
        self.stages
            .as_mut()
            .ok_or(AccessError::UnknownNamespace)?
            .poll(&mut self.ledger, id)
    }

    pub(crate) fn stage_artifact(
        &self,
        id: NamespaceId,
    ) -> Result<&crate::browser_dev_coordinator::StageArtifact, AccessError> {
        self.stages
            .as_ref()
            .ok_or(AccessError::UnknownNamespace)?
            .artifact(id)
    }

    pub(crate) fn stage_resource(
        &mut self,
        id: NamespaceId,
        path: &str,
    ) -> Result<Option<StageBodyLease>, AccessError> {
        self.stages
            .as_mut()
            .ok_or(AccessError::UnknownNamespace)?
            .resource(id, path)
    }

    pub(crate) fn retire_stage(&mut self, id: NamespaceId) -> Result<(), AccessError> {
        self.stages
            .as_mut()
            .ok_or(AccessError::UnknownNamespace)?
            .retire(id)
    }

    pub(crate) fn cleanup_stage(&mut self, id: NamespaceId) -> Result<Step, AccessError> {
        self.stages
            .as_mut()
            .ok_or(AccessError::UnknownNamespace)?
            .cleanup(&mut self.ledger, id)
    }

    pub(crate) fn stage_diagnostic(&self, id: NamespaceId) -> Result<Option<String>, AccessError> {
        let stages = self.stages.as_ref().ok_or(AccessError::UnknownNamespace)?;
        if let Some(failure) = stages.construction_failure(id)? {
            return Ok(Some(failure.cause().to_string()));
        }
        Ok(stages.diagnostic(id)?.map(ToString::to_string))
    }

    pub(crate) fn stage_ids(&self) -> Vec<NamespaceId> {
        self.stages
            .as_ref()
            .map_or_else(Vec::new, |stages| stages.ids())
    }

    pub(crate) fn payloads_drained(&self) -> bool {
        self.entries.iter().all(Option::is_none)
            && self
                .stages
                .as_ref()
                .is_none_or(|stages| stages.is_drained())
            && self
                .sources
                .as_ref()
                .is_none_or(|source| source.is_drained())
    }
    /// Caller has removed its actual parent only after tool/body/source drain.
    pub(crate) fn release_source_root(&mut self) -> Result<(), StoreFailure> {
        if !self.payloads_drained() {
            return Err(StoreFailure::Invariant("source parent still borrowed"));
        }
        if let Some(token) = self.source_root.take() {
            if let Err(token) = self.ledger.refund(token) {
                self.source_root = Some(token);
                return Err(StoreFailure::Invariant("source parent refund rejected"));
            }
        }
        self.sources = None;
        Ok(())
    }

    fn index(&self, id: NamespaceId) -> Result<usize, AccessError> {
        self.entries
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|entry| entry.id == id))
            .ok_or(AccessError::UnknownNamespace)
    }

    /// Validation and aggregate admission precede request Value construction,
    /// actual spawn and every eventual actual.poll result-file allocation.
    /// The selected slot is already the namespace's future cleanup entry.
    pub(crate) fn start_runtime(
        &mut self,
        config: ArtifactJobConfig,
        input: RetainRuntimeInput,
    ) -> Result<(NamespaceId, Step), Box<StartRejection>> {
        if !input.validate(&config) {
            return Err(Box::new(StartRejection {
                cause: AdmissionError::InvalidInput,
                config,
                input,
            }));
        }
        let Some(index) = self.entries.iter().position(Option::is_none) else {
            return Err(Box::new(StartRejection {
                cause: AdmissionError::Capacity,
                config,
                input,
            }));
        };
        let reservation = match self.ledger.reserve() {
            Ok(reservation) => reservation,
            Err(cause) => {
                return Err(Box::new(StartRejection {
                    cause,
                    config,
                    input,
                }))
            }
        };
        let id = reservation.id;
        let charge = Arc::new(NamespaceCharge { reservation });
        let request = input.request();
        let (state, diagnostic, step) = match ArtifactJob::spawn(config, request) {
            Err(actual) => (
                State::Construction(Box::new(ChargedConstructionFailure { actual, charge })),
                None,
                Step::Retiring,
            ),
            Ok(actual) => {
                // These are the exact stored fields/hash computed from bytes
                // written by the actual constructor, without request reread.
                let (request_id, operation, request_sha256) = actual.request_binding();
                let pending = if request_id != input.request_id || operation != "retain-runtime" {
                    Err(ReceiptError::Invalid(
                        "actual request binding differs from bounded input",
                    ))
                } else {
                    PendingRuntimeReceipt::bind(
                        &actual,
                        request_id.to_owned(),
                        request_sha256.to_owned(),
                        input.expected,
                    )
                };
                match pending {
                    Ok(pending) => (
                        State::Running(Box::new(ChargedJob {
                            actual,
                            pending,
                            charge,
                        })),
                        None,
                        Step::Running,
                    ),
                    Err(cause) => (
                        State::RetiringJob(Box::new(RetiringJob {
                            actual,
                            completion: None,
                            charge,
                        })),
                        Some(StoreFailure::Receipt(cause)),
                        Step::Retiring,
                    ),
                }
            }
        };
        self.entries[index] = Some(Entry {
            id,
            state,
            diagnostic,
        });
        Ok((id, step))
    }

    pub(crate) fn diagnostic(&self, id: NamespaceId) -> Result<Option<&StoreFailure>, AccessError> {
        Ok(self.entries[self.index(id)?]
            .as_ref()
            .and_then(|entry| entry.diagnostic.as_ref()))
    }

    pub(crate) fn construction_failure(
        &self,
        id: NamespaceId,
    ) -> Result<Option<&ArtifactConstructionError>, AccessError> {
        let entry = self.entries[self.index(id)?]
            .as_ref()
            .ok_or(AccessError::UnknownNamespace)?;
        Ok(match &entry.state {
            State::Construction(failure) => Some(&failure.actual),
            _ => None,
        })
    }

    pub(crate) fn pins(&self, id: NamespaceId) -> Result<&RuntimePins, AccessError> {
        let entry = self.entries[self.index(id)?]
            .as_ref()
            .ok_or(AccessError::UnknownNamespace)?;
        match &entry.state {
            State::Captured(runtime) => Ok(runtime.receipt.pins()),
            _ => Err(AccessError::NotCaptured),
        }
    }

    /// A shared 64-lease quota covers body and owned runtime input borrowers.
    /// Exclusive store access makes checking and minting one serialized turn.
    /// Concurrent drops can only decrease the count; neither lease exposes a
    /// Clone/Weak path to mint another charge borrower. Bytes stay shared.
    pub(crate) fn resource(
        &mut self,
        id: NamespaceId,
        path: &str,
    ) -> Result<Option<BodyLease>, AccessError> {
        let entry = self.entries[self.index(id)?]
            .as_ref()
            .ok_or(AccessError::UnknownNamespace)?;
        let State::Captured(runtime) = &entry.state else {
            return Err(AccessError::NotCaptured);
        };
        if path.len() > 2048 {
            return Ok(None);
        }
        let Some(body) = runtime.receipt.resource(path) else {
            return Ok(None);
        };
        if Arc::strong_count(&runtime.charge) > MAX_BODY_LEASES {
            return Err(AccessError::BorrowerCapacity);
        }
        Ok(Some(BodyLease {
            body,
            charge: runtime.charge.clone(),
        }))
    }

    /// Move an actual captured runtime input to a pending artifact consumer.
    /// Pins and directory metadata alone cannot construct this capability.
    pub(crate) fn runtime_input(
        &mut self,
        id: NamespaceId,
    ) -> Result<RuntimeInputLease, AccessError> {
        let entry = self.entries[self.index(id)?]
            .as_ref()
            .ok_or(AccessError::UnknownNamespace)?;
        let State::Captured(runtime) = &entry.state else {
            return Err(AccessError::NotCaptured);
        };
        if Arc::strong_count(&runtime.charge) > MAX_BODY_LEASES {
            return Err(AccessError::BorrowerCapacity);
        }
        RuntimeInputLease::from_captured(runtime)
    }

    /// The ONLY managed actual.poll call. Admission is already held in this
    /// entry before poll reads result. No raw completion leaves the store.
    pub(crate) fn poll(&mut self, id: NamespaceId) -> Result<Step, AccessError> {
        let index = self.index(id)?;
        let mut entry = self.entries[index]
            .take()
            .ok_or(AccessError::UnknownNamespace)?;
        let (state, diagnostic, step) = match entry.state {
            State::Running(mut job) => match job.actual.poll() {
                Ok(None) => (State::Running(job), None, Step::Running),
                Err(cause) => {
                    let ChargedJob {
                        actual,
                        pending,
                        charge,
                    } = *job;
                    drop(pending);
                    (
                        State::RetiringJob(Box::new(RetiringJob {
                            actual,
                            completion: None,
                            charge,
                        })),
                        Some(StoreFailure::Job(cause)),
                        Step::Retiring,
                    )
                }
                Ok(Some(completion)) => {
                    // Same terminal turn: compare ACTUAL Arc identities before
                    // retiring the finite slot, while both owners still exist.
                    let transition = if Arc::ptr_eq(job.actual.files(), &completion.files) {
                        self.ledger.retire_process(&mut job.charge)
                    } else {
                        Err(StoreFailure::Invariant(
                            "actual job returned another files owner",
                        ))
                    };
                    let ChargedJob {
                        actual,
                        pending,
                        charge,
                    } = *job;
                    match transition {
                        Err(cause) => {
                            drop(pending);
                            (
                                State::RetiringJob(Box::new(RetiringJob {
                                    actual,
                                    completion: Some(Box::new(completion)),
                                    charge,
                                })),
                                Some(cause),
                                Step::Retiring,
                            )
                        }
                        Ok(()) => {
                            // poll has verified the process-tree barrier. Drop
                            // its extra files/tool borrow BEFORE receipt intake.
                            drop(actual);
                            match pending.accept(completion) {
                                Ok(receipt) => (
                                    State::Captured(Box::new(ChargedRuntime {
                                        receipt: Arc::new(receipt),
                                        charge,
                                    })),
                                    None,
                                    Step::CapturedStatic,
                                ),
                                Err(failure) => {
                                    let (cause, completion) = failure.into_parts();
                                    (
                                        State::Retired(Box::new(RetiredNamespace {
                                            resources: RetiredResources::Completion(Box::new(
                                                completion,
                                            )),
                                            charge,
                                        })),
                                        Some(StoreFailure::Receipt(cause)),
                                        Step::Retiring,
                                    )
                                }
                            }
                        }
                    }
                }
            },
            state => {
                let step = match &state {
                    State::Captured(_) => Step::CapturedStatic,
                    _ => Step::Retiring,
                };
                self.entries[index] = Some(Entry { state, ..entry });
                return Ok(step);
            }
        };
        entry.state = state;
        if diagnostic.is_some() {
            entry.diagnostic = diagnostic;
        }
        self.entries[index] = Some(entry);
        Ok(step)
    }

    /// Stop new resource and runtime input lookup. Existing leases retain the
    /// exact original bytes/receipt and SAME charge through consumer teardown.
    pub(crate) fn retire(&mut self, id: NamespaceId) -> Result<(), AccessError> {
        let index = self.index(id)?;
        let mut entry = self.entries[index]
            .take()
            .ok_or(AccessError::UnknownNamespace)?;
        entry.state = match entry.state {
            State::Captured(runtime) => State::RetiringCaptured(runtime),
            State::Running(job) => {
                let ChargedJob {
                    actual,
                    pending,
                    charge,
                } = *job;
                drop(pending);
                State::RetiringJob(Box::new(RetiringJob {
                    actual,
                    completion: None,
                    charge,
                }))
            }
            other => other,
        };
        self.entries[index] = Some(entry);
        Ok(())
    }

    /// Bounded one-record cleanup operation, outside socket/shared locks.
    /// Retrying a failure never refunds, loses or reconstructs its actual owner.
    pub(crate) fn cleanup(&mut self, id: NamespaceId) -> Result<Step, AccessError> {
        let index = self.index(id)?;
        let mut entry = self.entries[index]
            .take()
            .ok_or(AccessError::UnknownNamespace)?;
        // The previous diagnostic can own serde/IO error strings outside the
        // resources enum. Drop it before cleanup_state can release this
        // namespace's memory charge. An unsuccessful attempt stores its new
        // diagnostic below; history belongs to a separately budgeted sink.
        drop(entry.diagnostic.take());
        let (state, diagnostic) = self.cleanup_state(entry.state);
        let Some(state) = state else {
            return Ok(Step::Released);
        };
        entry.state = state;
        if diagnostic.is_some() {
            entry.diagnostic = diagnostic;
        }
        let step = match &entry.state {
            State::Running(_) => Step::Running,
            State::Captured(_) => Step::CapturedStatic,
            _ => Step::CleanupPending,
        };
        self.entries[index] = Some(entry);
        Ok(step)
    }

    fn cleanup_state(&mut self, state: State) -> (Option<State>, Option<StoreFailure>) {
        match state {
            State::Construction(mut failure) => match failure.actual.retry_cleanup() {
                Ok(true) => {
                    let ChargedConstructionFailure { actual, charge } = *failure;
                    drop(actual); // Config/Files/Job recovery is now empty.
                    self.finish_charge(charge)
                }
                Ok(false) => (Some(State::Construction(failure)), None),
                Err(cause) => (
                    Some(State::Construction(failure)),
                    Some(StoreFailure::Job(cause)),
                ),
            },
            State::RetiringJob(mut job) => {
                match job.actual.shutdown() {
                    Ok(false) => return (Some(State::RetiringJob(job)), None),
                    Err(cause) => {
                        return (
                            Some(State::RetiringJob(job)),
                            Some(StoreFailure::Job(cause)),
                        )
                    }
                    Ok(true) => {}
                }
                if let Err(cause) = self.ledger.retire_process(&mut job.charge) {
                    return (Some(State::RetiringJob(job)), Some(cause));
                }
                let RetiringJob {
                    actual,
                    completion,
                    charge,
                } = *job;
                let files = actual.files().clone();
                drop(actual); // confirmed process barrier; release extra refs.
                let resources = match completion {
                    None => RetiredResources::Files(files),
                    Some(completion) if Arc::ptr_eq(&files, &completion.files) => {
                        drop(files);
                        RetiredResources::Completion(completion)
                    }
                    Some(completion) => RetiredResources::Split {
                        job_files: files,
                        completion,
                    },
                };
                self.cleanup_state(State::Retired(Box::new(RetiredNamespace {
                    resources,
                    charge,
                })))
            }
            State::Retired(mut retired) => {
                // Charge barrier proves every managed body borrower is gone;
                // files barrier below also catches raw legacy files/Weak refs.
                if Arc::get_mut(&mut retired.charge).is_none() {
                    return (Some(State::Retired(retired)), None);
                }
                match retired.resources.cleanup() {
                    Ok(false) => (Some(State::Retired(retired)), None),
                    Err(cause) => (Some(State::Retired(retired)), Some(cause)),
                    Ok(true) => {
                        let RetiredNamespace { resources, charge } = *retired;
                        // IMPORTANT: result Arc<Vec>, request metadata and all
                        // other remaining byte owners drop BEFORE any refund.
                        // cleanup=true by itself is not memory retirement.
                        drop(resources);
                        self.finish_charge(charge)
                    }
                }
            }
            State::RetiringCaptured(mut runtime) => {
                // Receipt fields drop before a lease's charge. The charge
                // barrier therefore waits for the COMPLETE input/body drop,
                // not merely its earlier receipt Arc decrement on another
                // thread, before consuming the original receipt.
                if Arc::get_mut(&mut runtime.charge).is_none() {
                    return (Some(State::RetiringCaptured(runtime)), None);
                }
                let ChargedRuntime { receipt, charge } = *runtime;
                match Arc::try_unwrap(receipt) {
                    Err(receipt) => (
                        Some(State::RetiringCaptured(Box::new(ChargedRuntime {
                            receipt,
                            charge,
                        }))),
                        None,
                    ),
                    Ok(receipt) => {
                        // Captured bodies and raw bundle/report bytes drop
                        // here, before actual files cleanup and any refund.
                        let completion = receipt.into_completion();
                        self.cleanup_state(State::Retired(Box::new(RetiredNamespace {
                            resources: RetiredResources::Completion(Box::new(completion)),
                            charge,
                        })))
                    }
                }
            }
            State::Cleaned(charge) => self.finish_charge(charge),
            State::RefundPending(token) => self.finish_refund(token),
            other => (Some(other), None),
        }
    }

    fn finish_charge(
        &mut self,
        charge: Arc<NamespaceCharge>,
    ) -> (Option<State>, Option<StoreFailure>) {
        match Arc::try_unwrap(charge) {
            Ok(charge) => self.finish_refund(charge.reservation),
            Err(charge) => (
                Some(State::Cleaned(charge)),
                Some(StoreFailure::Invariant("cleaned charge still borrowed")),
            ),
        }
    }

    fn finish_refund(&mut self, token: Reservation) -> (Option<State>, Option<StoreFailure>) {
        match self.ledger.refund(token) {
            Ok(()) => (None, None),
            Err(token) => (
                Some(State::RefundPending(token)),
                Some(StoreFailure::Invariant(
                    "refund rejected; original token retained",
                )),
            ),
        }
    }

    pub(crate) fn is_drained(&self) -> bool {
        self.payloads_drained()
            && self.source_root.is_none()
            && self.ledger.used == Capacity::default()
    }
}

impl Drop for StaticRuntimeStore {
    fn drop(&mut self) {
        if !self.is_drained() {
            // No synthetic refund, close-all, cleanup-by-path or claim that a
            // directory disappeared. Explicit owner-lane drain is mandatory.
            eprintln!(
                "weapp-simulator: static runtime store dropped before explicit cleanup: {:?}",
                self.ledger.used
            );
        }
    }
}

#[cfg(test)]
#[path = "../browser_dev_aggregate_store_tests.rs"]
mod tests;


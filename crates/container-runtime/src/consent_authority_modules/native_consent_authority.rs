impl NativeConsentAuthority {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(AuthorityState::default())))
    }
    fn lock(&self) -> Result<MutexGuard<'_, AuthorityState>> {
        self.0.lock().map_err(|_| ConsentAuthorityError::Poisoned)
    }
    fn owns(&self, owner: &ConsentOwner) -> Result<()> {
        if Weak::ptr_eq(&owner.authority, &Arc::downgrade(&self.0)) {
            Ok(())
        } else {
            Err(ConsentAuthorityError::WrongAuthority)
        }
    }
    pub fn register_owner(
        &self,
        application: TrustedApplication,
        account: HostAccount,
        session_id: String,
    ) -> Result<ConsentOwner> {
        validate_identity(&application, &account)?;
        bounded_text(&session_id, 512)?;
        let scope_id = durable_scope(&application, &account)?;
        let mut state = self.lock()?;
        if state.exhausted {
            return Err(ConsentAuthorityError::Exhausted);
        }
        if state.owners.len() >= LIMIT
            || (!state.scopes.contains_key(&scope_id) && state.scopes.len() >= LIMIT)
        {
            return Err(ConsentAuthorityError::Capacity);
        }
        let revision = next_counter(&mut state, Counter::Owner)?;
        state.scopes.entry(scope_id.clone()).or_default();
        state.owners.insert(
            revision,
            OwnerRecord {
                scope_id: scope_id.clone(),
                active: true,
                retired_drained: false,
                installed: [None; 2],
                cleaned: [None; 2],
                permits: [0; 2],
            },
        );
        for operation in state
            .operations
            .values_mut()
            .filter(|operation| operation.scope_id == scope_id && !terminal(operation.status))
        {
            operation.owners.insert(revision, false);
        }
        Ok(ConsentOwner {
            authority: Arc::downgrade(&self.0),
            revision,
            application,
            account,
            session_id,
            scope_id,
        })
    }
    pub fn owner_is_active(&self, owner: &ConsentOwner) -> bool {
        self.owner_activity(owner).unwrap_or(false)
    }
    /// Errors must remain distinguishable from a retired owner at disclosure.
    pub fn owner_activity(&self, owner: &ConsentOwner) -> Result<bool> {
        self.owns(owner)?;
        let state = self.lock()?;
        Ok(state
            .owners
            .get(&owner.revision)
            .is_some_and(|record| record.active))
    }
    pub fn retire_owner(&self, owner: &ConsentOwner) -> Result<()> {
        self.owns(owner)?;
        let mut state = self.lock()?;
        let record = state
            .owners
            .get_mut(&owner.revision)
            .ok_or(ConsentAuthorityError::RetiredOwner)?;
        record.active = false;
        state
            .observations
            .retain(|_, value| value.stamp.owner.revision != owner.revision);
        state
            .decisions
            .retain(|_, value| value.handle.stamp.owner.revision != owner.revision);
        // Do not remove the record, acknowledge its lane, or zero its permits.
        refresh_operations(&mut state);
        Ok(())
    }
    pub fn acknowledge_retired_owner(&self, owner: &ConsentOwner) -> Result<()> {
        self.owns(owner)?;
        let mut state = self.lock()?;
        let generations = state
            .scopes
            .get(&owner.scope_id)
            .ok_or(ConsentAuthorityError::NotFound)?
            .kinds
            .each_ref()
            .map(|kind| kind.generation);
        let record = state
            .owners
            .get_mut(&owner.revision)
            .ok_or(ConsentAuthorityError::RetiredOwner)?;
        if record.active {
            return Err(ConsentAuthorityError::Conflict);
        }
        if record.permits != [0; 2] {
            return Err(ConsentAuthorityError::NotDrained);
        }
        record.retired_drained = true;
        record.installed = generations.map(Some);
        record.cleaned = generations.map(Some);
        for kind in &mut state
            .scopes
            .get_mut(&owner.scope_id)
            .expect("registered scope")
            .kinds
        {
            // A failed terminal reservation can only be cleared by the real
            // owner close barrier, not by an optimistic live projection ACK.
            kind.terminal_faults.remove(&owner.revision);
        }
        refresh_operations(&mut state);
        prune_retired(&mut state);
        Ok(())
    }
    /// Called by the runtime lane after installing the safe projection and
    /// after actual native resources have completed, never by a guest receipt.
    pub fn acknowledge_owner(
        &self,
        owner: &ConsentOwner,
        kind: ConsentKind,
        generation: StrictU64,
        native_cleanup_complete: bool,
    ) -> Result<()> {
        self.owns(owner)?;
        let mut state = self.lock()?;
        live_owner(&state, owner)?;
        if state.scopes[&owner.scope_id].kinds[kind.index()].generation != generation.get() {
            return Err(ConsentAuthorityError::StaleFence);
        }
        let record = state
            .owners
            .get_mut(&owner.revision)
            .expect("validated owner");
        record.installed[kind.index()] = Some(generation.get());
        if native_cleanup_complete {
            record.cleaned[kind.index()] = Some(generation.get());
        }
        refresh_operations(&mut state);
        Ok(())
    }
    pub fn capture(&self, owner: &ConsentOwner, kind: ConsentKind) -> Result<ConsentStamp> {
        self.owns(owner)?;
        let state = self.lock()?;
        live_owner(&state, owner)?;
        Ok(mint_stamp(&state, owner, kind, Instant::now()))
    }
    pub fn check(&self, stamp: &ConsentStamp) -> Result<()> {
        self.owns(&stamp.owner)?;
        let state = self.lock()?;
        validate_stamp(&state, stamp, true, Instant::now())
    }
    pub fn claim(&self, stamp: &ConsentStamp) -> Result<ConsentPermit> {
        self.owns(&stamp.owner)?;
        let mut state = self.lock()?;
        validate_stamp(&state, stamp, true, Instant::now())?;
        reserve_permit(&mut state, &stamp.owner, stamp.fence.kind)?;
        Ok(ConsentPermit {
            authority: self.0.clone(),
            owner: stamp.owner.revision,
            kind: stamp.fence.kind,
        })
    }
    /// An execution/drain reservation only. It does not authorize disclosure;
    /// every successful delivery must separately pass `check` or `claim` with
    /// its private stamp at the actual delivery linearization point.
    pub fn claim_terminal(&self, owner: &ConsentOwner, kind: ConsentKind) -> Result<ConsentPermit> {
        self.owns(owner)?;
        let mut state = self.lock()?;
        live_owner(&state, owner)?;
        if let Err(error) = reserve_permit(&mut state, owner, kind) {
            let current = &mut state
                .scopes
                .get_mut(&owner.scope_id)
                .expect("registered scope")
                .kinds[kind.index()];
            current.status = AuthorityStatus::Fenced;
            current.terminal_faults.insert(owner.revision);
            return Err(error);
        }
        Ok(ConsentPermit {
            authority: self.0.clone(),
            owner: owner.revision,
            kind,
        })
    }
    pub fn capture_observation(
        &self,
        owner: &ConsentOwner,
        kind: ConsentKind,
        ttl: Duration,
    ) -> Result<ConsentObservation> {
        self.owns(owner)?;
        let now = Instant::now();
        let deadline = capture_deadline(now, ttl)?;
        let mut state = self.lock()?;
        live_owner(&state, owner)?;
        reap_captures(&mut state, now);
        if state.observations.len() >= LIMIT {
            return Err(ConsentAuthorityError::Capacity);
        }
        let id = next_counter(&mut state, Counter::Capture)?;
        let stamp = mint_stamp(&state, owner, kind, now);
        state.observations.insert(
            id,
            ObservationRecord {
                stamp: stamp.clone(),
                deadline,
            },
        );
        Ok(ConsentObservation { id, stamp })
    }
    pub fn initialize(
        &self,
        observation: &ConsentObservation,
        receipt: ConsentState,
    ) -> Result<ConsentFence> {
        self.apply_observation_inner(observation, receipt, true)
    }
    pub fn apply_observation(
        &self,
        observation: &ConsentObservation,
        receipt: ConsentState,
    ) -> Result<ConsentFence> {
        self.apply_observation_inner(observation, receipt, false)
    }
    fn apply_observation_inner(
        &self,
        observation: &ConsentObservation,
        receipt: ConsentState,
        initialize: bool,
    ) -> Result<ConsentFence> {
        self.owns(&observation.stamp.owner)?;
        let now = Instant::now();
        let mut state = self.lock()?;
        let saved = state
            .observations
            .remove(&observation.id)
            .ok_or(ConsentAuthorityError::NotFound)?;
        if saved.deadline <= now {
            return Err(ConsentAuthorityError::Expired);
        }
        validate_stamp(&state, &saved.stamp, false, now)?;
        // A verified observation can shorten an existing grant to zero. Do not
        // return Expired before installing that restriction or recognizing a
        // revision conflict, or another already captured call could disclose.
        let expires_at = receipt_deadline(&saved.stamp, receipt)?;
        let kind = &mut state
            .scopes
            .get_mut(&saved.stamp.owner.scope_id)
            .expect("registered scope")
            .kinds[saved.stamp.fence.kind.index()];
        if initialize {
            if kind.status != AuthorityStatus::Uninitialized
                || kind.revision.is_some()
                || kind.active_operation.is_some()
            {
                return Err(ConsentAuthorityError::Conflict);
            }
            if receipt.granted && saved.stamp.owner.account.principal_id.is_none() {
                return Err(ConsentAuthorityError::NotGranted);
            }
            if receipt.granted && expires_at.is_none_or(|expiry| expiry <= now) {
                return Err(ConsentAuthorityError::Expired);
            }
            kind.revision = Some(receipt.revision.get());
            kind.granted = receipt.granted;
            kind.expires_at = expires_at;
            kind.status = AuthorityStatus::Current;
        } else {
            if kind.status == AuthorityStatus::Uninitialized {
                return Err(ConsentAuthorityError::Uninitialized);
            }
            if kind.active_operation.is_some() || kind.status == AuthorityStatus::Fenced {
                return Err(ConsentAuthorityError::NotGranted);
            }
            if kind.status == AuthorityStatus::ReconciliationRequired {
                return Err(ConsentAuthorityError::ReconciliationRequired);
            }
            if kind.revision != Some(receipt.revision.get()) || kind.granted != receipt.granted {
                kind.status = AuthorityStatus::ReconciliationRequired;
                return Err(ConsentAuthorityError::ReconciliationRequired);
            }
            kind.expires_at = match (kind.expires_at, expires_at) {
                (Some(old), Some(new)) => Some(old.min(new)),
                (old, _) => old,
            };
            if kind.granted && kind.expires_at.is_none_or(|expiry| expiry <= now) {
                return Err(ConsentAuthorityError::Expired);
            }
        }
        Ok(mint_stamp(&state, &saved.stamp.owner, saved.stamp.fence.kind, now).fence)
    }
    pub fn prepare_decision(
        &self,
        stamp: &ConsentStamp,
        call_id: &str,
        decision_id: &str,
        expected_revision: Option<StrictU64>,
        ttl: Duration,
    ) -> Result<ConsentDecisionAttempt> {
        self.owns(&stamp.owner)?;
        bounded_text(call_id, 512)?;
        validate_decision_id(decision_id)?;
        let now = Instant::now();
        let deadline = capture_deadline(now, ttl)?;
        let mut state = self.lock()?;
        validate_stamp(&state, stamp, false, now)?;
        decision_admission(&state, stamp)?;
        if stamp.fence.revision != expected_revision {
            return Err(ConsentAuthorityError::Conflict);
        }
        reap_captures(&mut state, now);
        if let Some(saved) = state.decisions.values().find(|saved| {
            saved.handle.stamp.owner.scope_id == stamp.owner.scope_id
                && saved.handle.stamp.fence.kind == stamp.fence.kind
                && saved.handle.decision_id == decision_id
        }) {
            if saved.handle.call_id == call_id
                && saved.handle.stamp.owner.revision == stamp.owner.revision
                && saved.handle.stamp.fence == stamp.fence
                && saved.result.is_none()
            {
                return Ok(saved.handle.clone());
            }
            return Err(ConsentAuthorityError::Conflict);
        }
        if state.decisions.len() >= LIMIT {
            return Err(ConsentAuthorityError::Capacity);
        }
        let id = next_counter(&mut state, Counter::Capture)?;
        // Expiration is anchored before the UI/backend work, not at receipt.
        let mut captured = stamp.clone();
        captured.captured_at = now;
        let handle = ConsentDecisionAttempt {
            id,
            stamp: captured,
            call_id: call_id.into(),
            decision_id: decision_id.into(),
        };
        state.decisions.insert(
            id,
            DecisionRecord {
                handle: handle.clone(),
                deadline,
                result: None,
            },
        );
        Ok(handle)
    }
    pub fn check_decision(&self, attempt: &ConsentDecisionAttempt) -> Result<()> {
        self.owns(&attempt.stamp.owner)?;
        let state = self.lock()?;
        let saved = state
            .decisions
            .get(&attempt.id)
            .ok_or(ConsentAuthorityError::NotFound)?;
        validate_decision(&state, saved, Instant::now())
    }
    pub fn commit_decision(
        &self,
        attempt: &ConsentDecisionAttempt,
        decision_id: &str,
        revision: StrictU64,
        expires_in: u32,
    ) -> Result<ConsentStamp> {
        self.owns(&attempt.stamp.owner)?;
        let now = Instant::now();
        let mut state = self.lock()?;
        let saved = state
            .decisions
            .get(&attempt.id)
            .ok_or(ConsentAuthorityError::NotFound)?;
        if saved.deadline <= now {
            return Err(ConsentAuthorityError::Expired);
        }
        if saved.handle.decision_id != decision_id {
            return Err(ConsentAuthorityError::Conflict);
        }
        if let Some(result) = &saved.result {
            if result.fence.revision != Some(revision) {
                return Err(ConsentAuthorityError::Conflict);
            }
            validate_stamp(&state, result, true, now)?;
            return Ok(result.clone());
        }
        validate_decision(&state, saved, now)?;
        let stamp = saved.handle.stamp.clone();
        let expected = stamp
            .fence
            .revision
            .ok_or(ConsentAuthorityError::Uninitialized)?
            .get();
        if expected.checked_add(1) != Some(revision.get()) {
            return Err(ConsentAuthorityError::Conflict);
        }
        let expiry = receipt_expiry(
            &stamp,
            ConsentState {
                revision,
                granted: true,
                expires_in,
            },
            now,
        )?;
        let kind = &mut state
            .scopes
            .get_mut(&stamp.owner.scope_id)
            .expect("registered scope")
            .kinds[stamp.fence.kind.index()];
        kind.revision = Some(revision.get());
        kind.granted = true;
        kind.expires_at = expiry;
        let adopted = mint_stamp(&state, &stamp.owner, stamp.fence.kind, stamp.captured_at);
        state
            .decisions
            .get_mut(&attempt.id)
            .expect("registered attempt")
            .result = Some(adopted.clone());
        Ok(adopted)
    }
    pub fn begin_revocation(
        &self,
        owner: &ConsentOwner,
        kind: ConsentKind,
        decision_id: &str,
    ) -> Result<ConsentRevocationAttempt> {
        self.owns(owner)?;
        let mut state = self.lock()?;
        live_owner(&state, owner)?;
        begin_revocation_locked(
            &self.0,
            &mut state,
            &owner.scope_id,
            kind,
            decision_id,
            RevocationRequester::Owner(owner.revision),
        )
    }
    pub fn begin_scope_revocation(
        &self,
        application: &TrustedApplication,
        account: &HostAccount,
        kind: ConsentKind,
        decision_id: &str,
    ) -> Result<ConsentRevocationAttempt> {
        validate_identity(application, account)?;
        validate_decision_id(decision_id)?;
        let scope = durable_scope(application, account)?;
        let mut state = self.lock()?;
        if !state.scopes.contains_key(&scope) {
            if state.scopes.len() >= LIMIT {
                return Err(ConsentAuthorityError::Capacity);
            }
            state.scopes.insert(scope.clone(), Scope::default());
        }
        begin_revocation_locked(
            &self.0,
            &mut state,
            &scope,
            kind,
            decision_id,
            RevocationRequester::Native {
                version: application.version.clone(),
                pack_root: application.pack_root.clone(),
                epoch: account.epoch,
            },
        )
    }
    pub fn commit_revocation(
        &self,
        attempt: &ConsentRevocationAttempt,
        decision_id: &str,
        revision: StrictU64,
    ) -> Result<ConsentOperationReceipt> {
        self.check_operation_authority(attempt)?;
        let mut state = self.lock()?;
        let operation = operation_attempt(&mut state, attempt)?;
        if operation.decision_id != decision_id {
            return Err(ConsentAuthorityError::Conflict);
        }
        if let Some(committed) = operation.backend_revision {
            if committed != revision.get() {
                return Err(ConsentAuthorityError::Conflict);
            }
        } else {
            if terminal(operation.status) || operation.status == ConsentOperationStatus::Failed {
                return Err(ConsentAuthorityError::Conflict);
            }
            if let Some(expected) = operation.expected_revision {
                // Deny has no expectedRevision CAS. Other deny/policy
                // transactions may have advanced the backend in between.
                if revision.get() <= expected {
                    return Err(ConsentAuthorityError::Conflict);
                }
            }
            operation.backend_revision = Some(revision.get());
        }
        let scope_id = operation.scope_id.clone();
        let kind = operation.kind;
        let current = &mut state
            .scopes
            .get_mut(&scope_id)
            .expect("operation scope")
            .kinds[kind.index()];
        if current.revision.is_none_or(|known| revision.get() > known) {
            current.revision = Some(revision.get());
            current.granted = false;
            current.expires_at = None;
            if current.active_operation.is_none() {
                // A verified previously unknown deny cannot be ignored even
                // after a local terminal operation. Fence any unexpected
                // reconciliation gap rather than preserving a newer grant.
                let Some(generation) = current.generation.checked_add(1) else {
                    state.exhausted = true;
                    return Err(ConsentAuthorityError::Exhausted);
                };
                current.generation = generation;
                current.status = AuthorityStatus::ReconciliationRequired;
            }
        }
        refresh_operations(&mut state);
        operation_receipt(&state, attempt.operation_id())
    }
    pub fn fail_revocation(
        &self,
        attempt: &ConsentRevocationAttempt,
        error: &str,
    ) -> Result<ConsentOperationReceipt> {
        self.check_operation_authority(attempt)?;
        bounded_text(error, 4096)?;
        let mut state = self.lock()?;
        let operation = operation_attempt(&mut state, attempt)?;
        if terminal(operation.status) {
            return Err(ConsentAuthorityError::Conflict);
        }
        if operation.status == ConsentOperationStatus::Failed {
            // The first failure is this attempt's terminal error. An ambiguous
            // transport failure does not resolve its backend decision; retry
            // must obtain the same decision's idempotent transaction receipt.
            return operation_receipt(&state, attempt.operation_id());
        }
        operation.status = ConsentOperationStatus::Failed;
        operation.error = Some(error.into());
        operation_receipt(&state, attempt.operation_id())
    }
    pub fn retry_revocation(&self, operation_id: &str) -> Result<ConsentRevocationAttempt> {
        let mut state = self.lock()?;
        let operation = state
            .operations
            .get_mut(operation_id)
            .ok_or(ConsentAuthorityError::NotFound)?;
        if operation.status != ConsentOperationStatus::Failed {
            return Err(ConsentAuthorityError::Conflict);
        }
        let Some(attempt) = operation.attempt.checked_add(1) else {
            state.exhausted = true;
            return Err(ConsentAuthorityError::Exhausted);
        };
        operation.attempt = attempt;
        operation.status = ConsentOperationStatus::Pending;
        operation.error = None;
        let handle = revocation_handle(&self.0, operation_id, operation);
        refresh_operations(&mut state);
        Ok(handle)
    }
    pub fn query_operation(&self, operation_id: &str) -> Result<ConsentOperationReceipt> {
        let mut state = self.lock()?;
        refresh_operations(&mut state);
        operation_receipt(&state, operation_id)
    }
    fn check_operation_authority(&self, attempt: &ConsentRevocationAttempt) -> Result<()> {
        if Weak::ptr_eq(&attempt.authority, &Arc::downgrade(&self.0)) {
            Ok(())
        } else {
            Err(ConsentAuthorityError::WrongAuthority)
        }
    }
}

#[derive(Debug)]
pub struct ConsentPermit {
    authority: Arc<Mutex<AuthorityState>>,
    owner: u64,
    kind: ConsentKind,
}
impl Drop for ConsentPermit {
    fn drop(&mut self) {
        let mut state = match self.authority.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(owner) = state.owners.get_mut(&self.owner) {
            let permits = &mut owner.permits[self.kind.index()];
            if *permits > 0 {
                *permits -= 1;
            } else {
                state.exhausted = true;
            }
        } else {
            state.exhausted = true;
        }
        refresh_operations(&mut state);
        prune_retired(&mut state);
    }
}

fn bounded_text(value: &str, max: usize) -> Result<()> {
    if value.is_empty() || value.len() > max || value.chars().any(char::is_control) {
        Err(ConsentAuthorityError::InvalidInput)
    } else {
        Ok(())
    }
}
fn validate_decision_id(value: &str) -> Result<()> {
    if !(22..=128).contains(&value.len())
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        Err(ConsentAuthorityError::InvalidInput)
    } else {
        Ok(())
    }
}
fn validate_identity(application: &TrustedApplication, account: &HostAccount) -> Result<()> {
    for value in [
        &application.host_app_id,
        &application.tenant_id,
        &application.publisher_id,
        &application.app_id,
        &application.environment,
        &application.version,
    ] {
        bounded_text(value, 512)?;
    }
    if !container_ir::is_sha256(&application.pack_root) {
        return Err(ConsentAuthorityError::InvalidInput);
    }
    if let Some(principal) = &account.principal_id {
        bounded_text(principal, 512)?;
    }
    Ok(())
}
fn durable_scope(application: &TrustedApplication, account: &HostAccount) -> Result<String> {
    let encoded = serde_json::to_vec(&serde_json::json!([
        "consent-scope-v1",
        application.host_app_id,
        application.tenant_id,
        application.publisher_id,
        account.principal_id,
        application.app_id,
        application.environment
    ]))
    .map_err(|_| ConsentAuthorityError::InvalidInput)?;
    Ok(container_ir::hex_digest(&encoded))
}
fn live_owner(state: &AuthorityState, owner: &ConsentOwner) -> Result<()> {
    if state.exhausted {
        return Err(ConsentAuthorityError::Exhausted);
    }
    match state.owners.get(&owner.revision) {
        Some(record) if record.active && record.scope_id == owner.scope_id => Ok(()),
        _ => Err(ConsentAuthorityError::RetiredOwner),
    }
}
fn reserve_permit(
    state: &mut AuthorityState,
    owner: &ConsentOwner,
    kind: ConsentKind,
) -> Result<()> {
    let index = kind.index();
    let total: u64 = state
        .owners
        .values()
        .map(|owner| owner.permits[index])
        .sum();
    if total >= LIMIT as u64 {
        return Err(ConsentAuthorityError::Capacity);
    }
    state
        .owners
        .get_mut(&owner.revision)
        .expect("validated owner")
        .permits[index] += 1;
    Ok(())
}
fn mint_stamp(
    state: &AuthorityState,
    owner: &ConsentOwner,
    kind: ConsentKind,
    now: Instant,
) -> ConsentStamp {
    let authority = &state.scopes[&owner.scope_id].kinds[kind.index()];
    ConsentStamp {
        owner: owner.clone(),
        captured_at: now,
        fence: ConsentFence {
            protocol_version: "1.0".into(),
            scope_id: owner.scope_id.clone(),
            kind,
            generation: authority.generation.into(),
            revision: authority.revision.map(Into::into),
            owner_revision: owner.revision.into(),
        },
    }
}
fn validate_stamp(
    state: &AuthorityState,
    stamp: &ConsentStamp,
    grant: bool,
    now: Instant,
) -> Result<()> {
    live_owner(state, &stamp.owner)?;
    let current = &state.scopes[&stamp.owner.scope_id].kinds[stamp.fence.kind.index()];
    if current.generation != stamp.fence.generation.get()
        || current.revision.map(Into::into) != stamp.fence.revision
    {
        return Err(ConsentAuthorityError::StaleFence);
    }
    if grant {
        match current.status {
            AuthorityStatus::Uninitialized => return Err(ConsentAuthorityError::Uninitialized),
            AuthorityStatus::ReconciliationRequired => {
                return Err(ConsentAuthorityError::ReconciliationRequired)
            }
            AuthorityStatus::Fenced => return Err(ConsentAuthorityError::NotGranted),
            AuthorityStatus::Current => {}
        }
        if !current.granted
            || stamp.owner.account.principal_id.is_none()
            || current.active_operation.is_some()
        {
            return Err(ConsentAuthorityError::NotGranted);
        }
        if current.expires_at.is_none_or(|expiry| expiry <= now) {
            return Err(ConsentAuthorityError::Expired);
        }
    }
    Ok(())
}
fn decision_admission(state: &AuthorityState, stamp: &ConsentStamp) -> Result<()> {
    let kind = &state.scopes[&stamp.owner.scope_id].kinds[stamp.fence.kind.index()];
    if stamp.owner.account.principal_id.is_none() {
        return Err(ConsentAuthorityError::NotGranted);
    }
    match kind.status {
        AuthorityStatus::Uninitialized => Err(ConsentAuthorityError::Uninitialized),
        AuthorityStatus::ReconciliationRequired => {
            Err(ConsentAuthorityError::ReconciliationRequired)
        }
        AuthorityStatus::Fenced => Err(ConsentAuthorityError::NotGranted),
        AuthorityStatus::Current if kind.active_operation.is_none() => Ok(()),
        _ => Err(ConsentAuthorityError::NotGranted),
    }
}
fn validate_decision(state: &AuthorityState, saved: &DecisionRecord, now: Instant) -> Result<()> {
    if saved.deadline <= now {
        return Err(ConsentAuthorityError::Expired);
    }
    if saved.result.is_some() {
        return Err(ConsentAuthorityError::Conflict);
    }
    validate_stamp(state, &saved.handle.stamp, false, now)?;
    decision_admission(state, &saved.handle.stamp)
}
fn capture_deadline(now: Instant, ttl: Duration) -> Result<Instant> {
    if ttl.is_zero() || ttl > MAX_CAPTURE_AGE {
        return Err(ConsentAuthorityError::InvalidInput);
    }
    now.checked_add(ttl)
        .ok_or(ConsentAuthorityError::InvalidInput)
}
fn receipt_expiry(
    stamp: &ConsentStamp,
    receipt: ConsentState,
    now: Instant,
) -> Result<Option<Instant>> {
    let expiry = receipt_deadline(stamp, receipt)?;
    if receipt.granted && expiry.is_none_or(|expiry| expiry <= now) {
        return Err(ConsentAuthorityError::Expired);
    }
    Ok(expiry)
}
fn receipt_deadline(stamp: &ConsentStamp, receipt: ConsentState) -> Result<Option<Instant>> {
    if !receipt.granted {
        return if receipt.expires_in == 0 {
            Ok(None)
        } else {
            Err(ConsentAuthorityError::InvalidInput)
        };
    }
    let expiry = stamp
        .captured_at
        .checked_add(Duration::from_secs(u64::from(receipt.expires_in)))
        .ok_or(ConsentAuthorityError::InvalidInput)?;
    Ok(Some(expiry))
}
enum Counter {
    Owner,
    Capture,
    Operation,
}
fn next_counter(state: &mut AuthorityState, counter: Counter) -> Result<u64> {
    if state.exhausted {
        return Err(ConsentAuthorityError::Exhausted);
    }
    let value = match counter {
        Counter::Owner => &mut state.next_owner,
        Counter::Capture => &mut state.next_capture,
        Counter::Operation => &mut state.next_operation,
    };
    if let Some(next) = value.checked_add(1) {
        *value = next;
        Ok(next)
    } else {
        state.exhausted = true;
        Err(ConsentAuthorityError::Exhausted)
    }
}
fn reap_captures(state: &mut AuthorityState, now: Instant) {
    state.observations.retain(|_, value| value.deadline > now);
    state.decisions.retain(|_, value| value.deadline > now);
}

fn begin_revocation_locked(
    authority: &Arc<Mutex<AuthorityState>>,
    state: &mut AuthorityState,
    scope_id: &str,
    kind: ConsentKind,
    decision_id: &str,
    requester: RevocationRequester,
) -> Result<ConsentRevocationAttempt> {
    validate_decision_id(decision_id)?;
    if state.exhausted {
        return Err(ConsentAuthorityError::Exhausted);
    }
    if let Some((id, operation)) = state
        .operations
        .iter()
        .find(|(_, operation)| operation.decision_id == decision_id)
    {
        if operation.scope_id != scope_id
            || operation.kind != kind
            || operation.requester != requester
        {
            return Err(ConsentAuthorityError::Conflict);
        }
        return Ok(revocation_handle(authority, id, operation));
    }
    if state
        .operations
        .values()
        .filter(|operation| !terminal(operation.status))
        .count()
        >= LIMIT
    {
        // Capacity cannot leave the current grant usable after a failed revoke.
        state
            .scopes
            .get_mut(scope_id)
            .expect("registered scope")
            .kinds[kind.index()]
        .status = AuthorityStatus::Fenced;
        return Err(ConsentAuthorityError::Capacity);
    }
    let sequence = next_counter(state, Counter::Operation)?;
    let current = &mut state
        .scopes
        .get_mut(scope_id)
        .expect("registered scope")
        .kinds[kind.index()];
    let Some(generation) = current.generation.checked_add(1) else {
        state.exhausted = true;
        return Err(ConsentAuthorityError::Exhausted);
    };
    let operation_id = format!("consent-{sequence}");
    let expected_revision = current.revision;
    current.generation = generation;
    current.granted = false;
    current.expires_at = None;
    current.status = AuthorityStatus::Fenced;
    current.active_operation = Some(operation_id.clone());
    let owners = state
        .owners
        .iter()
        .filter(|(_, owner)| owner.scope_id == scope_id)
        .map(|(id, _)| (*id, false))
        .collect();
    let operation = Operation {
        scope_id: scope_id.into(),
        kind,
        generation,
        decision_id: decision_id.into(),
        expected_revision,
        requester,
        attempt: 1,
        backend_revision: None,
        owners,
        status: ConsentOperationStatus::Pending,
        error: None,
    };
    let handle = revocation_handle(authority, &operation_id, &operation);
    state.operations.insert(operation_id, operation);
    Ok(handle)
}
fn revocation_handle(
    authority: &Arc<Mutex<AuthorityState>>,
    operation_id: &str,
    operation: &Operation,
) -> ConsentRevocationAttempt {
    ConsentRevocationAttempt {
        authority: Arc::downgrade(authority),
        operation_id: operation_id.into(),
        decision_id: operation.decision_id.clone(),
        attempt: operation.attempt,
    }
}
fn operation_attempt<'a>(
    state: &'a mut AuthorityState,
    attempt: &ConsentRevocationAttempt,
) -> Result<&'a mut Operation> {
    let operation = state
        .operations
        .get_mut(attempt.operation_id())
        .ok_or(ConsentAuthorityError::NotFound)?;
    if operation.attempt != attempt.attempt || operation.decision_id != attempt.decision_id {
        return Err(ConsentAuthorityError::StaleFence);
    }
    Ok(operation)
}
fn terminal(status: ConsentOperationStatus) -> bool {
    matches!(
        status,
        ConsentOperationStatus::Complete | ConsentOperationStatus::Superseded
    )
}
fn refresh_operations(state: &mut AuthorityState) {
    // A begin order is not a backend execution order. Even an operation with
    // no owners can still execute a delayed deny after a newer HTTP response.
    // Failed attempts remain unresolved until the same decision's idempotent
    // backend receipt is known, so a newer fence cannot reopen admission early.
    let mut unresolved: BTreeMap<(String, ConsentKind), u64> = BTreeMap::new();
    for operation in state
        .operations
        .values()
        .filter(|operation| operation.backend_revision.is_none())
    {
        unresolved
            .entry((operation.scope_id.clone(), operation.kind))
            .and_modify(|generation| *generation = (*generation).min(operation.generation))
            .or_insert(operation.generation);
    }
    for (id, operation) in &mut state.operations {
        if terminal(operation.status) {
            continue;
        }
        for (owner_id, drained) in &mut operation.owners {
            if let Some(owner) = state.owners.get(owner_id) {
                let index = operation.kind.index();
                *drained = owner.installed[index]
                    .is_some_and(|generation| generation >= operation.generation)
                    && owner.cleaned[index]
                        .is_some_and(|generation| generation >= operation.generation)
                    && owner.permits[index] == 0
                    && (owner.active || owner.retired_drained);
            }
            // An absent, never-acknowledged owner stays false, never drained.
        }
        if operation.status != ConsentOperationStatus::Failed
            && operation.backend_revision.is_some()
            && operation.owners.values().all(|drained| *drained)
        {
            let current = &mut state
                .scopes
                .get_mut(&operation.scope_id)
                .expect("operation scope")
                .kinds[operation.kind.index()];
            operation.status = if current.active_operation.as_deref() == Some(id) {
                if !current.terminal_faults.is_empty() {
                    continue;
                }
                if unresolved
                    .get(&(operation.scope_id.clone(), operation.kind))
                    .is_some_and(|generation| *generation <= operation.generation)
                {
                    continue;
                }
                current.active_operation = None;
                current.status = AuthorityStatus::Current;
                ConsentOperationStatus::Complete
            } else {
                ConsentOperationStatus::Superseded
            };
            state.terminal_order.push(id.clone());
        }
    }
    while state.terminal_order.len() > LIMIT {
        let evicted = state.terminal_order.remove(0);
        state.operations.remove(&evicted);
    }
}
fn prune_retired(state: &mut AuthorityState) {
    let removable: BTreeSet<_> = state
        .owners
        .iter()
        .filter(|(id, owner)| {
            !owner.active
                && owner.retired_drained
                && owner.permits == [0; 2]
                && state
                    .operations
                    .values()
                    .all(|operation| operation.owners.get(id).is_none_or(|drained| *drained))
        })
        .map(|(id, _)| *id)
        .collect();
    state.owners.retain(|id, _| !removable.contains(id));
}
fn operation_receipt(
    state: &AuthorityState,
    operation_id: &str,
) -> Result<ConsentOperationReceipt> {
    let operation = state
        .operations
        .get(operation_id)
        .ok_or(ConsentAuthorityError::NotFound)?;
    let pending = operation
        .owners
        .values()
        .filter(|drained| !**drained)
        .count();
    let backend_pending = state
        .operations
        .values()
        .filter(|candidate| {
            candidate.scope_id == operation.scope_id
                && candidate.kind == operation.kind
                && candidate.generation <= operation.generation
                && candidate.backend_revision.is_none()
        })
        .count();
    Ok(ConsentOperationReceipt {
        operation_id: operation_id.into(),
        scope_id: operation.scope_id.clone(),
        kind: operation.kind,
        generation: operation.generation.into(),
        attempt: operation.attempt.into(),
        status: operation.status,
        phase: if terminal(operation.status) {
            ConsentOperationPhase::Complete
        } else if backend_pending == 0 {
            ConsentOperationPhase::Draining
        } else {
            ConsentOperationPhase::Backend
        },
        backend_committed: operation.backend_revision.is_some(),
        backend_pending: (backend_pending as u64).into(),
        revision: operation.backend_revision.map(Into::into),
        authority_revision: state.scopes[&operation.scope_id].kinds[operation.kind.index()]
            .revision
            .map(Into::into),
        owners: operation
            .owners
            .iter()
            .map(|(id, acknowledged)| ConsentOwnerReceipt {
                owner_revision: (*id).into(),
                acknowledged: *acknowledged,
            })
            .collect(),
        cleanup_pending: (pending as u64).into(),
        error: operation.error.clone(),
    })
}

#[cfg(test)]
#[cfg(test)]
#[path = "../consent_authority_tests.rs"]
mod tests;


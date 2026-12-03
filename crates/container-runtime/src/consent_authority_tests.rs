    use super::*;
    const TTL: Duration = Duration::from_secs(30);

    fn application() -> TrustedApplication {
        TrustedApplication {
            host_app_id: "host".into(),
            tenant_id: "tenant".into(),
            publisher_id: "publisher".into(),
            app_id: "app".into(),
            environment: "production".into(),
            version: "1".into(),
            pack_root: "a".repeat(64),
        }
    }
    fn account() -> HostAccount {
        HostAccount {
            principal_id: Some("alice".into()),
            epoch: 9_007_199_254_740_993,
        }
    }
    fn owner(authority: &NativeConsentAuthority, session: &str) -> ConsentOwner {
        authority
            .register_owner(application(), account(), session.into())
            .unwrap()
    }
    fn baseline(
        authority: &NativeConsentAuthority,
        owner: &ConsentOwner,
        kind: ConsentKind,
        revision: u64,
        granted: bool,
    ) -> ConsentStamp {
        let observation = authority.capture_observation(owner, kind, TTL).unwrap();
        authority
            .initialize(
                &observation,
                ConsentState {
                    revision: revision.into(),
                    granted,
                    expires_in: if granted { 120 } else { 0 },
                },
            )
            .unwrap();
        authority.capture(owner, kind).unwrap()
    }
    fn finish(
        authority: &NativeConsentAuthority,
        owner: &ConsentOwner,
        attempt: &ConsentRevocationAttempt,
        revision: u64,
    ) -> ConsentOperationReceipt {
        let receipt = authority
            .commit_revocation(attempt, attempt.decision_id(), revision.into())
            .unwrap();
        authority
            .acknowledge_owner(owner, receipt.kind, receipt.generation, true)
            .unwrap();
        authority.query_operation(attempt.operation_id()).unwrap()
    }

    #[test]
    fn wire_uses_only_canonical_strings_and_exact_protocol() {
        for invalid in [
            "0",
            "1",
            "-1",
            "1.0",
            "null",
            "true",
            "\"01\"",
            "\"+1\"",
            "\" 1\"",
            "\"18446744073709551616\"",
            "\"١\"",
        ] {
            assert!(
                serde_json::from_str::<StrictU64>(invalid).is_err(),
                "{invalid}"
            );
        }
        let max: StrictU64 = serde_json::from_str("\"18446744073709551615\"").unwrap();
        assert_eq!(max.get(), u64::MAX);
        assert_eq!(
            serde_json::to_string(&max).unwrap(),
            "\"18446744073709551615\""
        );
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        let fence = authority
            .capture(&owner, ConsentKind::Profile)
            .unwrap()
            .fence;
        let mut wire = serde_json::to_value(&fence).unwrap();
        assert_eq!(wire["generation"], "0");
        assert!(wire["revision"].is_null());
        assert!(serde_json::from_value::<ConsentFence>(wire.clone()).is_ok());
        wire.as_object_mut().unwrap().remove("revision");
        assert!(serde_json::from_value::<ConsentFence>(wire).is_err());
        let mut wire = serde_json::to_value(fence).unwrap();
        wire["protocolVersion"] = "2.0".into();
        assert!(serde_json::from_value::<ConsentFence>(wire).is_err());
    }

    #[test]
    fn durable_scope_shares_upgrades_and_epoch_but_isolates_all_six_axes() {
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "one");
        let mut upgraded = application();
        upgraded.version = "2".into();
        upgraded.pack_root = "b".repeat(64);
        let mut refreshed = account();
        refreshed.epoch += 1;
        let second = authority
            .register_owner(upgraded, refreshed, "two".into())
            .unwrap();
        assert_eq!(first.scope_id(), second.scope_id());
        assert!(first.owner_revision() < second.owner_revision());
        baseline(&authority, &first, ConsentKind::Profile, 5, true);
        assert!(authority
            .claim(&authority.capture(&second, ConsentKind::Profile).unwrap())
            .is_ok());
        for axis in 0..6 {
            let mut app = application();
            let mut user = account();
            match axis {
                0 => app.host_app_id = "other".into(),
                1 => app.tenant_id = "other".into(),
                2 => app.publisher_id = "other".into(),
                3 => user.principal_id = Some("bob".into()),
                4 => app.app_id = "other".into(),
                _ => app.environment = "staging".into(),
            }
            let isolated = authority
                .register_owner(app, user, format!("isolated-{axis}"))
                .unwrap();
            assert_ne!(first.scope_id(), isolated.scope_id());
            assert_eq!(
                authority
                    .claim(&authority.capture(&isolated, ConsentKind::Profile).unwrap())
                    .unwrap_err(),
                ConsentAuthorityError::Uninitialized
            );
        }
    }

    #[test]
    fn typed_owner_and_stamp_cannot_cross_authorities_or_survive_retirement() {
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "one");
        let stamp = baseline(&authority, &first, ConsentKind::Profile, 5, true);
        let other = NativeConsentAuthority::new();
        assert_eq!(
            other.claim(&stamp).unwrap_err(),
            ConsentAuthorityError::WrongAuthority
        );
        assert_eq!(
            other.retire_owner(&first),
            Err(ConsentAuthorityError::WrongAuthority)
        );
        authority.retire_owner(&first).unwrap();
        assert!(!authority.owner_is_active(&first));
        assert_eq!(
            authority.claim(&stamp).unwrap_err(),
            ConsentAuthorityError::RetiredOwner
        );
        assert_eq!(
            authority.capture(&first, ConsentKind::Profile).unwrap_err(),
            ConsentAuthorityError::RetiredOwner
        );
    }

    #[test]
    fn initialization_is_once_and_ordinary_observations_never_grant_or_advance() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        let unknown = authority.capture(&owner, ConsentKind::Profile).unwrap();
        assert_eq!(
            authority.check(&unknown),
            Err(ConsentAuthorityError::Uninitialized)
        );
        baseline(&authority, &owner, ConsentKind::Profile, 5, false);
        let duplicate = authority
            .capture_observation(&owner, ConsentKind::Profile, TTL)
            .unwrap();
        assert_eq!(
            authority.initialize(
                &duplicate,
                ConsentState {
                    revision: 5.into(),
                    granted: true,
                    expires_in: 120
                }
            ),
            Err(ConsentAuthorityError::Conflict)
        );
        let observation = authority
            .capture_observation(&owner, ConsentKind::Profile, TTL)
            .unwrap();
        assert_eq!(
            authority.apply_observation(
                &observation,
                ConsentState {
                    revision: 6.into(),
                    granted: true,
                    expires_in: 120
                }
            ),
            Err(ConsentAuthorityError::ReconciliationRequired)
        );
        let kind = &authority.0.lock().unwrap().scopes[owner.scope_id()].kinds[0];
        assert_eq!(kind.revision, Some(5));
        assert!(!kind.granted);
        assert_eq!(kind.status, AuthorityStatus::ReconciliationRequired);
    }

    #[test]
    fn null_principal_cannot_initialize_a_grant_or_prepare_a_decision() {
        let authority = NativeConsentAuthority::new();
        let owner = authority
            .register_owner(
                application(),
                HostAccount {
                    principal_id: None,
                    epoch: 1,
                },
                "guest".into(),
            )
            .unwrap();
        let observation = authority
            .capture_observation(&owner, ConsentKind::Profile, TTL)
            .unwrap();
        assert_eq!(
            authority.initialize(
                &observation,
                ConsentState {
                    revision: 5.into(),
                    granted: true,
                    expires_in: 120
                }
            ),
            Err(ConsentAuthorityError::NotGranted)
        );
        let stamp = baseline(&authority, &owner, ConsentKind::Profile, 5, false);
        assert_eq!(
            authority
                .prepare_decision(
                    &stamp,
                    "call",
                    "test_decision_decision_0000000000",
                    Some(5.into()),
                    TTL
                )
                .unwrap_err(),
            ConsentAuthorityError::NotGranted
        );
    }

    #[test]
    fn observation_expiry_is_capture_anchored_and_same_revision_cannot_extend() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        let observation = authority
            .capture_observation(&owner, ConsentKind::Profile, TTL)
            .unwrap();
        authority
            .0
            .lock()
            .unwrap()
            .observations
            .get_mut(&observation.id)
            .unwrap()
            .stamp
            .captured_at -= Duration::from_secs(10);
        assert_eq!(
            authority.initialize(
                &observation,
                ConsentState {
                    revision: 5.into(),
                    granted: true,
                    expires_in: 5
                }
            ),
            Err(ConsentAuthorityError::Expired)
        );
        baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let expiry = authority.0.lock().unwrap().scopes[owner.scope_id()].kinds[0].expires_at;
        let observation = authority
            .capture_observation(&owner, ConsentKind::Profile, TTL)
            .unwrap();
        authority
            .apply_observation(
                &observation,
                ConsentState {
                    revision: 5.into(),
                    granted: true,
                    expires_in: 3600,
                },
            )
            .unwrap();
        assert_eq!(
            authority.0.lock().unwrap().scopes[owner.scope_id()].kinds[0].expires_at,
            expiry
        );
        assert_eq!(
            authority.apply_observation(
                &observation,
                ConsentState {
                    revision: 5.into(),
                    granted: true,
                    expires_in: 3600
                }
            ),
            Err(ConsentAuthorityError::NotFound)
        );
    }

    #[test]
    fn grant_adopts_new_revision_only_for_its_original_call() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        let original = baseline(&authority, &owner, ConsentKind::Profile, 5, false);
        let old_other_call = authority.capture(&owner, ConsentKind::Profile).unwrap();
        let decision = authority
            .prepare_decision(
                &original,
                "call-1",
                "test_decision_grant-1_0000000000",
                Some(5.into()),
                TTL,
            )
            .unwrap();
        assert_eq!(
            authority
                .commit_decision(&decision, "wrong", 6.into(), 120)
                .unwrap_err(),
            ConsentAuthorityError::Conflict
        );
        assert_eq!(
            authority
                .commit_decision(&decision, "test_decision_grant-1_0000000000", 7.into(), 120)
                .unwrap_err(),
            ConsentAuthorityError::Conflict
        );
        let adopted = authority
            .commit_decision(&decision, "test_decision_grant-1_0000000000", 6.into(), 120)
            .unwrap();
        assert_eq!(adopted.fence.generation, original.fence.generation);
        assert_eq!(adopted.fence.revision, Some(6.into()));
        assert!(authority.claim(&adopted).is_ok());
        assert_eq!(
            authority.check(&old_other_call),
            Err(ConsentAuthorityError::StaleFence)
        );
        let expiry = authority.0.lock().unwrap().scopes[owner.scope_id()].kinds[0].expires_at;
        authority
            .commit_decision(
                &decision,
                "test_decision_grant-1_0000000000",
                6.into(),
                3600,
            )
            .unwrap();
        assert_eq!(
            authority.0.lock().unwrap().scopes[owner.scope_id()].kinds[0].expires_at,
            expiry
        );
        authority
            .0
            .lock()
            .unwrap()
            .decisions
            .get_mut(&decision.id)
            .unwrap()
            .deadline = Instant::now();
        assert_eq!(
            authority
                .commit_decision(
                    &decision,
                    "test_decision_grant-1_0000000000",
                    6.into(),
                    3600
                )
                .unwrap_err(),
            ConsentAuthorityError::Expired
        );
    }

    #[test]
    fn decision_cannot_outlive_its_ui_window_or_revocation_generation() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        let stamp = baseline(&authority, &owner, ConsentKind::Profile, 5, false);
        let attempt = authority
            .prepare_decision(
                &stamp,
                "call",
                "test_decision_grant_0000000000",
                Some(5.into()),
                TTL,
            )
            .unwrap();
        authority
            .0
            .lock()
            .unwrap()
            .decisions
            .get_mut(&attempt.id)
            .unwrap()
            .deadline = Instant::now();
        assert_eq!(
            authority.check_decision(&attempt),
            Err(ConsentAuthorityError::Expired)
        );
        let attempt = authority
            .prepare_decision(
                &stamp,
                "call-2",
                "test_decision_grant-2_0000000000",
                Some(5.into()),
                TTL,
            )
            .unwrap();
        authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "test_decision_revoke_0000000000",
            )
            .unwrap();
        assert_eq!(
            authority
                .commit_decision(&attempt, "test_decision_grant-2_0000000000", 6.into(), 120)
                .unwrap_err(),
            ConsentAuthorityError::StaleFence
        );
    }

    #[test]
    fn revoke_requires_backend_every_owner_actual_cleanup_and_permit_drain() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        let profile = baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let phone = baseline(&authority, &owner, ConsentKind::Phone, 8, true);
        let permit = authority.claim(&profile).unwrap();
        let revoke = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "test_decision_revoke_0000000000",
            )
            .unwrap();
        assert_eq!(
            authority.check(&profile),
            Err(ConsentAuthorityError::StaleFence)
        );
        assert!(authority.claim(&phone).is_ok());
        let receipt = authority
            .commit_revocation(&revoke, "test_decision_revoke_0000000000", 6.into())
            .unwrap();
        authority
            .acknowledge_owner(&owner, ConsentKind::Profile, receipt.generation, false)
            .unwrap();
        assert_eq!(
            authority
                .query_operation(revoke.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Pending
        );
        authority
            .acknowledge_owner(&owner, ConsentKind::Profile, receipt.generation, true)
            .unwrap();
        let added = authority
            .register_owner(application(), account(), "late-owner".into())
            .unwrap();
        authority
            .acknowledge_owner(&added, ConsentKind::Profile, receipt.generation, true)
            .unwrap();
        assert_eq!(
            authority
                .query_operation(revoke.operation_id())
                .unwrap()
                .cleanup_pending
                .get(),
            1
        );
        drop(permit);
        let complete = authority.query_operation(revoke.operation_id()).unwrap();
        assert_eq!(complete.status, ConsentOperationStatus::Complete);
        assert_eq!(complete.owners.len(), 2);
        assert_eq!(complete.cleanup_pending.get(), 0);
        assert_eq!(
            authority.check(&authority.capture(&added, ConsentKind::Profile).unwrap()),
            Err(ConsentAuthorityError::NotGranted)
        );
        assert!(authority.check(&phone).is_ok());
    }

    #[test]
    fn retired_owner_remains_a_barrier_until_explicit_close_acknowledgement() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        let stamp = baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let permit = authority.claim(&stamp).unwrap();
        let operation = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "test_decision_revoke_0000000000",
            )
            .unwrap();
        authority
            .commit_revocation(&operation, "test_decision_revoke_0000000000", 6.into())
            .unwrap();
        authority.retire_owner(&owner).unwrap();
        assert_eq!(
            authority.acknowledge_retired_owner(&owner),
            Err(ConsentAuthorityError::NotDrained)
        );
        drop(permit);
        assert_eq!(
            authority
                .query_operation(operation.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Pending
        );
        authority.acknowledge_retired_owner(&owner).unwrap();
        assert_eq!(
            authority
                .query_operation(operation.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Complete
        );
        assert!(authority.0.lock().unwrap().owners.is_empty());
    }

    #[test]
    fn failed_revoke_stays_closed_and_old_http_attempt_cannot_complete_a_retry() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let first = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "test_decision_revoke_0000000000",
            )
            .unwrap();
        authority
            .fail_revocation(&first, "backend unavailable")
            .unwrap();
        let blocked = authority.capture(&owner, ConsentKind::Profile).unwrap();
        assert_eq!(
            authority
                .prepare_decision(
                    &blocked,
                    "call",
                    "test_decision_new-grant_0000000000",
                    Some(5.into()),
                    TTL
                )
                .unwrap_err(),
            ConsentAuthorityError::NotGranted
        );
        let retry = authority.retry_revocation(first.operation_id()).unwrap();
        assert_eq!(retry.attempt().get(), 2);
        assert_eq!(
            authority
                .commit_revocation(&first, "test_decision_revoke_0000000000", 6.into())
                .unwrap_err(),
            ConsentAuthorityError::StaleFence
        );
        assert_eq!(
            authority
                .fail_revocation(&first, "late old failure")
                .unwrap_err(),
            ConsentAuthorityError::StaleFence
        );
        assert_eq!(
            finish(&authority, &owner, &retry, 6).status,
            ConsentOperationStatus::Complete
        );
        let denied = authority.capture(&owner, ConsentKind::Profile).unwrap();
        let grant = authority
            .prepare_decision(
                &denied,
                "new-call",
                "test_decision_new-grant_0000000000",
                Some(6.into()),
                TTL,
            )
            .unwrap();
        assert!(authority
            .commit_decision(&grant, "test_decision_new-grant_0000000000", 7.into(), 120)
            .is_ok());
    }

    #[test]
    fn superseded_backend_receipt_never_replaces_latest_authority() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let old = authority
            .begin_revocation(&owner, ConsentKind::Profile, "test_decision_old_0000000000")
            .unwrap();
        let latest = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "test_decision_latest_0000000000",
            )
            .unwrap();
        authority
            .commit_revocation(&old, "test_decision_old_0000000000", 6.into())
            .unwrap();
        assert_eq!(
            authority
                .capture(&owner, ConsentKind::Profile)
                .unwrap()
                .fence
                .revision,
            Some(6.into())
        );
        let complete = finish(&authority, &owner, &latest, 7);
        assert_eq!(complete.status, ConsentOperationStatus::Complete);
        assert_eq!(
            authority
                .query_operation(old.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Superseded
        );
        let denied = authority.capture(&owner, ConsentKind::Profile).unwrap();
        let grant = authority
            .prepare_decision(
                &denied,
                "call",
                "test_decision_grant_0000000000",
                Some(7.into()),
                TTL,
            )
            .unwrap();
        let granted = authority
            .commit_decision(&grant, "test_decision_grant_0000000000", 8.into(), 120)
            .unwrap();
        authority
            .commit_revocation(&old, "test_decision_old_0000000000", 6.into())
            .unwrap();
        assert!(authority.check(&granted).is_ok());
        assert_eq!(
            authority
                .capture(&owner, ConsentKind::Profile)
                .unwrap()
                .fence
                .revision,
            Some(8.into())
        );
    }

    #[test]
    fn revocation_ids_bind_scope_kind_and_exact_requesting_owner() {
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "one");
        let second = owner(&authority, "two");
        let revoke = authority
            .begin_revocation(
                &first,
                ConsentKind::Profile,
                "test_decision_same_0000000000",
            )
            .unwrap();
        assert_eq!(
            authority
                .begin_revocation(
                    &first,
                    ConsentKind::Profile,
                    "test_decision_same_0000000000"
                )
                .unwrap()
                .operation_id(),
            revoke.operation_id()
        );
        assert_eq!(
            authority
                .begin_revocation(&first, ConsentKind::Phone, "test_decision_same_0000000000")
                .unwrap_err(),
            ConsentAuthorityError::Conflict
        );
        assert_eq!(
            authority
                .begin_revocation(
                    &second,
                    ConsentKind::Profile,
                    "test_decision_same_0000000000"
                )
                .unwrap_err(),
            ConsentAuthorityError::Conflict
        );
        assert_eq!(
            authority
                .begin_scope_revocation(
                    &application(),
                    &account(),
                    ConsentKind::Profile,
                    "test_decision_same_0000000000"
                )
                .unwrap_err(),
            ConsentAuthorityError::Conflict
        );
    }

    #[test]
    fn grants_cannot_reopen_a_committed_but_still_draining_revoke() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let operation = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "test_decision_revoke_0000000000",
            )
            .unwrap();
        authority
            .commit_revocation(&operation, "test_decision_revoke_0000000000", 6.into())
            .unwrap();
        let stamp = authority.capture(&owner, ConsentKind::Profile).unwrap();
        assert_eq!(
            authority
                .prepare_decision(
                    &stamp,
                    "call",
                    "test_decision_grant_0000000000",
                    Some(6.into()),
                    TTL
                )
                .unwrap_err(),
            ConsentAuthorityError::NotGranted
        );
        authority
            .acknowledge_owner(&owner, ConsentKind::Profile, stamp.fence.generation, true)
            .unwrap();
        assert!(authority
            .prepare_decision(
                &stamp,
                "call",
                "test_decision_grant_0000000000",
                Some(6.into()),
                TTL
            )
            .is_ok());
    }

    #[test]
    fn every_internal_collection_is_bounded_and_exhaustion_is_permanent() {
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "one");
        for _ in 0..LIMIT {
            authority
                .capture_observation(&first, ConsentKind::Profile, TTL)
                .unwrap();
        }
        assert_eq!(
            authority
                .capture_observation(&first, ConsentKind::Profile, TTL)
                .unwrap_err(),
            ConsentAuthorityError::Capacity
        );
        for n in 0..LIMIT {
            authority
                .begin_revocation(
                    &first,
                    ConsentKind::Profile,
                    &format!("test_decision_revoke_{n:08}"),
                )
                .unwrap();
        }
        assert_eq!(
            authority
                .begin_revocation(
                    &first,
                    ConsentKind::Profile,
                    "test_decision_overflow_0000000000"
                )
                .unwrap_err(),
            ConsentAuthorityError::Capacity
        );
        assert_eq!(authority.0.lock().unwrap().operations.len(), LIMIT);
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "one");
        authority
            .0
            .lock()
            .unwrap()
            .scopes
            .get_mut(first.scope_id())
            .unwrap()
            .kinds[0]
            .generation = u64::MAX;
        assert_eq!(
            authority
                .begin_revocation(
                    &first,
                    ConsentKind::Profile,
                    "test_decision_exhaust_0000000000"
                )
                .unwrap_err(),
            ConsentAuthorityError::Exhausted
        );
        assert_eq!(
            authority.capture(&first, ConsentKind::Phone).unwrap_err(),
            ConsentAuthorityError::Exhausted
        );
        assert!(authority.0.lock().unwrap().exhausted);
    }

    #[test]
    fn terminal_receipts_are_bounded_without_losing_running_barriers() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        baseline(&authority, &owner, ConsentKind::Profile, 0, false);
        let mut first_id = String::new();
        for n in 0..=LIMIT {
            let operation = authority
                .begin_revocation(
                    &owner,
                    ConsentKind::Profile,
                    &format!("test_decision_revoke_{n:08}"),
                )
                .unwrap();
            if n == 0 {
                first_id = operation.operation_id().into();
            }
            assert_eq!(
                finish(&authority, &owner, &operation, n as u64 + 1).status,
                ConsentOperationStatus::Complete
            );
        }
        assert_eq!(
            authority.query_operation(&first_id).unwrap_err(),
            ConsentAuthorityError::NotFound
        );
        assert_eq!(authority.0.lock().unwrap().operations.len(), LIMIT);
    }

    #[test]
    fn owner_reuse_preserves_scope_state_and_owner_revisions_never_reuse() {
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "first");
        baseline(&authority, &first, ConsentKind::Profile, 5, false);
        let old_revision = first.owner_revision();
        for n in 0..(LIMIT * 2) {
            let current = owner(&authority, &format!("session-{n}"));
            assert!(current.owner_revision() > old_revision);
            assert_eq!(
                authority
                    .capture(&current, ConsentKind::Profile)
                    .unwrap()
                    .fence
                    .revision,
                Some(5.into())
            );
            authority.retire_owner(&current).unwrap();
            authority.acknowledge_retired_owner(&current).unwrap();
        }
        assert_eq!(authority.0.lock().unwrap().owners.len(), 1);
        assert_eq!(authority.0.lock().unwrap().scopes.len(), 1);
    }

    #[test]
    fn decision_owner_scope_and_permit_budgets_reject_without_minting_authority() {
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "first");
        let denied = baseline(&authority, &first, ConsentKind::Profile, 5, false);
        for n in 0..LIMIT {
            authority
                .prepare_decision(
                    &denied,
                    &format!("call-{n}"),
                    &format!("test_decision_grant_{n:08}"),
                    Some(5.into()),
                    TTL,
                )
                .unwrap();
        }
        assert_eq!(
            authority
                .prepare_decision(
                    &denied,
                    "test_decision_overflow_0000000000",
                    "test_decision_overflow_0000000000",
                    Some(5.into()),
                    TTL
                )
                .unwrap_err(),
            ConsentAuthorityError::Capacity
        );
        assert_eq!(
            authority.check(&denied),
            Err(ConsentAuthorityError::NotGranted)
        );
        for n in 1..LIMIT {
            owner(&authority, &format!("owner-{n}"));
        }
        assert_eq!(
            authority
                .register_owner(
                    application(),
                    account(),
                    "test_decision_overflow_0000000000".into()
                )
                .unwrap_err(),
            ConsentAuthorityError::Capacity
        );

        let authority = NativeConsentAuthority::new();
        for n in 0..LIMIT {
            let mut app = application();
            app.app_id = format!("app-{n}");
            let current = authority
                .register_owner(app, account(), format!("scope-{n}"))
                .unwrap();
            authority.retire_owner(&current).unwrap();
            authority.acknowledge_retired_owner(&current).unwrap();
        }
        assert_eq!(
            authority
                .register_owner(application(), account(), "scope-overflow".into())
                .unwrap_err(),
            ConsentAuthorityError::Capacity
        );

        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "first");
        let granted = baseline(&authority, &first, ConsentKind::Profile, 5, true);
        let permits: Vec<_> = (0..LIMIT)
            .map(|_| authority.claim(&granted).unwrap())
            .collect();
        assert_eq!(
            authority.claim(&granted).unwrap_err(),
            ConsentAuthorityError::Capacity
        );
        drop(permits);
        assert!(authority.claim(&granted).is_ok());
    }

    #[test]
    fn capture_and_owner_counter_exhaustion_never_wraps_and_live_owner_stays_live() {
        for counter in [Counter::Capture, Counter::Owner] {
            let authority = NativeConsentAuthority::new();
            let first = owner(&authority, "first");
            baseline(&authority, &first, ConsentKind::Profile, 5, true);
            match counter {
                Counter::Capture => {
                    authority.0.lock().unwrap().next_capture = u64::MAX;
                    assert_eq!(
                        authority
                            .capture_observation(&first, ConsentKind::Profile, TTL)
                            .unwrap_err(),
                        ConsentAuthorityError::Exhausted
                    );
                }
                Counter::Owner => {
                    authority.0.lock().unwrap().next_owner = u64::MAX;
                    assert_eq!(
                        authority
                            .register_owner(
                                application(),
                                account(),
                                "test_decision_overflow_0000000000".into()
                            )
                            .unwrap_err(),
                        ConsentAuthorityError::Exhausted
                    );
                }
                Counter::Operation => unreachable!(),
            }
            assert!(authority.owner_is_active(&first));
            assert_eq!(
                authority.capture(&first, ConsentKind::Profile).unwrap_err(),
                ConsentAuthorityError::Exhausted
            );
            authority.retire_owner(&first).unwrap();
            authority.acknowledge_retired_owner(&first).unwrap();
        }
    }

    #[test]
    fn native_management_revocations_bind_full_epoch_and_package_request_identity() {
        let authority = NativeConsentAuthority::new();
        let operation = authority
            .begin_scope_revocation(
                &application(),
                &account(),
                ConsentKind::Profile,
                "test_decision_native_0000000000",
            )
            .unwrap();
        assert_eq!(
            authority
                .begin_scope_revocation(
                    &application(),
                    &account(),
                    ConsentKind::Profile,
                    "test_decision_native_0000000000"
                )
                .unwrap()
                .operation_id(),
            operation.operation_id()
        );
        let mut changed_account = account();
        changed_account.epoch += 1;
        assert_eq!(
            authority
                .begin_scope_revocation(
                    &application(),
                    &changed_account,
                    ConsentKind::Profile,
                    "test_decision_native_0000000000"
                )
                .unwrap_err(),
            ConsentAuthorityError::Conflict
        );
        let mut changed_pack = application();
        changed_pack.pack_root = "b".repeat(64);
        assert_eq!(
            authority
                .begin_scope_revocation(
                    &changed_pack,
                    &account(),
                    ConsentKind::Profile,
                    "test_decision_native_0000000000"
                )
                .unwrap_err(),
            ConsentAuthorityError::Conflict
        );
        let completed = authority
            .commit_revocation(&operation, "test_decision_native_0000000000", 5.into())
            .unwrap();
        assert_eq!(completed.status, ConsentOperationStatus::Complete);
        assert!(completed.owners.is_empty());
    }

    #[test]
    fn latest_native_revoke_waits_for_older_backend_decisions_even_without_owners() {
        let authority = NativeConsentAuthority::new();
        let old = authority
            .begin_scope_revocation(
                &application(),
                &account(),
                ConsentKind::Profile,
                "native_old_delayed_decision_0001",
            )
            .unwrap();
        let latest = authority
            .begin_scope_revocation(
                &application(),
                &account(),
                ConsentKind::Profile,
                "native_latest_decision_00000001",
            )
            .unwrap();
        // The later request executes first in the real backend order.
        let waiting = authority
            .commit_revocation(&latest, latest.decision_id(), 1.into())
            .unwrap();
        assert_eq!(waiting.status, ConsentOperationStatus::Pending);
        assert_eq!(waiting.backend_pending.get(), 1);
        assert_eq!(waiting.cleanup_pending.get(), 0);
        assert_eq!(waiting.authority_revision, Some(1.into()));
        let owner = owner(&authority, "registered-after-latest-http");
        let blocked = authority.capture(&owner, ConsentKind::Profile).unwrap();
        assert_eq!(
            authority
                .prepare_decision(
                    &blocked,
                    "call",
                    "new_grant_must_wait_decision_01",
                    Some(1.into()),
                    TTL
                )
                .unwrap_err(),
            ConsentAuthorityError::NotGranted
        );
        authority
            .acknowledge_owner(&owner, ConsentKind::Profile, blocked.fence.generation, true)
            .unwrap();
        assert_eq!(
            authority
                .query_operation(latest.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Pending
        );
        // The delayed old HTTP can still execute a distinct deny transaction.
        authority
            .commit_revocation(&old, old.decision_id(), 2.into())
            .unwrap();
        let complete = authority.query_operation(latest.operation_id()).unwrap();
        assert_eq!(complete.status, ConsentOperationStatus::Complete);
        assert_eq!(complete.backend_pending.get(), 0);
        assert_eq!(complete.revision, Some(1.into()));
        assert_eq!(complete.authority_revision, Some(2.into()));
        let denied = authority.capture(&owner, ConsentKind::Profile).unwrap();
        let grant = authority
            .prepare_decision(
                &denied,
                "call",
                "new_grant_after_backend_drain_1",
                Some(2.into()),
                TTL,
            )
            .unwrap();
        let granted = authority
            .commit_decision(&grant, grant.decision_id(), 3.into(), 120)
            .unwrap();
        authority
            .commit_revocation(&old, old.decision_id(), 2.into())
            .unwrap();
        assert!(authority.check(&granted).is_ok());
    }

    #[test]
    fn ambiguous_backend_failure_blocks_newer_completion_until_same_decision_is_resolved() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "owner");
        baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let old = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "old_ambiguous_backend_decision_1",
            )
            .unwrap();
        let primary = authority
            .fail_revocation(&old, "primary transport error; transaction unknown")
            .unwrap();
        let duplicate = authority
            .fail_revocation(&old, "secondary error must not replace primary")
            .unwrap();
        assert_eq!(duplicate, primary);
        let latest = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "latest_backend_revoke_decision_1",
            )
            .unwrap();
        let waiting = finish(&authority, &owner, &latest, 6);
        assert_eq!(waiting.status, ConsentOperationStatus::Pending);
        assert_eq!(waiting.backend_pending.get(), 1);
        assert_eq!(
            authority.query_operation(old.operation_id()).unwrap().error,
            primary.error
        );
        let retry = authority.retry_revocation(old.operation_id()).unwrap();
        assert_eq!(
            authority
                .fail_revocation(&old, "late old attempt error")
                .unwrap_err(),
            ConsentAuthorityError::StaleFence
        );
        // The original deny may execute after the newer request; resolving the
        // same decision by idempotent retry must accept its actual r7 receipt.
        authority
            .commit_revocation(&retry, retry.decision_id(), 7.into())
            .unwrap();
        let complete = authority.query_operation(latest.operation_id()).unwrap();
        assert_eq!(complete.status, ConsentOperationStatus::Complete);
        assert_eq!(complete.authority_revision, Some(7.into()));
        let denied = authority.capture(&owner, ConsentKind::Profile).unwrap();
        let grant = authority
            .prepare_decision(
                &denied,
                "call",
                "grant_after_known_backend_drain1",
                Some(7.into()),
                TTL,
            )
            .unwrap();
        let granted = authority
            .commit_decision(&grant, grant.decision_id(), 8.into(), 120)
            .unwrap();
        authority
            .commit_revocation(&retry, retry.decision_id(), 7.into())
            .unwrap();
        assert!(authority.claim(&granted).is_ok());
    }

    #[test]
    fn deny_receipts_follow_backend_order_and_never_regress_the_shared_revision() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "owner");
        baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let old = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "old_backend_execution_decision_1",
            )
            .unwrap();
        let latest = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "latest_backend_execution_id_001",
            )
            .unwrap();
        // Latest executes as r6, a policy update is r7, and old executes r8;
        // network response delivery arrives in the opposite order.
        authority
            .commit_revocation(&old, old.decision_id(), 8.into())
            .unwrap();
        assert_eq!(
            authority
                .capture(&owner, ConsentKind::Profile)
                .unwrap()
                .fence
                .revision,
            Some(8.into())
        );
        let completed = finish(&authority, &owner, &latest, 6);
        assert_eq!(completed.status, ConsentOperationStatus::Complete);
        assert_eq!(completed.authority_revision, Some(8.into()));
        assert_eq!(
            authority
                .capture(&owner, ConsentKind::Profile)
                .unwrap()
                .fence
                .revision,
            Some(8.into())
        );
        assert_eq!(
            authority
                .commit_revocation(&old, old.decision_id(), 9.into())
                .unwrap_err(),
            ConsentAuthorityError::Conflict
        );
    }

    #[test]
    fn zero_remaining_observation_expires_shared_grant_before_returning_error() {
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "first");
        let profile = baseline(&authority, &first, ConsentKind::Profile, 5, true);
        let phone = baseline(&authority, &first, ConsentKind::Phone, 8, true);
        let sibling = owner(&authority, "sibling");
        let sibling_profile = authority.capture(&sibling, ConsentKind::Profile).unwrap();
        let observation = authority
            .capture_observation(&first, ConsentKind::Profile, TTL)
            .unwrap();
        assert_eq!(
            authority.apply_observation(
                &observation,
                ConsentState {
                    revision: 5.into(),
                    granted: true,
                    expires_in: 0
                }
            ),
            Err(ConsentAuthorityError::Expired)
        );
        assert_eq!(
            authority.claim(&profile).unwrap_err(),
            ConsentAuthorityError::Expired
        );
        assert_eq!(
            authority.check(&sibling_profile),
            Err(ConsentAuthorityError::Expired)
        );
        assert!(authority.check(&phone).is_ok());
    }

    #[test]
    fn higher_revision_expired_observation_fences_old_grant_without_granting_new_authority() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "owner");
        let old = baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let phone = baseline(&authority, &owner, ConsentKind::Phone, 8, true);
        let observation = authority
            .capture_observation(&owner, ConsentKind::Profile, TTL)
            .unwrap();
        assert_eq!(
            authority.apply_observation(
                &observation,
                ConsentState {
                    revision: 6.into(),
                    granted: true,
                    expires_in: 0
                }
            ),
            Err(ConsentAuthorityError::ReconciliationRequired)
        );
        assert_eq!(
            authority.claim(&old).unwrap_err(),
            ConsentAuthorityError::ReconciliationRequired
        );
        assert_eq!(
            authority
                .capture(&owner, ConsentKind::Profile)
                .unwrap()
                .fence
                .revision,
            Some(5.into())
        );
        assert!(authority.check(&phone).is_ok());
    }

    #[test]
    fn owner_activity_distinguishes_poison_from_retirement_and_wrong_authority() {
        let authority = NativeConsentAuthority::new();
        let active = owner(&authority, "owner");
        assert_eq!(authority.owner_activity(&active), Ok(true));
        assert_eq!(
            NativeConsentAuthority::new().owner_activity(&active),
            Err(ConsentAuthorityError::WrongAuthority)
        );
        let cloned = authority.clone();
        assert!(std::thread::spawn(move || {
            let _locked = cloned.0.lock().unwrap();
            panic!("simulated poisoned authority");
        })
        .join()
        .is_err());
        assert_eq!(
            authority.owner_activity(&active),
            Err(ConsentAuthorityError::Poisoned)
        );
        let authority = NativeConsentAuthority::new();
        let retired = owner(&authority, "retired");
        authority.retire_owner(&retired).unwrap();
        assert_eq!(authority.owner_activity(&retired), Ok(false));
        authority.acknowledge_retired_owner(&retired).unwrap();
        assert_eq!(authority.owner_activity(&retired), Ok(false));
    }

    #[test]
    fn decision_ids_enforce_the_exact_v2_alphabet_and_length() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "owner");
        let denied = baseline(&authority, &owner, ConsentKind::Profile, 5, false);
        for invalid in [
            String::new(),
            "short".into(),
            "A".repeat(21),
            "A".repeat(129),
            "a".repeat(21) + "!",
            "授权标识不得冒充后端随机ID_00000".into(),
            "A".repeat(21) + " ",
        ] {
            assert_eq!(
                authority
                    .begin_revocation(&owner, ConsentKind::Profile, &invalid)
                    .unwrap_err(),
                ConsentAuthorityError::InvalidInput
            );
            assert_eq!(
                authority
                    .prepare_decision(&denied, "call", &invalid, Some(5.into()), TTL)
                    .unwrap_err(),
                ConsentAuthorityError::InvalidInput
            );
        }
        assert_eq!(
            authority
                .capture(&owner, ConsentKind::Profile)
                .unwrap()
                .fence
                .generation
                .get(),
            0
        );
        for valid in ["_".repeat(22), "A".repeat(128)] {
            assert!(authority
                .prepare_decision(&denied, "call", &valid, Some(5.into()), TTL)
                .is_ok());
        }
        let empty = NativeConsentAuthority::new();
        assert_eq!(
            empty
                .begin_scope_revocation(&application(), &account(), ConsentKind::Profile, "short")
                .unwrap_err(),
            ConsentAuthorityError::InvalidInput
        );
        assert!(empty.0.lock().unwrap().scopes.is_empty());
    }

    #[test]
    fn terminal_reservation_counts_failed_delivery_without_authorizing_disclosure() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "owner");
        let denied = baseline(&authority, &owner, ConsentKind::Profile, 5, false);
        let phone = baseline(&authority, &owner, ConsentKind::Phone, 8, true);
        let terminal_permit = authority
            .claim_terminal(&owner, ConsentKind::Profile)
            .unwrap();
        assert_eq!(
            authority.check(&denied),
            Err(ConsentAuthorityError::NotGranted)
        );
        let operation = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "failure_callback_revoke_decision_1",
            )
            .unwrap();
        assert_eq!(
            finish(&authority, &owner, &operation, 6).status,
            ConsentOperationStatus::Pending
        );
        assert!(authority.check(&phone).is_ok());
        drop(terminal_permit);
        assert_eq!(
            authority
                .query_operation(operation.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Complete
        );
    }

    #[test]
    fn terminal_reservation_validates_owner_but_requires_no_grant_or_revision() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "owner");
        assert!(authority
            .claim_terminal(&owner, ConsentKind::Profile)
            .is_ok());
        assert_eq!(
            NativeConsentAuthority::new()
                .claim_terminal(&owner, ConsentKind::Profile)
                .unwrap_err(),
            ConsentAuthorityError::WrongAuthority
        );
        authority.retire_owner(&owner).unwrap();
        assert_eq!(
            authority
                .claim_terminal(&owner, ConsentKind::Profile)
                .unwrap_err(),
            ConsentAuthorityError::RetiredOwner
        );
        authority.acknowledge_retired_owner(&owner).unwrap();
    }

    #[test]
    fn terminal_capacity_fault_cannot_complete_via_optimistic_ack_and_recovers_on_actual_close() {
        let authority = NativeConsentAuthority::new();
        let first = owner(&authority, "first");
        baseline(&authority, &first, ConsentKind::Profile, 5, true);
        let permits: Vec<_> = (0..LIMIT)
            .map(|_| {
                authority
                    .claim_terminal(&first, ConsentKind::Profile)
                    .unwrap()
            })
            .collect();
        assert_eq!(
            authority
                .claim_terminal(&first, ConsentKind::Profile)
                .unwrap_err(),
            ConsentAuthorityError::Capacity
        );
        let operation = authority
            .begin_revocation(
                &first,
                ConsentKind::Profile,
                "terminal_capacity_revoke_decision1",
            )
            .unwrap();
        let pending = finish(&authority, &first, &operation, 6);
        assert_eq!(pending.status, ConsentOperationStatus::Pending);
        drop(permits);
        authority
            .acknowledge_owner(&first, ConsentKind::Profile, pending.generation, true)
            .unwrap();
        assert_eq!(
            authority
                .query_operation(operation.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Pending
        );
        authority.retire_owner(&first).unwrap();
        authority.acknowledge_retired_owner(&first).unwrap();
        assert_eq!(
            authority
                .query_operation(operation.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Complete
        );
        let replacement = owner(&authority, "replacement");
        let denied = authority
            .capture(&replacement, ConsentKind::Profile)
            .unwrap();
        let grant = authority
            .prepare_decision(
                &denied,
                "call",
                "grant_after_fault_actual_close_01",
                Some(6.into()),
                TTL,
            )
            .unwrap();
        let granted = authority
            .commit_decision(&grant, grant.decision_id(), 7.into(), 120)
            .unwrap();
        assert!(authority.claim(&granted).is_ok());
    }

    #[test]
    fn permit_drop_after_panic_and_cross_thread_revoke_do_not_hold_mutex_across_work() {
        let authority = NativeConsentAuthority::new();
        let owner = owner(&authority, "one");
        let stamp = baseline(&authority, &owner, ConsentKind::Profile, 5, true);
        let (ready_send, ready_recv) = std::sync::mpsc::channel();
        let (done_send, done_recv) = std::sync::mpsc::channel();
        let cloned = authority.clone();
        let thread = std::thread::spawn(move || {
            let _permit = cloned.claim(&stamp).unwrap();
            ready_send.send(()).unwrap();
            done_recv.recv().unwrap();
            panic!("simulated engine failure");
        });
        ready_recv.recv().unwrap();
        let operation = authority
            .begin_revocation(
                &owner,
                ConsentKind::Profile,
                "test_decision_revoke_0000000000",
            )
            .unwrap();
        assert_eq!(
            finish(&authority, &owner, &operation, 6).status,
            ConsentOperationStatus::Pending
        );
        done_send.send(()).unwrap();
        assert!(thread.join().is_err());
        assert_eq!(
            authority
                .query_operation(operation.operation_id())
                .unwrap()
                .status,
            ConsentOperationStatus::Complete
        );
    }

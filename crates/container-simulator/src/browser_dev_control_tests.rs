    use super::*;
    use crate::browser_dev_coordinator::{
        CoordinatorDiagnostic, PresentationPhase, RuntimePhase, SitePhase,
    };
    fn ledger() -> ControlLedger {
        ControlLedger::new("run-1".into(), "client-1".into(), ControlLimits::default()).unwrap()
    }
    fn snapshot(revision: u64) -> CoordinatorSnapshot {
        CoordinatorSnapshot {
            version: BROWSER_DEV_VERSION,
            run_id: "run-1".into(),
            control_revision: WireU64::new(revision),
            terminal_cleanup_revision: WireU64::new(0),
            stopped: false,
            portable: None,
            portable_current: false,
            site_phase: SitePhase::Absent,
            offered_site: None,
            preview: None,
            owner_key: None,
            owner_phase: None,
            owner_matches_source: false,
            runtime_phase: RuntimePhase::Absent,
            presentation_phase: PresentationPhase::Absent,
            activation_id: None,
            activation_phase: None,
            runtime_ready: None,
            presented_ready: None,
            source_diagnostic: None,
            site_diagnostic: None,
            owner_diagnostic: None,
            previous_owner_closed: false,
        }
    }
    fn request(serial: u64, command: &str, payload: Value) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({ "version": "1.0",
            "requestId": format!("client-1:{}-{serial}", serde_json::from_value::<ControlCommand>(Value::String(command.to_owned())).unwrap().lane().namespace()), "command": command, "payload": payload })).unwrap()
    }
    fn empty(serial: u64) -> Vec<u8> {
        request(serial, "snapshot", serde_json::json!({}))
    }
    fn admit(ledger: &mut ControlLedger, bytes: &[u8]) -> ControlIdentity {
        let ControlLookup::Queued(receipt) = ledger.admit("run-1", bytes).unwrap() else {
            panic!("new queued receipt");
        };
        receipt.identity
    }
    fn ok_snapshot(revision: u64) -> FinalDraft {
        FinalDraft {
            snapshot: snapshot(revision),
            outcome: FinalOutcome::Ok(Box::new(ControlResult::Snapshot(Box::new(snapshot(
                revision,
            ))))),
        }
    }
    fn cancelled() -> ErrorFact {
        ErrorFact::new("ERR_CANCELLED", "expired before execution").unwrap()
    }

    fn compacted(ledger: &mut ControlLedger, serial: u64, command: &str) -> (String, String) {
        let bytes = request(serial, command, serde_json::json!({}));
        let identity = admit(ledger, &bytes);
        let final_bytes = ledger
            .cancel_queued(&identity, snapshot(serial), cancelled())
            .unwrap();
        let hash = container_ir::hex_digest(final_bytes.as_slice());
        drop(final_bytes);
        ledger.acknowledge_final("run-1", &bytes, &hash).unwrap();
        (identity.request_id, hash)
    }

    fn retirement(
        lane: Lane,
        previous: u64,
        through: u64,
        entries: &[(String, String)],
    ) -> ControlRetirementRequest {
        let lane_text = if lane == Lane::Normal {
            "normal"
        } else {
            "cleanup"
        };
        let mut transcript = format!(
            "weapp-control-retirement-v1\nrun-1\nclient-1\n{lane_text}\n{previous}\n{through}\n"
        );
        for (request_id, hash) in entries {
            transcript.push_str(&format!("{request_id}:{hash}\n"));
        }
        ControlRetirementRequest {
            version: "1.0".into(),
            lane,
            previous_through: WireU64::new(previous),
            through_serial: WireU64::new(through),
            prefix_sha256: container_ir::hex_digest(transcript.as_bytes()),
        }
    }

    #[test]
    fn retirement_reclaims_prefix_retries_exact_reply_and_preserves_high_water() {
        let mut ledger = ledger();
        let entries = [
            compacted(&mut ledger, 1, "snapshot"),
            compacted(&mut ledger, 3, "snapshot"),
        ];
        let request = retirement(Lane::Normal, 0, 3, &entries);
        let reply = ledger.retire_prefix("run-1", &request).unwrap();
        assert_eq!(reply.retired_count, 2);
        assert_eq!(reply.outcome, "retired");
        assert_eq!(reply.run_id, "run-1");
        assert_eq!(reply.client_id, "client-1");
        assert_eq!(ledger.usage(Lane::Normal), LaneUsage::default());
        assert_eq!(ledger.retired_through(Lane::Normal).get(), 3);
        assert_eq!(ledger.seen_through(Lane::Normal).get(), 3);
        assert!(ledger.cleanup_ready());
        assert_eq!(
            serde_json::to_vec(&reply).unwrap(),
            serde_json::to_vec(&ledger.retire_prefix("run-1", &request).unwrap()).unwrap()
        );
        for serial in 1..=3 {
            assert_eq!(
                ledger.admit("run-1", &empty(serial)).unwrap_err(),
                ControlError::RetiredOrUnseen
            );
        }
        assert_eq!(
            ledger.lookup("run-1", &empty(1)).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert_eq!(
            ledger
                .acknowledge_final("run-1", &empty(1), &entries[0].1)
                .unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        let fourth = compacted(&mut ledger, 4, "snapshot");
        let next = retirement(Lane::Normal, 3, 4, &[fourth]);
        ledger.retire_prefix("run-1", &next).unwrap();
        assert_eq!(
            ledger.retire_prefix("run-1", &request).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert_eq!(ledger.retired_through(Lane::Normal).get(), 4);
    }

    #[test]
    fn retirement_rejects_every_unacknowledged_state_atomically() {
        for state in 0..7 {
            let mut ledger = ledger();
            let first = compacted(&mut ledger, 1, "snapshot");
            let bytes = empty(2);
            let second = admit(&mut ledger, &bytes);
            let mut borrowed = None;
            match state {
                0 => {} // Queued.
                1 => {
                    ledger.begin(&second).unwrap();
                }
                2 => {
                    let ticket = ledger.begin(&second).unwrap().ticket;
                    let _prepared = ledger.prepare_final(&ticket, ok_snapshot(2)).unwrap();
                }
                3 | 6 => {
                    let ticket = ledger.begin(&second).unwrap().ticket;
                    let body = ledger.finish(&ticket, ok_snapshot(2)).unwrap();
                    if state == 3 {
                        borrowed = Some(body);
                    }
                }
                4 => {
                    let ticket = ledger.begin(&second).unwrap().ticket;
                    ledger.mark_uncertain(&ticket, cancelled()).unwrap();
                }
                5 => {
                    let mut wrong = snapshot(2);
                    wrong.run_id = "another-run".into();
                    assert!(ledger.cancel_queued(&second, wrong, cancelled()).is_err());
                }
                _ => unreachable!(),
            }
            let request = retirement(
                Lane::Normal,
                0,
                2,
                &[first, (second.request_id, "0".repeat(64))],
            );
            let usage = ledger.usage(Lane::Normal);
            assert_eq!(
                ledger.retire_prefix("run-1", &request).unwrap_err(),
                ControlError::AckMismatch
            );
            assert_eq!(ledger.usage(Lane::Normal), usage);
            assert_eq!(ledger.retired_through(Lane::Normal).get(), 0);
            assert_eq!(ledger.seen_through(Lane::Normal).get(), 2);
            assert!(matches!(
                ledger.lookup("run-1", &empty(1)).unwrap(),
                ControlLookup::Tombstone(_)
            ));
            assert!(!ledger.cleanup_ready());
            drop(borrowed);
        }
    }

    #[test]
    fn retirement_cannot_bypass_original_final_borrower_ack_barrier() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let body = ledger.finish(&ticket, ok_snapshot(1)).unwrap();
        let hash = container_ir::hex_digest(body.as_slice());
        let request = retirement(Lane::Normal, 0, 1, &[(identity.request_id, hash.clone())]);
        assert_eq!(
            ledger
                .acknowledge_final("run-1", &bytes, &hash)
                .unwrap_err(),
            ControlError::Capacity
        );
        assert_eq!(
            ledger.retire_prefix("run-1", &request).unwrap_err(),
            ControlError::AckMismatch
        );
        drop(body);
        ledger.acknowledge_final("run-1", &bytes, &hash).unwrap();
        ledger.retire_prefix("run-1", &request).unwrap();
        assert!(ledger.cleanup_ready());
    }

    #[test]
    fn retirement_validates_identity_cursor_digest_and_actual_last_entry_before_mutation() {
        let mut ledger = ledger();
        let entries = [
            compacted(&mut ledger, 1, "snapshot"),
            compacted(&mut ledger, 3, "snapshot"),
        ];
        let valid = retirement(Lane::Normal, 0, 3, &entries);
        let usage = ledger.usage(Lane::Normal);
        assert_eq!(
            ledger.retire_prefix("foreign-run", &valid).unwrap_err(),
            ControlError::WrongIdentity
        );
        let mut malformed = valid.clone();
        malformed.prefix_sha256 = "0".repeat(64);
        assert_eq!(
            ledger.retire_prefix("run-1", &malformed).unwrap_err(),
            ControlError::AckMismatch
        );
        malformed = valid.clone();
        malformed.previous_through = WireU64::new(1);
        assert_eq!(
            ledger.retire_prefix("run-1", &malformed).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        malformed = valid.clone();
        malformed.through_serial = WireU64::new(2);
        assert_eq!(
            ledger.retire_prefix("run-1", &malformed).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        malformed = valid.clone();
        malformed.through_serial = WireU64::new(4);
        assert_eq!(
            ledger.retire_prefix("run-1", &malformed).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        malformed = valid.clone();
        malformed.lane = Lane::Cleanup;
        assert_eq!(
            ledger.retire_prefix("run-1", &malformed).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert_eq!(ledger.usage(Lane::Normal), usage);
        assert_eq!(ledger.retired_through(Lane::Normal).get(), 0);
        ledger.retire_prefix("run-1", &valid).unwrap();
        malformed = valid.clone();
        malformed.prefix_sha256 = "f".repeat(64);
        assert_eq!(
            ledger.retire_prefix("run-1", &malformed).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
    }

    #[test]
    fn retirement_batch_limit_is_atomic_and_each_lane_keeps_its_own_latest_reply() {
        let mut ledger = ledger();
        let rows: Vec<_> = (1..=65)
            .map(|serial| compacted(&mut ledger, serial, "snapshot"))
            .collect();
        let oversized = retirement(Lane::Normal, 0, 65, &rows);
        let usage = ledger.usage(Lane::Normal);
        assert_eq!(
            ledger.retire_prefix("run-1", &oversized).unwrap_err(),
            ControlError::TooLarge
        );
        assert_eq!(ledger.usage(Lane::Normal), usage);
        let first = retirement(Lane::Normal, 0, 64, &rows[..64]);
        ledger.retire_prefix("run-1", &first).unwrap();
        let last = retirement(Lane::Normal, 64, 65, &rows[64..]);
        let normal_reply = ledger.retire_prefix("run-1", &last).unwrap();
        let cleanup_row = compacted(&mut ledger, 1, "stop");
        let cleanup = retirement(Lane::Cleanup, 0, 1, &[cleanup_row]);
        let cleanup_reply = ledger.retire_prefix("run-1", &cleanup).unwrap();
        assert_eq!(ledger.retire_prefix("run-1", &last).unwrap(), normal_reply);
        assert_eq!(
            ledger.retire_prefix("run-1", &cleanup).unwrap(),
            cleanup_reply
        );
        assert_eq!(ledger.retired_through(Lane::Normal).get(), 65);
        assert_eq!(ledger.retired_through(Lane::Cleanup).get(), 1);
        assert_eq!(ledger.seen_through(Lane::Normal).get(), 65);
        assert_eq!(ledger.seen_through(Lane::Cleanup).get(), 1);
        assert!(ledger.cleanup_ready());
    }

    #[test]
    fn retirement_uses_canonical_u64_and_never_wraps_the_admission_high_water() {
        let mut ledger = ledger();
        let entry = compacted(&mut ledger, u64::MAX, "snapshot");
        let request = retirement(Lane::Normal, 0, u64::MAX, &[entry]);
        ledger.retire_prefix("run-1", &request).unwrap();
        assert_eq!(ledger.seen_through(Lane::Normal).get(), u64::MAX);
        assert_eq!(ledger.retired_through(Lane::Normal).get(), u64::MAX);
        assert_eq!(
            ledger.admit("run-1", &empty(u64::MAX)).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        let mut wrapped = request;
        wrapped.previous_through = WireU64::new(u64::MAX);
        assert!(matches!(
            ledger.retire_prefix("run-1", &wrapped),
            Err(ControlError::Invalid(_))
        ));
        for bad in [
            serde_json::json!(1),
            serde_json::json!("01"),
            serde_json::json!("18446744073709551616"),
        ] {
            let mut value = serde_json::json!({"version":"1.0","lane":"normal","previousThrough":"0","throughSerial":"1","prefixSha256":"a".repeat(64)});
            value["throughSerial"] = bad;
            assert!(serde_json::from_value::<ControlRetirementRequest>(value).is_err());
        }
    }

    #[test]
    fn cleanup_gate_waits_for_exact_ack_and_all_execution_states() {
        let mut ledger = ledger();
        assert!(ledger.cleanup_ready());
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        assert!(!ledger.cleanup_ready()); // Queued.
        let begun = ledger.begin(&identity).unwrap();
        assert!(!ledger.cleanup_ready()); // Executing.
        let prepared = ledger.prepare_final(&begun.ticket, ok_snapshot(1)).unwrap();
        assert!(!ledger.cleanup_ready()); // Retained preparation is not delivery.
        let final_bytes = ledger.commit_prepared_final(prepared).unwrap();
        assert!(!ledger.cleanup_ready());
        let hash = container_ir::hex_digest(final_bytes.as_slice());
        drop(final_bytes); // Losing the transport borrower is not an ACK.
        assert!(!ledger.cleanup_ready());
        assert_eq!(
            ledger.acknowledge_final("run-1", &bytes, &hash).unwrap(),
            FinalAckOutcome::Compacted
        );
        assert!(ledger.cleanup_ready());
        assert_eq!(ledger.usage(Lane::Normal).entries, 1); // Tombstone remains.
        let usage = ledger.usage(Lane::Normal);
        let high_water = ledger.seen_through(Lane::Normal);
        assert!(ledger.cleanup_ready());
        assert_eq!(ledger.usage(Lane::Normal), usage);
        assert_eq!(ledger.seen_through(Lane::Normal), high_water);
        assert!(
            matches!(ledger.lookup("run-1", &bytes).unwrap(), ControlLookup::Tombstone(value)
            if value.kind == TombstoneKind::FinalCompacted)
        );
        ledger.retire_compacted(&identity).unwrap();
        assert!(ledger.cleanup_ready());
    }

    #[test]
    fn cleanup_gate_checks_both_lanes_and_cancel_finals_still_need_ack() {
        let mut ledger = ledger();
        let normal = empty(1);
        let normal_id = admit(&mut ledger, &normal);
        let ticket = ledger.begin(&normal_id).unwrap().ticket;
        let final_bytes = ledger.finish(&ticket, ok_snapshot(1)).unwrap();
        let hash = container_ir::hex_digest(final_bytes.as_slice());
        drop(final_bytes);
        ledger.acknowledge_final("run-1", &normal, &hash).unwrap();
        assert!(ledger.cleanup_ready());

        let cleanup = request(1, "stop", serde_json::json!({}));
        let cleanup_id = admit(&mut ledger, &cleanup);
        assert!(!ledger.cleanup_ready());
        let final_bytes = ledger
            .cancel_queued(&cleanup_id, snapshot(2), cancelled())
            .unwrap();
        assert!(!ledger.cleanup_ready());
        let hash = container_ir::hex_digest(final_bytes.as_slice());
        drop(final_bytes);
        ledger.acknowledge_final("run-1", &cleanup, &hash).unwrap();
        assert!(ledger.cleanup_ready());
        assert_eq!(ledger.usage(Lane::Cleanup).entries, 1);
        assert_eq!(ledger.usage(Lane::Normal).entries, 1);
    }

    #[test]
    fn never_executed_and_uncertain_tombstones_do_not_grant_delivery_cleanup() {
        let mut never = ledger();
        let bytes = empty(1);
        let identity = admit(&mut never, &bytes);
        let mut wrong_snapshot = snapshot(1);
        wrong_snapshot.run_id = "other-run".into();
        assert_eq!(
            never
                .cancel_queued(&identity, wrong_snapshot, cancelled())
                .unwrap_err(),
            ControlError::WrongIdentity
        );
        assert!(
            matches!(never.lookup("run-1", &bytes).unwrap(), ControlLookup::Tombstone(value)
            if value.kind == TombstoneKind::NeverExecuted)
        );
        assert!(!never.cleanup_ready());
        assert!(!never.cleanup_ready());
        assert_eq!(never.begin(&identity).unwrap_err(), ControlError::NotQueued);

        let mut uncertain = ledger();
        let identity = admit(&mut uncertain, &bytes);
        let begun = uncertain.begin(&identity).unwrap();
        uncertain
            .mark_uncertain(&begun.ticket, cancelled())
            .unwrap();
        assert!(!uncertain.cleanup_ready());
        assert!(
            matches!(uncertain.lookup("run-1", &bytes).unwrap(), ControlLookup::Tombstone(value)
            if value.kind == TombstoneKind::ExecutionUncertain)
        );
    }

    #[test]
    fn queued_is_not_a_final_and_begin_is_exactly_once() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        assert!(matches!(
            ledger.lookup("run-1", &bytes).unwrap(),
            ControlLookup::Queued(_)
        ));
        let begun = ledger.begin(&identity).unwrap();
        assert!(matches!(begun.operation, ControlOperation::Snapshot(_)));
        assert_eq!(
            ledger.begin(&identity).unwrap_err(),
            ControlError::NotQueued
        );
        assert!(matches!(
            ledger.admit("run-1", &bytes).unwrap(),
            ControlLookup::Executing(_)
        ));
    }
    #[test]
    fn exact_final_survives_response_drop_and_replays_original_snapshot_bytes() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let original = ledger.finish(&ticket, ok_snapshot(7)).unwrap();
        let expected = original.to_vec();
        drop(original); // Transport response disconnected.
        let ControlLookup::Final(replayed) = ledger.admit("run-1", &bytes).unwrap() else {
            panic!("retained final");
        };
        assert_eq!(&*replayed, &expected);
        let json: Value = serde_json::from_slice(&replayed).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["snapshot"]["controlRevision"], "7");
        assert_eq!(json["snapshot"]["terminalCleanupRevision"], "0");
        assert_eq!(
            ledger.finish(&ticket, ok_snapshot(99)).unwrap_err(),
            ControlError::NotExecuting
        );
    }
    #[test]
    fn canonical_nested_payload_replay_has_stable_binding() {
        let mut ledger = ledger();
        let first = br#"{"version":"1.0","requestId":"client-1:cleanup-1","command":"failOwner","payload":{"ownerKey":{"activationId":"1","ownerSerial":"2","clientOwnerId":"owner-1"},"message":"failure"}}"#;
        let second = br#"{ "payload": { "message": "failure", "ownerKey": { "clientOwnerId": "owner-1", "ownerSerial": "2", "activationId": "1" } }, "command":"failOwner", "requestId":"client-1:cleanup-1", "version":"1.0" }"#;
        let first_id = admit(&mut ledger, first);
        let ControlLookup::Queued(replay) = ledger.admit("run-1", second).unwrap() else {
            panic!("same queued request");
        };
        assert_eq!(first_id, replay.identity);
    }
    #[test]
    fn conflicting_command_never_reuses_an_admitted_id() {
        let mut ledger = ledger();
        admit(&mut ledger, &empty(1));
        let masquerade = request(1, "stop", serde_json::json!({}));
        let masquerade = String::from_utf8(masquerade)
            .unwrap()
            .replace(":cleanup-1", ":control-1");
        assert_eq!(
            ledger.admit("run-1", masquerade.as_bytes()).unwrap_err(),
            ControlError::WrongIdentity
        );
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(1));
    }
    #[test]
    fn conflicting_payload_never_mutates_retained_request() {
        let mut ledger = ledger();
        let payload = serde_json::json!({"ownerKey":{"activationId":"1","ownerSerial":"2","clientOwnerId":"owner-1"},"message":"a"});
        let original = request(1, "failOwner", payload.clone());
        admit(&mut ledger, &original);
        let mut changed = payload;
        changed["message"] = Value::String("b".into());
        assert_eq!(
            ledger
                .admit("run-1", &request(1, "failOwner", changed))
                .unwrap_err(),
            ControlError::Conflict
        );
        assert!(matches!(
            ledger.lookup("run-1", &original).unwrap(),
            ControlLookup::Queued(_)
        ));
    }
    #[test]
    fn run_client_version_and_canonical_serial_are_bound_before_admission() {
        let mut ledger = ledger();
        assert_eq!(
            ledger.admit("another-run", &empty(1)).unwrap_err(),
            ControlError::WrongIdentity
        );
        for serial in ["0", "01", "+1", "18446744073709551616"] {
            let value = serde_json::json!({"version":"1.0","requestId":format!("client-1:control-{serial}"),"command":"snapshot","payload":{}});
            assert!(ledger
                .admit("run-1", &serde_json::to_vec(&value).unwrap())
                .is_err());
        }
        let foreign = br#"{"version":"1.0","requestId":"client-2:control-1","command":"snapshot","payload":{}}"#;
        assert_eq!(
            ledger.admit("run-1", foreign).unwrap_err(),
            ControlError::WrongIdentity
        );
        let wrong_version = br#"{"version":"2.0","requestId":"client-1:control-1","command":"snapshot","payload":{}}"#;
        assert!(ledger.admit("run-1", wrong_version).is_err());
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(0));
    }
    #[test]
    fn local_noninvocation_can_skip_serials_but_late_unseen_gaps_cannot_execute() {
        let mut ledger = ledger();
        admit(&mut ledger, &empty(8));
        assert_eq!(
            ledger.admit("run-1", &empty(7)).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert_eq!(
            ledger.lookup("run-1", &empty(9)).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(8));
    }
    #[test]
    fn queued_timeout_retains_error_final_and_prevents_late_execution() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        let final_bytes = ledger
            .cancel_queued(
                &identity,
                snapshot(3),
                ErrorFact::new(
                    "ERR_TIMEOUT",
                    "deadline elapsed before owner-loop execution",
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(
            ledger.begin(&identity).unwrap_err(),
            ControlError::NotQueued
        );
        let value: Value = serde_json::from_slice(&final_bytes).unwrap();
        assert_eq!(value["status"], "error");
        assert_eq!(value["error"]["code"], "ERR_TIMEOUT");
        let ControlLookup::Final(replay) = ledger.lookup("run-1", &bytes).unwrap() else {
            panic!("cancel final");
        };
        assert!(Arc::ptr_eq(&final_bytes, &replay));
    }
    #[test]
    fn timeout_after_begin_cannot_claim_never_executed_or_revoke_actual_result() {
        let mut ledger = ledger();
        let identity = admit(&mut ledger, &empty(1));
        let ticket = ledger.begin(&identity).unwrap().ticket;
        assert_eq!(
            ledger
                .cancel_queued(&identity, snapshot(1), cancelled())
                .unwrap_err(),
            ControlError::NotQueued
        );
        assert!(ledger.finish(&ticket, ok_snapshot(2)).is_ok());
    }
    #[test]
    fn uncertain_tombstone_is_never_requeued_compacted_or_retired() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        ledger
            .mark_uncertain(
                &ticket,
                ErrorFact::new("ERR_ENGINE", "owner-loop result unavailable").unwrap(),
            )
            .unwrap();
        assert!(matches!(
            ledger.admit("run-1", &bytes).unwrap(),
            ControlLookup::Tombstone(ControlTombstone {
                kind: TombstoneKind::ExecutionUncertain,
                ..
            })
        ));
        assert_eq!(
            ledger.begin(&identity).unwrap_err(),
            ControlError::NotQueued
        );
        assert_eq!(
            ledger.finish(&ticket, ok_snapshot(2)).unwrap_err(),
            ControlError::NotExecuting
        );
        assert_eq!(
            ledger.retire_compacted(&identity).unwrap_err(),
            ControlError::AckMismatch
        );
    }
    #[test]
    fn independent_cleanup_count_capacity_survives_normal_exhaustion() {
        let mut limits = ControlLimits::default();
        limits.normal.max_entries = 1;
        let mut ledger = ControlLedger::new("run-1".into(), "client-1".into(), limits).unwrap();
        admit(&mut ledger, &empty(1));
        assert_eq!(
            ledger.admit("run-1", &empty(2)).unwrap_err(),
            ControlError::Capacity
        );
        admit(&mut ledger, &request(3, "stop", serde_json::json!({})));
        assert_eq!(ledger.usage(Lane::Normal).entries, 1);
        assert_eq!(ledger.usage(Lane::Cleanup).entries, 1);
    }
    #[test]
    fn independent_cleanup_byte_capacity_survives_normal_exhaustion() {
        let mut limits = ControlLimits::default();
        limits.normal.max_bytes =
            ENTRY_OVERHEAD + MAX_CONTROL_FINAL_BYTES + MAX_CONTROL_REQUEST_BYTES;
        let mut ledger = ControlLedger::new("run-1".into(), "client-1".into(), limits).unwrap();
        admit(&mut ledger, &empty(1));
        assert_eq!(
            ledger.admit("run-1", &empty(2)).unwrap_err(),
            ControlError::Capacity
        );
        admit(&mut ledger, &request(3, "stop", serde_json::json!({})));
        assert!(ledger.usage(Lane::Cleanup).bytes > MAX_CONTROL_FINAL_BYTES);
    }
    #[test]
    fn final_capacity_is_reserved_at_admission_and_released_only_to_retained_size() {
        let mut ledger = ledger();
        let identity = admit(&mut ledger, &empty(1));
        let admitted = ledger.usage(Lane::Normal).bytes;
        assert!(admitted > MAX_CONTROL_FINAL_BYTES);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let prepared = ledger.prepare_final(&ticket, ok_snapshot(1)).unwrap();
        assert_eq!(ledger.usage(Lane::Normal).bytes, admitted);
        assert!(ledger.prepare_final(&ticket, ok_snapshot(1)).is_err());
        let bytes = ledger.commit_prepared_final(prepared).unwrap();
        assert_eq!(
            ledger.usage(Lane::Normal).bytes,
            admitted - MAX_CONTROL_FINAL_BYTES + bytes.len()
        );
    }
    #[test]
    fn command_result_pairing_and_run_mismatch_do_not_consume_execution_ticket() {
        let mut ledger = ledger();
        let identity = admit(&mut ledger, &empty(1));
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let mismatched = FinalDraft {
            snapshot: snapshot(1),
            outcome: FinalOutcome::Ok(Box::new(ControlResult::Unit)),
        };
        assert!(ledger.prepare_final(&ticket, mismatched).is_err());
        let mut wrong_run = ok_snapshot(1);
        wrong_run.snapshot.run_id = "other".into();
        assert_eq!(
            ledger.prepare_final(&ticket, wrong_run).unwrap_err(),
            ControlError::WrongIdentity
        );
        assert!(ledger.finish(&ticket, ok_snapshot(1)).is_ok());
    }
    #[test]
    fn snapshot_result_must_be_exact_same_projection() {
        let mut ledger = ledger();
        let identity = admit(&mut ledger, &empty(1));
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let draft = FinalDraft {
            snapshot: snapshot(2),
            outcome: FinalOutcome::Ok(Box::new(ControlResult::Snapshot(Box::new(snapshot(1))))),
        };
        assert!(ledger.prepare_final(&ticket, draft).is_err());
    }
    fn oversized_snapshot() -> CoordinatorSnapshot {
        let mut value = snapshot(1);
        // Deliberately violates the coordinator's bounded diagnostic invariant.
        // The ledger must still cap serialization instead of allocating unbounded bytes.
        value.owner_diagnostic = Some(CoordinatorDiagnostic {
            version: BROWSER_DEV_VERSION,
            control_revision: WireU64::new(1),
            terminal_cleanup_revision: WireU64::new(0),
            code: "X".into(),
            message: "x".repeat(MAX_CONTROL_FINAL_BYTES),
        });
        value
    }
    #[test]
    fn oversized_final_cannot_install_partial_bytes_or_implicitly_retry_mutation() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let charged = ledger.usage(Lane::Normal);
        let draft = FinalDraft {
            snapshot: oversized_snapshot(),
            outcome: FinalOutcome::Error(cancelled()),
        };
        assert_eq!(
            ledger.prepare_final(&ticket, draft).unwrap_err(),
            ControlError::TooLarge
        );
        assert_eq!(ledger.usage(Lane::Normal), charged);
        assert!(matches!(
            ledger.lookup("run-1", &bytes).unwrap(),
            ControlLookup::Executing(_)
        ));
        assert_eq!(
            ledger.begin(&identity).unwrap_err(),
            ControlError::NotQueued
        );
        ledger
            .mark_uncertain(
                &ticket,
                ErrorFact::new("ERR_ENGINE", "invariant violation; reconcile actual result")
                    .unwrap(),
            )
            .unwrap();
    }
    #[test]
    fn failed_cancel_encoding_still_seals_never_executed_tombstone() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        assert_eq!(
            ledger
                .cancel_queued(&identity, oversized_snapshot(), cancelled())
                .unwrap_err(),
            ControlError::TooLarge
        );
        assert_eq!(
            ledger.begin(&identity).unwrap_err(),
            ControlError::NotQueued
        );
        assert!(matches!(
            ledger.lookup("run-1", &bytes).unwrap(),
            ControlLookup::Tombstone(ControlTombstone {
                kind: TombstoneKind::NeverExecuted,
                ..
            })
        ));
    }
    #[test]
    fn request_bound_ack_is_idempotent_and_hashes_exact_final_bytes() {
        let mut ledger = ledger();
        let first = br#"{"version":"1.0","requestId":"client-1:cleanup-1","command":"failOwner","payload":{"ownerKey":{"activationId":"1","ownerSerial":"2","clientOwnerId":"owner-1"},"message":"failure"}}"#;
        let reordered = br#"{ "payload": { "message": "failure", "ownerKey": { "clientOwnerId": "owner-1", "ownerSerial": "2", "activationId": "1" } }, "command":"failOwner", "requestId":"client-1:cleanup-1", "version":"1.0" }"#;
        let identity = admit(&mut ledger, first);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let body = ledger
            .finish(
                &ticket,
                FinalDraft {
                    snapshot: snapshot(1),
                    outcome: FinalOutcome::Error(cancelled()),
                },
            )
            .unwrap();
        let digest = container_ir::hex_digest(body.as_slice());
        let parsed: Value = serde_json::from_slice(body.as_slice()).unwrap();
        let reencoded = serde_json::to_vec_pretty(&parsed).unwrap();
        let wrong = container_ir::hex_digest(&reencoded);
        assert_ne!(digest, wrong);
        drop(body);
        let charged = ledger.usage(Lane::Cleanup);
        assert_eq!(
            ledger
                .acknowledge_final("run-1", first, &wrong)
                .unwrap_err(),
            ControlError::AckMismatch
        );
        assert_eq!(ledger.usage(Lane::Cleanup), charged);
        assert_eq!(
            ledger
                .acknowledge_final("run-1", reordered, &digest)
                .unwrap(),
            FinalAckOutcome::Compacted
        );
        let compacted = ledger.usage(Lane::Cleanup);
        assert_eq!(compacted.entries, charged.entries);
        assert!(compacted.bytes < charged.bytes);
        assert_eq!(
            ledger.acknowledge_final("run-1", first, &digest).unwrap(),
            FinalAckOutcome::AlreadyCompacted
        );
        assert_eq!(ledger.usage(Lane::Cleanup), compacted);
        assert_eq!(
            ledger
                .acknowledge_final("run-1", first, &wrong)
                .unwrap_err(),
            ControlError::AckMismatch
        );
        assert!(matches!(
            ledger.lookup("run-1", first).unwrap(),
            ControlLookup::Tombstone(ControlTombstone {
                kind: TombstoneKind::FinalCompacted,
                ..
            })
        ));
        assert_eq!(
            ledger.begin(&identity).unwrap_err(),
            ControlError::NotQueued
        );
    }

    #[test]
    fn request_bound_ack_preserves_original_response_borrower_barrier() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let body = ledger.finish(&ticket, ok_snapshot(1)).unwrap();
        let digest = container_ir::hex_digest(body.as_slice());
        let charged = ledger.usage(Lane::Normal);
        // Original compact_final checks outstanding bodies before hash mismatch.
        // The helper must retain this order and the same original byte charge.
        for hash in [digest.as_str(), &"0".repeat(64)] {
            assert_eq!(
                ledger.acknowledge_final("run-1", &bytes, hash).unwrap_err(),
                ControlError::Capacity
            );
            assert_eq!(ledger.usage(Lane::Normal), charged);
        }
        let ControlLookup::Final(replay) = ledger.lookup("run-1", &bytes).unwrap() else {
            panic!("original final remains retained");
        };
        assert!(Arc::ptr_eq(&body, &replay));
        drop(body);
        assert_eq!(
            ledger
                .acknowledge_final("run-1", &bytes, &digest)
                .unwrap_err(),
            ControlError::Capacity
        );
        drop(replay);
        assert_eq!(
            ledger.acknowledge_final("run-1", &bytes, &digest).unwrap(),
            FinalAckOutcome::Compacted
        );
    }

    #[test]
    fn request_bound_ack_cannot_ack_queued_executing_or_prepared_work() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        let hash = "0".repeat(64);
        let charged = ledger.usage(Lane::Normal);
        assert_eq!(
            ledger
                .acknowledge_final("run-1", &bytes, &hash)
                .unwrap_err(),
            ControlError::AckMismatch
        );
        let ticket = ledger.begin(&identity).unwrap().ticket;
        assert_eq!(
            ledger
                .acknowledge_final("run-1", &bytes, &hash)
                .unwrap_err(),
            ControlError::AckMismatch
        );
        let prepared = ledger.prepare_final(&ticket, ok_snapshot(2)).unwrap();
        assert_eq!(
            ledger
                .acknowledge_final("run-1", &bytes, &hash)
                .unwrap_err(),
            ControlError::AckMismatch
        );
        assert_eq!(ledger.usage(Lane::Normal), charged);
        let body = ledger.commit_prepared_final(prepared).unwrap();
        let digest = container_ir::hex_digest(body.as_slice());
        drop(body);
        assert_eq!(
            ledger.acknowledge_final("run-1", &bytes, &digest).unwrap(),
            FinalAckOutcome::Compacted
        );
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(1));
    }

    #[test]
    fn request_bound_ack_never_compacts_nonfinal_tombstones() {
        let mut ledger = ledger();
        let uncertain = empty(1);
        let identity = admit(&mut ledger, &uncertain);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        ledger
            .mark_uncertain(
                &ticket,
                ErrorFact::new("ERR_ENGINE", "actual result remains unknown").unwrap(),
            )
            .unwrap();
        let never_executed = empty(2);
        let queued = admit(&mut ledger, &never_executed);
        assert_eq!(
            ledger
                .cancel_queued(&queued, oversized_snapshot(), cancelled())
                .unwrap_err(),
            ControlError::TooLarge
        );
        let charged = ledger.usage(Lane::Normal);
        for (bytes, kind) in [
            (&uncertain, TombstoneKind::ExecutionUncertain),
            (&never_executed, TombstoneKind::NeverExecuted),
        ] {
            assert_eq!(
                ledger
                    .acknowledge_final("run-1", bytes, &"0".repeat(64))
                    .unwrap_err(),
                ControlError::AckMismatch
            );
            let ControlLookup::Tombstone(tombstone) = ledger.lookup("run-1", bytes).unwrap() else {
                panic!("nonfinal tombstone is retained");
            };
            assert_eq!(tombstone.kind, kind);
        }
        assert_eq!(ledger.usage(Lane::Normal), charged);
    }

    #[test]
    fn request_bound_ack_rejects_identity_conflicts_and_noncanonical_hashes() {
        let mut ledger = ledger();
        let payload = serde_json::json!({"ownerKey":{"activationId":"1","ownerSerial":"2","clientOwnerId":"owner-1"},"message":"original"});
        let bytes = request(1, "failOwner", payload.clone());
        admit(&mut ledger, &bytes);
        let charged = ledger.usage(Lane::Cleanup);
        let hash = "a".repeat(64);
        assert_eq!(
            ledger
                .acknowledge_final("other-run", &bytes, &hash)
                .unwrap_err(),
            ControlError::WrongIdentity
        );
        let wrong_client = String::from_utf8(bytes.clone())
            .unwrap()
            .replace("client-1:cleanup-1", "client-2:cleanup-1");
        assert_eq!(
            ledger
                .acknowledge_final("run-1", wrong_client.as_bytes(), &hash)
                .unwrap_err(),
            ControlError::WrongIdentity
        );
        let wrong_lane = String::from_utf8(bytes.clone())
            .unwrap()
            .replace(":cleanup-1", ":control-1");
        assert_eq!(
            ledger
                .acknowledge_final("run-1", wrong_lane.as_bytes(), &hash)
                .unwrap_err(),
            ControlError::WrongIdentity
        );
        let mut changed = payload;
        changed["message"] = Value::String("different".into());
        assert_eq!(
            ledger
                .acknowledge_final("run-1", &request(1, "failOwner", changed), &hash)
                .unwrap_err(),
            ControlError::Conflict
        );
        for malformed in ["A".repeat(64), "a".repeat(63), "g".repeat(64)] {
            assert_eq!(
                ledger
                    .acknowledge_final("run-1", &bytes, &malformed)
                    .unwrap_err(),
                ControlError::Invalid("canonical final acknowledgement SHA-256")
            );
        }
        assert_eq!(ledger.usage(Lane::Cleanup), charged);
        assert_eq!(ledger.seen_through(Lane::Cleanup), WireU64::new(1));
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(0));
    }

    #[test]
    fn request_bound_ack_distinguishes_compacted_from_retired_or_unseen() {
        let mut ledger = ledger();
        let bytes = empty(2);
        let identity = admit(&mut ledger, &bytes);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let body = ledger.finish(&ticket, ok_snapshot(1)).unwrap();
        let digest = container_ir::hex_digest(body.as_slice());
        drop(body);
        assert_eq!(
            ledger.acknowledge_final("run-1", &bytes, &digest).unwrap(),
            FinalAckOutcome::Compacted
        );
        assert_eq!(
            ledger.acknowledge_final("run-1", &bytes, &digest).unwrap(),
            FinalAckOutcome::AlreadyCompacted
        );
        ledger.retire_compacted(&identity).unwrap();
        assert_eq!(ledger.usage(Lane::Normal), LaneUsage::default());
        // A retired ID, skipped lower gap and future unseen ID are all unknown
        // to ACK. High-water protects execution but cannot prove any final hash.
        for unknown in [&bytes, &empty(1), &empty(3)] {
            assert_eq!(
                ledger
                    .acknowledge_final("run-1", unknown, &digest)
                    .unwrap_err(),
                ControlError::RetiredOrUnseen
            );
        }
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(2));
        assert_eq!(ledger.usage(Lane::Normal), LaneUsage::default());
        assert_eq!(
            ledger.admit("run-1", &bytes).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert_eq!(
            ledger.admit("run-1", &empty(1)).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert!(matches!(
            ledger.admit("run-1", &empty(3)).unwrap(),
            ControlLookup::Queued(_)
        ));
        assert!(matches!(
            ledger
                .admit("run-1", &request(1, "stop", serde_json::json!({})))
                .unwrap(),
            ControlLookup::Queued(_)
        ));
    }

    #[test]
    fn compaction_requires_exact_ack_and_no_outstanding_response_body_lease() {
        let mut ledger = ledger();
        let bytes = empty(1);
        let identity = admit(&mut ledger, &bytes);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let body = ledger.finish(&ticket, ok_snapshot(1)).unwrap();
        let ack = FinalAcknowledgement {
            identity: identity.clone(),
            final_sha256: container_ir::hex_digest(body.as_slice()),
        };
        assert_eq!(
            ledger.compact_final(&ack).unwrap_err(),
            ControlError::Capacity
        );
        drop(body);
        let wrong = FinalAcknowledgement {
            identity: identity.clone(),
            final_sha256: "0".repeat(64),
        };
        assert_eq!(
            ledger.compact_final(&wrong).unwrap_err(),
            ControlError::AckMismatch
        );
        ledger.compact_final(&ack).unwrap();
        assert!(matches!(
            ledger.lookup("run-1", &bytes).unwrap(),
            ControlLookup::Tombstone(ControlTombstone {
                kind: TombstoneKind::FinalCompacted,
                ..
            })
        ));
        ledger.retire_compacted(&identity).unwrap();
        assert_eq!(
            ledger.admit("run-1", &bytes).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert!(matches!(
            ledger
                .admit("run-1", &request(1, "stop", serde_json::json!({})))
                .unwrap(),
            ControlLookup::Queued(_)
        ));
        assert_eq!(ledger.usage(Lane::Normal), LaneUsage::default());
    }
    #[test]
    fn numeric_wire_revision_and_unknown_fields_are_rejected_before_queueing() {
        let mut ledger = ledger();
        let payload = serde_json::json!({"preview":{"version":"1.0","runId":"run-1","previewId":"p-1","leaseRevision":"1"},
            "expectedControlRevision":1,"expectedTerminalCleanupRevision":"0"});
        assert!(ledger
            .admit("run-1", &request(1, "retryClose", payload))
            .is_err());
        assert!(ledger
            .admit(
                "run-1",
                &request(1, "snapshot", serde_json::json!({"extra":true}))
            )
            .is_err());
        let extra = br#"{"version":"1.0","requestId":"client-1:control-1","command":"snapshot","payload":{},"ownerId":"invented"}"#;
        assert!(ledger.admit("run-1", extra).is_err());
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(0));
    }
    #[test]
    fn duplicate_keys_at_nested_and_envelope_levels_are_rejected() {
        let mut ledger = ledger();
        let duplicate = br#"{"version":"1.0","requestId":"client-1:control-1","command":"stop","command":"snapshot","payload":{}}"#;
        assert!(ledger.admit("run-1", duplicate).is_err());
        let nested = br#"{"version":"1.0","requestId":"client-1:cleanup-1","command":"failOwner","payload":{"ownerKey":{"activationId":"1","ownerSerial":"2","ownerSerial":"3","clientOwnerId":"o"},"message":"x"}}"#;
        assert!(ledger.admit("run-1", nested).is_err());
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(0));
    }
    #[test]
    fn request_body_budget_rejects_before_retention() {
        let mut ledger = ledger();
        assert_eq!(
            ledger
                .admit("run-1", &vec![b' '; MAX_CONTROL_REQUEST_BYTES + 1])
                .unwrap_err(),
            ControlError::TooLarge
        );
        assert_eq!(ledger.usage(Lane::Normal), LaneUsage::default());
    }
    #[test]
    fn maximum_serial_replays_but_does_not_wrap_or_authorize_old_work() {
        let mut ledger = ledger();
        let bytes = empty(u64::MAX);
        let identity = admit(&mut ledger, &bytes);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        ledger.finish(&ticket, ok_snapshot(u64::MAX)).unwrap();
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(u64::MAX));
        assert!(matches!(
            ledger.admit("run-1", &bytes).unwrap(),
            ControlLookup::Final(_)
        ));
        assert_eq!(
            ledger.admit("run-1", &empty(1)).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
    }
    #[test]
    fn normal_serial_exhaustion_cannot_consume_the_exact_cleanup_namespace() {
        let mut ledger = ledger();
        let normal = admit(&mut ledger, &empty(u64::MAX));
        let ticket = ledger.begin(&normal).unwrap().ticket;
        ledger.finish(&ticket, ok_snapshot(1)).unwrap();
        let stop = request(1, "stop", serde_json::json!({}));
        let identity = admit(&mut ledger, &stop);
        let ticket = ledger.begin(&identity).unwrap().ticket;
        let body = ledger
            .finish(
                &ticket,
                FinalDraft {
                    snapshot: snapshot(2),
                    outcome: FinalOutcome::Ok(Box::new(ControlResult::Stop(None))),
                },
            )
            .unwrap();
        let ControlLookup::Final(replay) = ledger.lookup("run-1", &stop).unwrap() else {
            panic!("cleanup replay");
        };
        assert!(Arc::ptr_eq(&body, &replay));
        let retry = request(
            2,
            "retryClose",
            serde_json::json!({
            "preview":{"version":"1.0","runId":"run-1","previewId":"p-1","leaseRevision":"1"},
            "expectedControlRevision":"2","expectedTerminalCleanupRevision":"0"}),
        );
        let identity = admit(&mut ledger, &retry);
        assert!(matches!(
            ledger.begin(&identity).unwrap().operation,
            ControlOperation::RetryClose(_)
        ));
        assert_eq!(ledger.seen_through(Lane::Normal), WireU64::new(u64::MAX));
        assert_eq!(ledger.seen_through(Lane::Cleanup), WireU64::new(2));
    }
    #[test]
    fn cleanup_retirement_and_exhaustion_never_alias_the_normal_lane() {
        let mut ledger = ledger();
        let normal = admit(&mut ledger, &empty(1));
        let cleanup_bytes = request(1, "stop", serde_json::json!({}));
        let cleanup = admit(&mut ledger, &cleanup_bytes);
        let ticket = ledger.begin(&cleanup).unwrap().ticket;
        let body = ledger
            .finish(
                &ticket,
                FinalDraft {
                    snapshot: snapshot(1),
                    outcome: FinalOutcome::Ok(Box::new(ControlResult::Stop(None))),
                },
            )
            .unwrap();
        let ack = FinalAcknowledgement {
            identity: cleanup.clone(),
            final_sha256: container_ir::hex_digest(body.as_slice()),
        };
        drop(body);
        ledger.compact_final(&ack).unwrap();
        ledger.retire_compacted(&cleanup).unwrap();
        assert!(matches!(
            ledger.lookup("run-1", &empty(1)).unwrap(),
            ControlLookup::Queued(_)
        ));
        assert!(matches!(
            ledger.begin(&normal).unwrap().operation,
            ControlOperation::Snapshot(_)
        ));
        let maximum = request(u64::MAX, "stop", serde_json::json!({}));
        admit(&mut ledger, &maximum);
        assert!(matches!(
            ledger.admit("run-1", &maximum).unwrap(),
            ControlLookup::Queued(_)
        ));
        assert_eq!(
            ledger.admit("run-1", &cleanup_bytes).unwrap_err(),
            ControlError::RetiredOrUnseen
        );
        assert_eq!(ledger.seen_through(Lane::Cleanup), WireU64::new(u64::MAX));
        admit(&mut ledger, &empty(2));
        let masquerade = String::from_utf8(empty(3))
            .unwrap()
            .replace(":control-3", ":cleanup-3");
        assert_eq!(
            ledger.admit("run-1", masquerade.as_bytes()).unwrap_err(),
            ControlError::WrongIdentity
        );
    }
    #[test]
    fn lost_prepared_token_can_commit_only_the_retained_final_without_reexecution() {
        let mut ledger = ledger();
        let identity = admit(&mut ledger, &empty(1));
        let ticket = ledger.begin(&identity).unwrap().ticket;
        drop(ledger.prepare_final(&ticket, ok_snapshot(7)).unwrap());
        assert_eq!(
            ledger.begin(&identity).unwrap_err(),
            ControlError::NotQueued
        );
        let bytes = ledger.commit_retained_final(&ticket).unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["snapshot"]["controlRevision"], "7");
        assert_eq!(
            ledger.commit_retained_final(&ticket).unwrap_err(),
            ControlError::NotExecuting
        );
    }
    #[test]
    fn retry_close_requires_both_canonical_expected_fences() {
        let mut ledger = ledger();
        let payload = serde_json::json!({"preview":{"version":"1.0","runId":"run-1","previewId":"p-1","leaseRevision":"1"},
            "expectedControlRevision":"18446744073709551615","expectedTerminalCleanupRevision":"2"});
        let identity = admit(&mut ledger, &request(1, "retryClose", payload.clone()));
        let ControlOperation::RetryClose(value) = ledger.begin(&identity).unwrap().operation else {
            panic!("actual retry payload");
        };
        assert_eq!(value.expected_control_revision, WireU64::new(u64::MAX));
        assert_eq!(value.expected_terminal_cleanup_revision, WireU64::new(2));
        let mut missing = payload;
        missing
            .as_object_mut()
            .unwrap()
            .remove("expectedTerminalCleanupRevision");
        assert!(ledger
            .admit("run-1", &request(2, "retryClose", missing))
            .is_err());
    }
    fn worker_close_receipt() -> Value {
        serde_json::json!({
            "version":"1.0", "closed":true, "workerClosed":true, "ownedMountRemoved":true,
            "owner":{"workerEpoch":"epoch-1","sessionId":"session-1",
                "packSha256":"a".repeat(64),"transportBackend":"browser-view"},
            "rpcIdentity":{"workerEpoch":"epoch-1","sessionId":"session-1"},
            "workerFinal":{"closed":true,"diagnostics":[]}
        })
    }
    fn closed_report_payload(receipt: Value) -> Value {
        let owner =
            serde_json::json!({"activationId":"1","ownerSerial":"2","clientOwnerId":"owner-1"});
        let ticket = serde_json::json!({"version":"1.0","closeRevision":"9","terminalCleanupRevision":"2",
            "preview":{"version":"1.0","runId":"run-1","previewId":"p-1","leaseRevision":"1"},
            "owner":owner,"replacesWithActivation":null});
        serde_json::json!({"ticket":ticket,"closeFinal":{"evidenceOrigin":"browser-reported",
            "success":true,"pendingActual":false,"ownerKey":owner,"outcome":"closed","receipt":receipt}})
    }
    fn reject_close_payload_without_admission(payload: Value) {
        let mut ledger = ledger();
        assert!(ledger
            .admit("run-1", &request(1, "finishClose", payload))
            .is_err());
        assert_eq!(ledger.usage(Lane::Cleanup), LaneUsage::default());
        assert_eq!(ledger.seen_through(Lane::Cleanup), WireU64::new(0));
    }
    #[test]
    fn close_report_is_bounded_typed_evidence_not_a_cleanup_success_decision() {
        let mut ledger = ledger();
        let payload = closed_report_payload(worker_close_receipt());
        let identity = admit(&mut ledger, &request(1, "finishClose", payload.clone()));
        let ControlOperation::FinishClose(value) = ledger.begin(&identity).unwrap().operation
        else {
            panic!("actual close report");
        };
        assert_eq!(value.ticket.terminal_cleanup_revision, WireU64::new(2));
        // Typed shape is still untrusted. No coordinator or actual close was called.
        let receipt = value.close_final.receipt.unwrap();
        assert_eq!(receipt.owner.unwrap().pack_sha256, "a".repeat(64));
        assert_eq!(receipt.rpc_identity.unwrap().worker_epoch, "epoch-1");
        let mut impossible = payload;
        impossible["closeFinal"]["pendingActual"] = Value::Bool(true);
        reject_close_payload_without_admission(impossible);
    }
    #[test]
    fn closed_receipt_preserves_unloaded_preadmission_and_admitted_shapes() {
        let mut unloaded = worker_close_receipt();
        unloaded["owner"] = Value::Null;
        unloaded["rpcIdentity"] = Value::Null;
        unloaded["workerFinal"] = Value::Null;
        let mut preadmission = worker_close_receipt();
        preadmission["owner"] = Value::Null;
        for (receipt, has_rpc, has_owner) in [
            (unloaded, false, false),
            (preadmission, true, false),
            (worker_close_receipt(), true, true),
        ] {
            let mut ledger = ledger();
            let identity = admit(
                &mut ledger,
                &request(1, "finishClose", closed_report_payload(receipt)),
            );
            let ControlOperation::FinishClose(value) = ledger.begin(&identity).unwrap().operation
            else {
                panic!("typed close report");
            };
            assert_eq!(value.close_final.outcome.as_deref(), Some("closed"));
            let receipt = value.close_final.receipt.unwrap();
            assert_eq!(receipt.rpc_identity.is_some(), has_rpc);
            assert_eq!(receipt.owner.is_some(), has_owner);
        }
    }
    #[test]
    fn closed_receipt_requires_explicit_nullable_identity_and_final_fields() {
        for field in ["owner", "rpcIdentity", "workerFinal"] {
            let mut receipt = worker_close_receipt();
            receipt.as_object_mut().unwrap().remove(field);
            reject_close_payload_without_admission(closed_report_payload(receipt));
        }
    }
    #[test]
    fn closed_receipt_rejects_malformed_rpc_and_owner_identity_fields() {
        for field in ["workerEpoch", "sessionId"] {
            for invalid in ["", "bad identity", "-bad", &"x".repeat(129)] {
                for target in ["owner", "rpcIdentity"] {
                    let mut receipt = worker_close_receipt();
                    receipt[target][field] = Value::String(invalid.to_owned());
                    reject_close_payload_without_admission(closed_report_payload(receipt));
                }
            }
            for target in ["owner", "rpcIdentity"] {
                let mut receipt = worker_close_receipt();
                receipt[target].as_object_mut().unwrap().remove(field);
                reject_close_payload_without_admission(closed_report_payload(receipt));
            }
        }
        for invalid in ["a".repeat(63), "A".repeat(64), "g".repeat(64)] {
            let mut receipt = worker_close_receipt();
            receipt["owner"]["packSha256"] = Value::String(invalid);
            reject_close_payload_without_admission(closed_report_payload(receipt));
        }
        for invalid in [Value::String("software".into()), Value::Null] {
            let mut receipt = worker_close_receipt();
            receipt["owner"]["transportBackend"] = invalid;
            reject_close_payload_without_admission(closed_report_payload(receipt));
        }
    }
    #[test]
    fn closed_receipt_rejects_owner_rpc_mismatch_or_missing_allocation() {
        for field in ["workerEpoch", "sessionId"] {
            let mut receipt = worker_close_receipt();
            receipt["rpcIdentity"][field] = Value::String("other-identity".into());
            reject_close_payload_without_admission(closed_report_payload(receipt));
        }
        let mut receipt = worker_close_receipt();
        receipt["rpcIdentity"] = Value::Null;
        receipt["workerFinal"] = Value::Null;
        reject_close_payload_without_admission(closed_report_payload(receipt));
        let mut receipt = worker_close_receipt();
        receipt["owner"] = Value::Null;
        receipt["rpcIdentity"] = Value::Null;
        reject_close_payload_without_admission(closed_report_payload(receipt));
    }
    #[test]
    fn closed_receipt_requires_successful_versioned_wrapper_and_worker_results() {
        for field in ["closed", "workerClosed", "ownedMountRemoved"] {
            for invalid in [
                Value::Bool(false),
                Value::Null,
                Value::String("true".into()),
            ] {
                let mut receipt = worker_close_receipt();
                receipt[field] = invalid;
                reject_close_payload_without_admission(closed_report_payload(receipt));
            }
        }
        for invalid in [Value::String("2.0".into()), Value::Null] {
            let mut receipt = worker_close_receipt();
            receipt["version"] = invalid;
            reject_close_payload_without_admission(closed_report_payload(receipt));
        }
        for invalid in [
            Value::Null,
            serde_json::json!({}),
            serde_json::json!({"closed":false}),
            serde_json::json!({"closed":"true"}),
            Value::Bool(true),
        ] {
            let mut receipt = worker_close_receipt();
            receipt["workerFinal"] = invalid;
            reject_close_payload_without_admission(closed_report_payload(receipt));
        }
    }
    #[test]
    fn closed_receipt_rejects_unknown_or_duplicate_identity_fields_before_admission() {
        for target in ["", "owner", "rpcIdentity"] {
            let mut receipt = worker_close_receipt();
            let value = if target.is_empty() {
                &mut receipt
            } else {
                &mut receipt[target]
            };
            value["invented"] = Value::Bool(true);
            reject_close_payload_without_admission(closed_report_payload(receipt));
        }
        let mut ledger = ledger();
        let text = String::from_utf8(request(
            1,
            "finishClose",
            closed_report_payload(worker_close_receipt()),
        ))
        .unwrap();
        let duplicate = text.replacen(
            "\"sessionId\":\"session-1\"",
            "\"sessionId\":\"session-1\",\"sessionId\":\"session-1\"",
            1,
        );
        assert_ne!(duplicate, text);
        assert!(ledger.admit("run-1", duplicate.as_bytes()).is_err());
        assert_eq!(ledger.usage(Lane::Cleanup), LaneUsage::default());
        assert_eq!(ledger.seen_through(Lane::Cleanup), WireU64::new(0));
    }
    #[test]
    fn typed_closed_receipt_cannot_be_relabelled_as_never_constructed_or_failure() {
        let mut never = closed_report_payload(worker_close_receipt());
        never["closeFinal"]["outcome"] = Value::String("never-constructed".into());
        never["closeFinal"]["workerClosed"] = Value::Bool(true);
        never["closeFinal"]["ownedMountRemoved"] = Value::Bool(true);
        reject_close_payload_without_admission(never.clone());
        never["closeFinal"]
            .as_object_mut()
            .unwrap()
            .remove("receipt");
        let mut ledger = ledger();
        admit(&mut ledger, &request(1, "finishClose", never));

        let mut failure = closed_report_payload(worker_close_receipt());
        failure["closeFinal"]["success"] = Value::Bool(false);
        failure["closeFinal"]["error"] =
            serde_json::json!({"code":"ERR_RENDER","message":"actual close failed"});
        reject_close_payload_without_admission(failure);
        let mut contradictory = closed_report_payload(worker_close_receipt());
        contradictory["closeFinal"]["error"] =
            serde_json::json!({"code":"ERR_RENDER","message":"failure remains"});
        reject_close_payload_without_admission(contradictory);
    }
    #[test]
    fn errors_use_utf8_byte_bounds_and_nonempty_values() {
        assert!(ErrorFact::new("ERR_ENGINE", &"错".repeat(682)).is_ok());
        assert!(ErrorFact::new("ERR_ENGINE", &"错".repeat(683)).is_err());
        assert!(ErrorFact::new("", "message").is_err());
        assert!(ErrorFact::new("ERR_ENGINE", "").is_err());
        assert!(ErrorFact::new(&"X".repeat(129), "message").is_err());
    }
    #[test]
    fn deeply_nested_payload_is_refused_before_typed_dispatch_or_capacity_charge() {
        let mut ledger = ledger();
        let mut payload = Value::Null;
        for _ in 0..MAX_JSON_DEPTH + 2 {
            payload = serde_json::json!({"nested":payload});
        }
        assert_eq!(
            ledger
                .admit("run-1", &request(1, "snapshot", payload))
                .unwrap_err(),
            ControlError::TooLarge
        );
        assert_eq!(ledger.usage(Lane::Normal), LaneUsage::default());
    }

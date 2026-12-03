    use super::*;
    use serde_json::json;

    fn cache(limits: BrowserTransactionFinalLimits) -> BrowserTransactionFinals {
        BrowserTransactionFinals::new("session", 7, limits).unwrap()
    }

    fn request(id: &str) -> BridgeEnvelope {
        BridgeEnvelope::request(
            "session",
            id,
            "view.presented",
            json!({"version":"2.0","inputLifetimeRevision":"7","key":{"pageId":"1"}}),
        )
    }

    fn execute(
        cache: &mut BrowserTransactionFinals,
        request: &BridgeEnvelope,
        bytes: usize,
    ) -> BrowserTransactionReservation {
        match cache.reserve(7, request, bytes).unwrap() {
            BrowserTransactionAdmission::Execute(reservation) => reservation,
            other => panic!("unexpected admission: {other:?}"),
        }
    }

    fn final_batch(request: &BridgeEnvelope) -> BridgeBatch {
        let mut final_response = request.clone();
        final_response.kind = EnvelopeKind::Response;
        final_response.payload = json!({"ok":true,"inputEnabled":false});
        BridgeBatch::new(vec![final_response])
    }

    fn consumable(limits: BrowserTransactionFinalLimits) -> BrowserTransactionFinals {
        BrowserTransactionFinals::new_consumable("session", 7, limits, "lane".into()).unwrap()
    }

    fn consumable_request(sequence: u64) -> BridgeEnvelope {
        let mut request = request(&canonical_request_id("lane", sequence));
        request.payload["version"] = json!("2.1");
        request.payload["transaction"] = json!({"laneId":"lane","sequence":sequence.to_string()});
        request
    }

    fn seal_consumable(
        cache: &mut BrowserTransactionFinals,
        request: &BridgeEnvelope,
    ) -> (BridgeBatch, ConsumptionReceipt) {
        let reservation = execute(cache, request, 4096);
        let mut completed = final_batch(request);
        cache
            .seal_complete_turn(reservation, &mut completed)
            .unwrap();
        let receipt = ConsumptionReceipt {
            sequence: request.payload["transaction"]["sequence"]
                .as_str()
                .unwrap()
                .into(),
            token: completed.messages[0].payload["consumptionReceipt"]
                .as_str()
                .unwrap()
                .into(),
        };
        (completed, receipt)
    }

    #[test]
    fn only_complete_outer_turn_finals_replay_with_all_effects_and_diagnostics() {
        for failed in [false, true] {
            let mut cache = cache(BrowserTransactionFinalLimits::default());
            let request = request("ack-1");
            let reservation = execute(&mut cache, &request, 4096);
            assert!(matches!(
                cache.reserve(7, &request, 4096).unwrap(),
                BrowserTransactionAdmission::Pending
            ));
            let mut completed = final_batch(&request);
            completed.messages[0].payload["ok"] = json!(!failed);
            if failed {
                completed.messages[0].payload["error"] =
                    json!({"code":"ERR_TIMEOUT","message":"outer turn expired after writes"});
            }
            completed.messages.push(BridgeEnvelope::event(
                "session",
                "view.events.consumed",
                json!({"events":1,"dropped":2}),
            ));
            completed.messages.push(BridgeEnvelope::event(
                "session",
                "error",
                json!({"message":"retirement callback diagnostic"}),
            ));
            cache
                .seal_complete_turn(reservation, &mut completed)
                .unwrap();
            for _ in 0..3 {
                match cache.reserve(7, &request, 1).unwrap() {
                    BrowserTransactionAdmission::Replay(replayed) => {
                        assert_eq!(replayed, completed)
                    }
                    other => panic!("must replay without another execution: {other:?}"),
                }
            }
        }
    }

    #[test]
    fn canonical_objects_replay_but_payload_operation_and_transport_changes_conflict() {
        let mut cache = cache(BrowserTransactionFinalLimits::default());
        let mut request = request("ack-1");
        request.payload = serde_json::from_str(r#"{"z":[{"b":2,"a":1}],"a":"x\n"}"#).unwrap();
        let reservation = execute(&mut cache, &request, 4096);
        cache
            .seal_complete_turn(reservation, &mut final_batch(&request))
            .unwrap();
        let mut equivalent = request.clone();
        equivalent.payload = serde_json::from_str(r#"{"a":"x\n","z":[{"a":1,"b":2}]}"#).unwrap();
        assert!(matches!(
            cache.reserve(7, &equivalent, 4096).unwrap(),
            BrowserTransactionAdmission::Replay(_)
        ));
        for variant in 0..6 {
            let mut changed = request.clone();
            match variant {
                0 => changed.payload["a"] = json!("changed"),
                1 => changed.op = "view.edit.flush".into(),
                2 => changed.deadline_ns = Some(123),
                3 => changed.cancel_token = Some("new-cancellation".into()),
                4 => changed.trace_id = Some("different-trace".into()),
                5 => changed.protocol_version = "1.1".into(),
                _ => unreachable!(),
            }
            assert_eq!(
                cache.reserve(7, &changed, 4096).unwrap_err().code,
                BridgeErrorCode::InvalidRequest
            );
        }
    }

    #[test]
    fn abandoned_and_unknown_reservations_never_execute_again() {
        let mut cache = cache(BrowserTransactionFinalLimits::default());
        let pending = request("pending");
        drop(execute(&mut cache, &pending, 4096));
        for _ in 0..3 {
            assert!(matches!(
                cache.reserve(7, &pending, 4096).unwrap(),
                BrowserTransactionAdmission::Pending
            ));
        }
        let unknown = request("unknown");
        let reservation = execute(&mut cache, &unknown, 4096);
        let before = cache.used_bytes;
        cache.mark_indeterminate(reservation).unwrap();
        assert_eq!(cache.used_bytes, before - 4096);
        assert_eq!(cache.entries.len(), 2);
        let error = cache.reserve(7, &unknown, 4096).unwrap_err();
        assert_eq!(error.code, BridgeErrorCode::Render);
        assert!(error.message.contains("cannot execute again"));
        let mut conflicting = unknown.clone();
        conflicting.payload["version"] = json!("different");
        assert_eq!(
            cache.reserve(7, &conflicting, 4096).unwrap_err().code,
            BridgeErrorCode::InvalidRequest
        );
    }

    #[test]
    fn entry_saturation_never_evicts_a_final_or_reexecutes_a_completed_request() {
        let mut cache = cache(BrowserTransactionFinalLimits {
            max_entries: 1,
            ..Default::default()
        });
        let first = request("first");
        let reservation = execute(&mut cache, &first, 4096);
        cache
            .seal_complete_turn(reservation, &mut final_batch(&first))
            .unwrap();
        let retained = cache.used_bytes;
        for _ in 0..10 {
            assert_eq!(
                cache.reserve(7, &request("second"), 4096).unwrap_err().code,
                BridgeErrorCode::Render
            );
            assert!(matches!(
                cache.reserve(7, &first, 4096).unwrap(),
                BrowserTransactionAdmission::Replay(_)
            ));
            assert_eq!(cache.used_bytes, retained);
            assert_eq!(cache.entries.len(), 1);
        }
    }

    #[test]
    fn final_space_is_reserved_before_execution_and_only_unused_space_is_released() {
        let mut cache = cache(BrowserTransactionFinalLimits {
            max_entries: 4,
            max_bytes: 1400,
            max_request_bytes: 512,
            max_reserved_final_bytes: 1000,
        });
        let first = request("first");
        let reservation = execute(&mut cache, &first, 1000);
        let charged = cache.used_bytes;
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(
            cache.reserve(7, &request("second"), 500).unwrap_err().code,
            BridgeErrorCode::Render
        );
        assert_eq!(cache.used_bytes, charged);
        assert_eq!(cache.entries.len(), 1);
        let mut batch = final_batch(&first);
        let final_bytes = serde_json::to_vec(&batch).unwrap().len();
        cache.seal_complete_turn(reservation, &mut batch).unwrap();
        assert_eq!(cache.used_bytes, charged - 1000 + final_bytes);
        assert!(matches!(
            cache.reserve(7, &request("second"), 500).unwrap(),
            BrowserTransactionAdmission::Execute(_)
        ));
        assert!(cache.used_bytes <= 1400);
        assert!(matches!(
            cache.reserve(7, &first, 1000).unwrap(),
            BrowserTransactionAdmission::Replay(_)
        ));
    }

    #[test]
    fn invalid_queued_foreign_and_oversized_finals_become_permanent_tombstones() {
        for variant in 0..5 {
            let mut cache = cache(BrowserTransactionFinalLimits::default());
            let request = request("ack-1");
            let reservation = execute(&mut cache, &request, if variant == 0 { 8 } else { 4096 });
            let mut batch = final_batch(&request);
            match variant {
                0 => {}
                1 => batch.messages[0].payload = json!({"ok":true,"queued":true}),
                2 => batch.messages.clear(),
                3 => batch.messages.push(batch.messages[0].clone()),
                4 => batch.messages[0].session_id = "foreign-session".into(),
                _ => unreachable!(),
            }
            assert!(cache.seal_complete_turn(reservation, &mut batch).is_err());
            assert_eq!(cache.entries.len(), 1);
            assert!(cache
                .reserve(7, &request, 4096)
                .unwrap_err()
                .message
                .contains("indeterminate"));
        }
    }

    #[test]
    fn epochs_cannot_be_inferred_from_requests_or_restored_after_retirement() {
        let mut cache = cache(BrowserTransactionFinalLimits::default());
        let old = request("ack-1");
        let reservation = execute(&mut cache, &old, 4096);
        for epoch in [6, 8, u64::MAX] {
            assert_eq!(
                cache.reserve(epoch, &old, 4096).unwrap_err().code,
                BridgeErrorCode::Cancelled
            );
        }
        assert!(cache.retire_epoch(7).is_err());
        assert!(cache.retire_epoch(6).is_err());
        cache.retire_epoch(8).unwrap();
        assert_eq!(cache.used_bytes, "session".len());
        assert!(cache.entries.is_empty());
        assert_eq!(
            cache
                .seal_complete_turn(reservation, &mut final_batch(&old))
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        assert_eq!(
            cache.reserve(7, &old, 4096).unwrap_err().code,
            BridgeErrorCode::Cancelled
        );
        let mut fresh = old;
        fresh.payload["inputLifetimeRevision"] = json!("8");
        assert!(matches!(
            cache.reserve(8, &fresh, 4096).unwrap(),
            BrowserTransactionAdmission::Execute(_)
        ));
        cache.retire();
        assert_eq!(
            cache.reserve(8, &fresh, 4096).unwrap_err().code,
            BridgeErrorCode::Cancelled
        );
        assert!(cache.retire_epoch(9).is_err());
    }

    #[test]
    fn reservations_and_finals_cannot_cross_cache_or_session_owners() {
        let mut first = cache(BrowserTransactionFinalLimits::default());
        let mut second = cache(BrowserTransactionFinalLimits::default());
        let request = request("ack-1");
        let reservation = execute(&mut first, &request, 4096);
        assert_eq!(
            second
                .seal_complete_turn(reservation, &mut final_batch(&request))
                .unwrap_err()
                .code,
            BridgeErrorCode::InvalidRequest
        );
        assert!(matches!(
            first.reserve(7, &request, 4096).unwrap(),
            BrowserTransactionAdmission::Pending
        ));
        let mut foreign = request;
        foreign.session_id = "different".into();
        assert_eq!(
            first.reserve(7, &foreign, 4096).unwrap_err().code,
            BridgeErrorCode::InvalidRequest
        );
        assert!(second.entries.is_empty());
    }

    #[test]
    fn request_byte_and_structure_limits_refuse_before_any_reservation() {
        let mut cache = cache(BrowserTransactionFinalLimits {
            max_request_bytes: 512,
            ..Default::default()
        });
        let mut huge = request("huge");
        huge.payload = json!("x".repeat(1024));
        assert!(cache.reserve(7, &huge, 4096).is_err());
        let mut deep = request("deep");
        deep.payload = Value::Null;
        for _ in 0..MAX_FINGERPRINT_DEPTH + 2 {
            deep.payload = Value::Array(vec![deep.payload]);
        }
        assert_eq!(
            cache.reserve(7, &deep, 4096).unwrap_err().code,
            BridgeErrorCode::InvalidRequest
        );
        assert!(cache.entries.is_empty());
        assert_eq!(cache.used_bytes, "session".len());
    }

    #[test]
    fn consumable_owner_requires_a_finite_unambiguous_lane_and_explicit_negotiation() {
        for lane in [
            "".into(),
            ":".into(),
            "a b".into(),
            "a\nb".into(),
            "中".into(),
            "x".repeat(MAX_LANE_BYTES + 1),
        ] {
            assert!(BrowserTransactionFinals::new_consumable(
                "session",
                7,
                BrowserTransactionFinalLimits::default(),
                lane,
            )
            .is_err());
        }
        let mut legacy = cache(BrowserTransactionFinalLimits::default());
        assert_eq!(legacy.lane_id(), None);
        assert!(legacy.consume(7, "lane", "0", &[]).is_err());
        let mut cache = consumable(BrowserTransactionFinalLimits::default());
        assert_eq!(cache.lane_id(), Some("lane"));
        assert_eq!(cache.used_bytes, "sessionlane".len());
        cache.consume(7, "lane", "0", &[]).unwrap();
        assert!(cache.entries.is_empty());
        assert!(BrowserTransactionFinals::new_consumable(
            "session",
            7,
            BrowserTransactionFinalLimits {
                max_bytes: 10,
                max_request_bytes: 10,
                max_reserved_final_bytes: 10,
                max_entries: 1
            },
            "toolong".into(),
        )
        .is_err());
    }

    #[test]
    fn explicit_consumption_keeps_more_than_a_thousand_turns_bounded_without_id_revival() {
        let mut cache = consumable(BrowserTransactionFinalLimits {
            max_entries: 2,
            ..Default::default()
        });
        let base = cache.used_bytes;
        for sequence in 1..=1_200 {
            let request = consumable_request(sequence);
            let (complete, receipt) = seal_consumable(&mut cache, &request);
            assert!(cache.used_bytes > base);
            assert!(cache.used_bytes <= cache.limits.max_bytes);
            assert_eq!(cache.entries.len(), 1);
            match cache.reserve(7, &request, 1).unwrap() {
                BrowserTransactionAdmission::Replay(replayed) => assert_eq!(replayed, complete),
                other => panic!("unconsumed final must replay: {other:?}"),
            }
            cache
                .consume(
                    7,
                    "lane",
                    &sequence.to_string(),
                    std::slice::from_ref(&receipt),
                )
                .unwrap();
            assert_eq!(cache.used_bytes, base);
            assert!(cache.entries.is_empty());
            assert_eq!(cache.sequence, sequence);
            assert_eq!(
                cache.consumption.as_ref().unwrap().retired_through,
                sequence
            );
            assert_eq!(
                cache.reserve(7, &request, 4096).unwrap_err().code,
                BridgeErrorCode::Cancelled
            );
            cache
                .consume(7, "lane", &sequence.to_string(), &[receipt])
                .unwrap();
            assert_eq!(cache.used_bytes, base);
        }
    }

    #[test]
    fn consumable_requests_bind_canonical_sequence_lane_and_request_id_before_admission() {
        let mut cache = consumable(BrowserTransactionFinalLimits::default());
        let original = consumable_request(1);
        for variant in 0..11 {
            let mut bad = original.clone();
            match variant {
                0 => bad.request_id = "arbitrary-old-id".into(),
                1 => bad.payload["transaction"]["laneId"] = json!("another"),
                2 => bad.payload["transaction"]["sequence"] = json!("01"),
                3 => bad.payload["transaction"]["sequence"] = json!("+1"),
                4 => bad.payload["transaction"]["sequence"] = json!(1),
                5 => bad.payload["transaction"]["sequence"] = json!("18446744073709551616"),
                6 => bad.payload["transaction"]["extra"] = json!(true),
                7 => bad.payload["version"] = json!("2.0"),
                8 => {
                    bad.payload.as_object_mut().unwrap().remove("transaction");
                }
                9 => bad = consumable_request(2),
                10 => bad = consumable_request(0),
                _ => unreachable!(),
            }
            assert!(cache.reserve(7, &bad, 4096).is_err(), "variant {variant}");
            assert_eq!(cache.sequence, 0);
            assert!(cache.entries.is_empty());
            assert_eq!(cache.used_bytes, cache.base_bytes());
        }
        let (_, receipt) = seal_consumable(&mut cache, &original);
        let retained = cache.used_bytes;
        for variant in 0..3 {
            let mut bad = original.clone();
            match variant {
                0 => bad.op = "view.live.abort".into(),
                1 => bad.payload["changed"] = json!(true),
                2 => bad.payload["transaction"]["sequence"] = json!("2"),
                _ => unreachable!(),
            }
            assert!(cache.reserve(7, &bad, 4096).is_err());
            assert_eq!(cache.used_bytes, retained);
        }
        cache.consume(7, "lane", "1", &[receipt]).unwrap();
        let mut reused_id = consumable_request(2);
        reused_id.request_id = original.request_id;
        assert!(cache.reserve(7, &reused_id, 4096).is_err());
        assert_eq!(cache.sequence, 1);
    }

    #[test]
    fn consumption_rejects_pending_indeterminate_and_missing_prefixes_atomically() {
        for state in ["pending", "indeterminate", "missing"] {
            let mut cache = consumable(BrowserTransactionFinalLimits::default());
            let first = consumable_request(1);
            let reservation = execute(&mut cache, &first, 4096);
            if state == "indeterminate" {
                cache.mark_indeterminate(reservation).unwrap();
            } else {
                drop(reservation);
            }
            let (_, second_receipt) = seal_consumable(&mut cache, &consumable_request(2));
            if state == "missing" {
                cache.entries.remove(&first.request_id);
            }
            let bytes = cache.used_bytes;
            let count = cache.entries.len();
            let receipts = [
                ConsumptionReceipt {
                    sequence: "1".into(),
                    token: "0".repeat(64),
                },
                second_receipt,
            ];
            assert!(
                cache.consume(7, "lane", "2", &receipts).is_err(),
                "state {state}"
            );
            assert_eq!(cache.used_bytes, bytes);
            assert_eq!(cache.entries.len(), count);
            assert_eq!(cache.consumption.as_ref().unwrap().retired_through, 0);
        }
    }

    #[test]
    fn consumption_checks_the_whole_contiguous_prefix_before_releasing_valid_entries() {
        let mut cache = consumable(BrowserTransactionFinalLimits::default());
        let (_, first) = seal_consumable(&mut cache, &consumable_request(1));
        let (_, second) = seal_consumable(&mut cache, &consumable_request(2));
        let before = cache.used_bytes;
        for receipts in [
            vec![second.clone()],
            vec![first.clone()],
            vec![first.clone(), first.clone()],
            vec![
                first.clone(),
                ConsumptionReceipt {
                    sequence: "2".into(),
                    token: "0".repeat(64),
                },
            ],
            vec![
                first.clone(),
                ConsumptionReceipt {
                    sequence: "02".into(),
                    token: second.token.clone(),
                },
            ],
            vec![
                first.clone(),
                ConsumptionReceipt {
                    sequence: "2".into(),
                    token: "x".repeat(64),
                },
            ],
            vec![
                first.clone(),
                ConsumptionReceipt {
                    sequence: "2".into(),
                    token: "f".repeat(65),
                },
            ],
        ] {
            assert!(cache.consume(7, "lane", "2", &receipts).is_err());
            assert_eq!(cache.used_bytes, before);
            assert_eq!(cache.entries.len(), 2);
            assert_eq!(cache.consumption.as_ref().unwrap().retired_through, 0);
        }
        assert!(cache
            .consume(7, "lane", "3", &[first.clone(), second.clone()])
            .is_err());
        assert!(cache
            .consume(7, "other", "2", &[first.clone(), second.clone()])
            .is_err());
        for epoch in [6, 8, u64::MAX] {
            assert_eq!(
                cache
                    .consume(epoch, "lane", "2", &[first.clone(), second.clone()])
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Cancelled
            );
        }
        cache
            .consume(7, "lane", "1", std::slice::from_ref(&first))
            .unwrap();
        let retained = cache.used_bytes;
        assert_eq!(cache.entries.len(), 1);
        cache
            .consume(7, "lane", "1", std::slice::from_ref(&first))
            .unwrap();
        assert_eq!(cache.used_bytes, retained);
        cache.consume(7, "lane", "2", &[second]).unwrap();
        cache.consume(7, "lane", "1", &[first]).unwrap();
        assert_eq!(cache.consumption.as_ref().unwrap().retired_through, 2);
        assert_eq!(cache.used_bytes, cache.base_bytes());
    }

    #[test]
    fn saturation_leaves_the_exact_next_request_available_after_explicit_consumption() {
        let mut cache = consumable(BrowserTransactionFinalLimits {
            max_entries: 1,
            ..Default::default()
        });
        let (_, receipt) = seal_consumable(&mut cache, &consumable_request(1));
        let next = consumable_request(2);
        let retained = cache.used_bytes;
        for _ in 0..3 {
            assert_eq!(
                cache.reserve(7, &next, 4096).unwrap_err().code,
                BridgeErrorCode::Render
            );
            assert_eq!(cache.sequence, 1);
            assert_eq!(cache.used_bytes, retained);
        }
        cache.consume(7, "lane", "1", &[receipt]).unwrap();
        assert!(matches!(
            cache.reserve(7, &next, 4096).unwrap(),
            BrowserTransactionAdmission::Execute(_)
        ));
        assert_eq!(cache.sequence, 2);
    }

    #[test]
    fn receipt_binds_the_original_complete_final_and_both_retained_copies_are_charged() {
        let mut cache = consumable(BrowserTransactionFinalLimits::default());
        let request = consumable_request(1);
        let reservation = execute(&mut cache, &request, 4096);
        let reserved = cache.used_bytes;
        let mut batch = final_batch(&request);
        batch.messages.push(BridgeEnvelope::event(
            "session",
            "data.patch.batch",
            json!({"value":1}),
        ));
        let original = serde_json::to_vec(&batch).unwrap();
        let expected = container_ir::hex_digest(&original);
        cache.seal_complete_turn(reservation, &mut batch).unwrap();
        assert_eq!(batch.messages[0].payload["consumptionReceipt"], expected);
        let final_bytes = serde_json::to_vec(&batch).unwrap().len();
        assert_eq!(cache.used_bytes, reserved - 4096 + final_bytes + 64);
        assert_eq!(
            cache.entries[&request.request_id]
                .consumption_receipt
                .as_deref(),
            Some(expected.as_str())
        );
        let changed = {
            let mut batch = final_batch(&request);
            batch.messages.push(BridgeEnvelope::event(
                "session",
                "data.patch.batch",
                json!({"value":2}),
            ));
            container_ir::hex_digest(&serde_json::to_vec(&batch).unwrap())
        };
        assert_ne!(expected, changed);
        let before = cache.used_bytes;
        assert!(cache
            .consume(
                7,
                "lane",
                "1",
                &[ConsumptionReceipt {
                    sequence: "1".into(),
                    token: changed
                }]
            )
            .is_err());
        assert_eq!(cache.used_bytes, before);
        cache
            .consume(
                7,
                "lane",
                "1",
                &[ConsumptionReceipt {
                    sequence: "1".into(),
                    token: expected,
                }],
            )
            .unwrap();
        assert_eq!(cache.used_bytes, cache.base_bytes());
    }

    #[test]
    fn receipt_injection_failure_is_indeterminate_and_cannot_leak_a_usable_token() {
        for forged in [false, true] {
            let mut cache = consumable(BrowserTransactionFinalLimits::default());
            let request = consumable_request(1);
            let mut batch = final_batch(&request);
            let original = batch.clone();
            let reserved = serde_json::to_vec(&batch).unwrap().len() + 64;
            let reservation = execute(&mut cache, &request, reserved);
            if forged {
                batch.messages[0].payload["consumptionReceipt"] = json!("forged");
            }
            assert!(cache.seal_complete_turn(reservation, &mut batch).is_err());
            assert_eq!(batch, original);
            assert!(cache.entries[&request.request_id]
                .consumption_receipt
                .is_none());
            assert!(matches!(
                cache.entries[&request.request_id].state,
                FinalState::Indeterminate
            ));
            assert!(cache.reserve(7, &request, 4096).is_err());
            assert!(cache
                .consume(
                    7,
                    "lane",
                    "1",
                    &[ConsumptionReceipt {
                        sequence: "1".into(),
                        token: "0".repeat(64)
                    }]
                )
                .is_err());
        }
    }

    #[test]
    fn hard_epoch_retirement_keeps_wire_sequences_monotonic_and_old_ids_non_executable() {
        let mut cache = consumable(BrowserTransactionFinalLimits::default());
        let old = consumable_request(1);
        let (_, receipt) = seal_consumable(&mut cache, &old);
        cache.retire_epoch(8).unwrap();
        assert_eq!(cache.used_bytes, cache.base_bytes());
        assert_eq!(cache.sequence, 1);
        assert_eq!(cache.consumption.as_ref().unwrap().retired_through, 1);
        assert_eq!(
            cache.reserve(7, &old, 4096).unwrap_err().code,
            BridgeErrorCode::Cancelled
        );
        let mut old_in_new_epoch = old;
        old_in_new_epoch.payload["inputLifetimeRevision"] = json!("8");
        assert_eq!(
            cache.reserve(8, &old_in_new_epoch, 4096).unwrap_err().code,
            BridgeErrorCode::Cancelled
        );
        assert_eq!(
            cache
                .consume(7, "lane", "1", std::slice::from_ref(&receipt))
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        cache.consume(8, "lane", "1", &[receipt]).unwrap();
        let mut next = consumable_request(2);
        next.payload["inputLifetimeRevision"] = json!("8");
        let reservation = match cache.reserve(8, &next, 4096).unwrap() {
            BrowserTransactionAdmission::Execute(reservation) => reservation,
            other => panic!("new epoch continues next sequence: {other:?}"),
        };
        cache
            .seal_complete_turn(reservation, &mut final_batch(&next))
            .unwrap();
        cache.retire();
        assert!(cache.reserve(8, &next, 4096).is_err());
        assert!(cache.consume(8, "lane", "2", &[]).is_err());
        assert!(cache.retire_epoch(9).is_err());
    }

    #[test]
    fn consumption_and_sequence_exhaustion_fail_closed_without_overflow() {
        let mut cache = consumable(BrowserTransactionFinalLimits::default());
        cache.sequence = u64::MAX - 1;
        cache.consumption.as_mut().unwrap().retired_through = u64::MAX - 1;
        let request = consumable_request(u64::MAX);
        let (_, receipt) = seal_consumable(&mut cache, &request);
        cache
            .consume(7, "lane", &u64::MAX.to_string(), &[receipt])
            .unwrap();
        assert_eq!(cache.used_bytes, cache.base_bytes());
        assert!(cache.reserve(7, &request, 4096).is_err());
        let mut overflow = consumable_request(1);
        overflow.payload["transaction"]["sequence"] = json!("18446744073709551616");
        assert!(cache.reserve(7, &overflow, 4096).is_err());
        assert!(cache
            .consume(7, "lane", "18446744073709551616", &[])
            .is_err());
        assert_eq!(cache.sequence, u64::MAX);
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn consumption_payload_shape_and_receipt_vectors_remain_finite_even_for_old_watermarks() {
        let mut cache = consumable(BrowserTransactionFinalLimits {
            max_entries: 1,
            ..Default::default()
        });
        assert!(serde_json::from_value::<ConsumptionReceipt>(
            json!({"sequence":"1","token":"0".repeat(64),"extra":true})
        )
        .is_err());
        let (_, receipt) = seal_consumable(&mut cache, &consumable_request(1));
        cache
            .consume(7, "lane", "1", std::slice::from_ref(&receipt))
            .unwrap();
        for through in ["01", "+1", "-1", "", "1.0"] {
            assert!(cache.consume(7, "lane", through, &[]).is_err());
        }
        assert!(cache
            .consume(7, "lane", "1", &[receipt.clone(), receipt])
            .is_err());
        cache.consume(7, "lane", "0", &[]).unwrap();
        assert_eq!(cache.consumption.as_ref().unwrap().retired_through, 1);
    }

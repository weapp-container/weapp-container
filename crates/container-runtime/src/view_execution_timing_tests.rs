    use super::*;

    fn timed_batch() -> ViewEngineTimings {
        ViewEngineTimings {
            batches: 2,
            elapsed_ns: 17,
            input_encode_ns: 3,
            input_bytes: 21,
            document_registrations: 1,
            registered_render_batches: 0,
            vm_input_parse_ns: 4,
            execute_including_lazy_compile_ns: 5,
            vm_output_encode_ns: 2,
            output_decode_ns: 3,
            compile_ns: Some(1),
            last_batch_breakdown: None,
            last_batch: Some(
                serde_json::from_value(serde_json::json!({
                    "schemaVersion": 1, "engine": "quickjs", "modern": false,
                    "operation": "render", "batchSequence": "7",
                    "androidTraceEmitted": false
                }))
                .unwrap(),
            ),
        }
    }

    #[test]
    fn unknown_last_provider_clears_only_optional_batch_diagnostics() {
        let initial = timed_batch();
        let mut target = Some(initial.clone());
        collect_provider_timings(&mut target, None);
        let mut expected = initial;
        expected.last_batch = None;
        assert_eq!(target, Some(expected));
    }

    #[test]
    fn known_uninstrumented_provider_still_accumulates_legacy_stages() {
        let mut target = Some(timed_batch());
        let next = ViewEngineTimings {
            batches: 1,
            elapsed_ns: 11,
            ..ViewEngineTimings::default()
        };
        let mut expected = target.clone().unwrap();
        expected.accumulate(&next);
        collect_provider_timings(&mut target, Some(next));
        assert_eq!(target, Some(expected));
        assert!(target.unwrap().last_batch.is_none());
    }

    #[test]
    fn first_provider_receipt_and_absent_receipts_keep_original_collection_rules() {
        let mut target = None;
        collect_provider_timings(&mut target, None);
        assert!(target.is_none());
        let next = timed_batch();
        collect_provider_timings(&mut target, Some(next.clone()));
        assert_eq!(target, Some(next));
    }

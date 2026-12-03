    use super::*;
    #[test]
    fn log_manager_near_100kib_record_survives_actual_web_replay_wire() {
        let record = json!({"version":1,"source":"logManager","level":"log","kind":"explicit","name":"LogManager.log","arguments":{"roots":[0],"nodes":[{"type":"string","value":"x".repeat(100000)}]}});
        let message = record.to_string();
        let payload = json!({"messages":[{"op":"event.batch","payload":{"effects":[{"console":{"entries":[{"level":"log","message":message}]}}]}}]});
        let mut shared = Shared::default();
        shared.publish("bridge".into(), payload.clone());
        let event = shared.events.back().unwrap();
        assert_eq!(event.kind, "bridge");
        assert!(event.wire.len() < MAX_EVENT_BYTES);
        let text = std::str::from_utf8(&event.wire).unwrap();
        let data = text
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .unwrap();
        assert_eq!(serde_json::from_str::<Value>(data).unwrap(), payload);
        // The same full record also fits the stricter diagnostic-history sink.
        shared.push_diagnostic(json!({"source":"logManager","message":message}));
        assert_eq!(shared.diagnostic_history.len(), 1);
        assert_eq!(shared.diagnostic_history_dropped, 0);
        assert!(shared.diagnostic_history_bytes < MAX_DIAGNOSTIC_HISTORY_BYTES);
        assert_eq!(shared.diagnostic_history[0].value["message"], message);
    }

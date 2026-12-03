    use super::*;
    use crate::{EngineExecutionPolicy, Session, SessionConfig, SessionError};
    use serde_json::json;
    use std::time::Duration;

    fn manifest() -> ContainerManifestV1 {
        let mut manifest = ContainerManifestV1::default();
        manifest.compiler.commit = "view-execution-policy".into();
        manifest.app.app_json = "app.json".into();
        manifest.app.entry_module = "app.js".into();
        manifest.refresh_integrity().unwrap();
        manifest
    }

    fn configured_session() -> Session {
        Session::new(
            manifest(),
            SessionConfig {
                view_execution: crate::ViewExecutionPolicy {
                    batch_timeout_ms: 2_000,
                },
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn omitted_view_policy_preserves_fifty_ms_and_legacy_engine_defaults() {
        for config in [
            SessionConfig::default(),
            serde_json::from_value(json!({})).unwrap(),
            serde_json::from_value(json!({"view_execution": {}})).unwrap(),
        ] {
            assert_eq!(config.view_execution, ViewExecutionPolicy::default());
            assert_eq!(config.view_execution.batch_timeout_ms, 50);
            assert_eq!(config.engine_execution, EngineExecutionPolicy::default());
            let session = Session::new(manifest(), config).unwrap();
            assert_eq!(
                session.view_execution_budget().timeout,
                Duration::from_millis(50)
            );
        }
        assert_eq!(
            ViewExecutionBudget::default().timeout,
            Duration::from_millis(50)
        );
        assert!(serde_json::from_value::<ViewExecutionPolicy>(
            json!({"batch_timeout_ms": 50, "typo": true})
        )
        .is_err());
    }

    #[test]
    fn view_policy_rejects_zero_and_excessive_limits_before_engine_creation() {
        for value in [0, 86_400_001, u64::MAX] {
            for engine in [EngineKind::Quickjs, EngineKind::V8] {
                let config = SessionConfig {
                    engine,
                    view_execution: ViewExecutionPolicy {
                        batch_timeout_ms: value,
                    },
                    ..Default::default()
                };
                assert!(matches!(
                    Session::new(manifest(), config),
                    Err(SessionError::Config(_))
                ));
            }
        }
        for value in [1, 86_400_000] {
            ViewExecutionPolicy {
                batch_timeout_ms: value,
            }
            .validate()
            .unwrap();
        }
    }

    #[test]
    fn explicit_view_policy_roundtrips_and_reaches_the_effective_batch_budget() {
        let session = configured_session();
        let encoded = serde_json::to_value(session.config()).unwrap();
        assert_eq!(encoded["view_execution"]["batch_timeout_ms"], 2_000);
        let decoded: SessionConfig = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.view_execution, session.config().view_execution);
        assert_eq!(
            session.view_execution_budget().timeout,
            Duration::from_secs(2)
        );
    }

    #[test]
    fn configured_view_policy_cannot_extend_outer_engine_or_bridge_deadlines() {
        let mut session = configured_session();
        session.engine_turn_deadline = Instant::now().checked_add(Duration::from_millis(250));
        assert!(session.engine_turn_deadline.is_some());
        assert!(session.view_execution_budget().timeout <= Duration::from_millis(250));
        session.engine_turn_deadline = None;
        let now_ns = crate::SystemTime::now()
            .duration_since(crate::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        session
            .view_deadline_ns
            .set(Some(u64::try_from(now_ns + 125_000_000).unwrap()));
        assert!(session.view_execution_budget().timeout <= Duration::from_millis(125));
        session.view_deadline_ns.set(Some(1));
        assert_eq!(session.view_execution_budget().timeout, Duration::ZERO);
        session.engine_turn_deadline = Instant::now().checked_add(Duration::from_secs(1));
        assert_eq!(session.view_execution_budget().timeout, Duration::ZERO);
        session.view_deadline_ns.set(None);
        session.engine_turn_deadline = Some(Instant::now());
        assert_eq!(session.view_execution_budget().timeout, Duration::ZERO);
        session.engine_turn_deadline = None;
        assert_eq!(
            session.view_execution_budget().timeout,
            Duration::from_secs(2)
        );
    }

    #[test]
    fn configured_view_policy_does_not_reset_frontier_time_or_cancellation() {
        let session = configured_session();
        let parent = session.view_execution_budget();
        let child = remaining_budget(Instant::now(), &parent).unwrap();
        assert!(child.timeout <= parent.timeout);
        parent
            .cancellation
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(child.cancellation.load(std::sync::atomic::Ordering::SeqCst));
        session.view_deadline_ns.set(Some(1));
        let exhausted = session.view_execution_budget();
        assert_eq!(
            remaining_budget(Instant::now(), &exhausted)
                .unwrap_err()
                .code,
            BridgeErrorCode::Timeout
        );
    }

    #[test]
    fn view_policy_does_not_enable_unsupported_bounded_appservice_engines() {
        let result = Session::new(
            manifest(),
            SessionConfig {
                engine: EngineKind::V8,
                engine_execution: EngineExecutionPolicy {
                    turn_timeout_ms: Some(250),
                    bootstrap_timeout_ms: None,
                },
                view_execution: ViewExecutionPolicy {
                    batch_timeout_ms: 2_000,
                },
                ..Default::default()
            },
        );
        match result {
            Err(SessionError::EngineExecution(error)) => {
                assert_eq!(error.code, BridgeErrorCode::Engine)
            }
            _ => {
                panic!("View policy must not bypass the existing bounded AppService engine policy")
            }
        }
    }

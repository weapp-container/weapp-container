    use super::*;

    fn fresh() -> Session {
        let mut manifest = container_ir::ContainerManifestV1 {
            compiler: container_ir::CompilerInfo {
                name: "weapp-vite".into(),
                commit: "input-lifetime-fixture".into(),
                platform: "weapp".into(),
            },
            app: container_ir::AppInfo {
                app_json: "app.json".into(),
                entry_module: "app.js".into(),
            },
            ..Default::default()
        };
        manifest.refresh_integrity().unwrap();
        Session::new(manifest, SessionConfig::default()).unwrap()
    }

    #[test]
    fn soft_candidate_invalidation_does_not_create_a_hard_scheduler_loop() {
        let mut session = fresh();
        assert_eq!(session.input_lifetime_revision(), Some(0));
        for _ in 0..8 {
            session.invalidate_browser_candidate();
        }
        assert_eq!(session.input_lifetime_revision(), Some(0));
        session.invalidate_browser_presentation();
        assert_eq!(session.input_lifetime_revision(), Some(1));
        for _ in 0..8 {
            session.invalidate_browser_candidate();
        }
        assert_eq!(session.input_lifetime_revision(), Some(1));
    }

    #[test]
    fn lifetime_overflow_is_terminal_and_only_a_new_session_resets_namespace() {
        let mut session = fresh();
        session.input_lifetime_revision = Some(u64::MAX);
        session.invalidate_browser_presentation();
        assert_eq!(session.input_lifetime_revision(), None);
        assert!(session.engine_execution_is_faulted());
        assert!(session.ensure_engine_execution_healthy().is_err());
        session.invalidate_browser_presentation();
        assert_eq!(session.input_lifetime_revision(), None);
        assert_eq!(fresh().input_lifetime_revision(), Some(0));
    }

    #[test]
    fn interrupted_view_rejects_dom_ack_and_retires_contacts_without_guest_cancellation() {
        let mut session = fresh();
        let key = PresentationKey {
            session_id: session.config.session_id.clone(),
            page_id: 1,
            document_revision: 1,
            presentation_revision: 1,
            surface_generation: 1,
            profile: RendererProfile::WebView,
        };
        let permit = BrowserCommitPermit {
            version: VIEW_PRESENTATION_VERSION.into(),
            key: key.clone(),
            epoch: "1".into(),
            permit_id: "retired-permit".into(),
        };
        session.browser_view.contacts.insert(
            7,
            BrowserContact {
                key: key.clone(),
                target: "retired-target".into(),
                cancel_event: json!({"type":"touchcancel","handler":"mustNotRun"}),
                scopes: BTreeSet::from(["retired-scope".into()]),
                latest: BrowserTouch {
                    identifier: 7,
                    x: 1.0,
                    y: 1.0,
                    client_x: 1.0,
                    client_y: 1.0,
                    page_x: 1.0,
                    page_y: 1.0,
                },
                time_stamp: Some(1.0),
                receiver_snapshot: None,
            },
        );
        let lifecycle = session.app_service.lifecycle().state();
        session.view_execution.borrow_mut().inject_fault_for_test(
            container_core::ViewEngineError::new(
                container_core::ViewEngineErrorCode::Timeout,
                "original DOM frontier interruption",
            ),
        );
        assert!(!session.browser_key_is_current(&key));
        assert!(!session.is_browser_view_presented());
        assert!(!session.is_browser_view_pending(&key));
        assert!(session.browser_page_input(&key).is_none());
        let error = session
            .acknowledge_browser_presentation(&permit)
            .unwrap_err();
        assert_eq!(error.code, BridgeErrorCode::Engine);
        assert!(error.message.contains("original DOM frontier interruption"));
        assert!(session
            .settle_browser_contact_retirement("after interrupted graph")
            .is_err());
        let retirement = session.retire_browser_preview("host stopped").unwrap();
        assert!(session.browser_view.contacts.is_empty());
        assert_eq!(session.view.event_count, 0);
        assert!(retirement
            .messages
            .iter()
            .any(|message| message.op == "view.contacts.retired"
                && message.payload["delivered"] == false));
        let lifetime = session.input_lifetime_revision();
        session.retire_browser_preview("duplicate cleanup").unwrap();
        assert_eq!(session.input_lifetime_revision(), lifetime);
        assert_eq!(session.app_service.lifecycle().state(), lifecycle);
        assert!(!session.engine_execution_is_faulted());
    }

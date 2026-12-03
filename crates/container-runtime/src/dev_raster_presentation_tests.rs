    use super::*;
    use container_ir::{AppInfo, CompilerInfo, Route, RouteKind, Template};

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn enabled_native_engines() -> impl Iterator<Item = EngineKind> {
        [
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs,
            #[cfg(feature = "v8-native")]
            EngineKind::V8,
        ]
        .into_iter()
    }

    fn envelope(op: &str, payload: Value) -> BridgeEnvelope {
        BridgeEnvelope::request("raster-owner", format!("test-{op}"), op, payload)
    }

    fn init_fixture(explicit: bool) -> Session {
        // Exact-engine test builds exercise the selected provider; only a
        // build without native providers uses the existing headless boundary.
        let engine = if cfg!(feature = "quickjs-native") {
            EngineKind::Quickjs
        } else if cfg!(feature = "v8-native") {
            EngineKind::V8
        } else {
            EngineKind::Quickjs
        };
        init_fixture_for_engine(explicit, engine, None)
    }

    fn init_fixture_for_engine(
        explicit: bool,
        engine: EngineKind,
        source: Option<&[u8]>,
    ) -> Session {
        init_fixture_with_template(
            explicit,
            engine,
            source,
            "<view id=\"target\" style=\"width:2px;height:1px\">retained</view>",
        )
    }

    fn init_fixture_with_template(
        explicit: bool,
        engine: EngineKind,
        source: Option<&[u8]>,
        template: &str,
    ) -> Session {
        init_fixture_with_view_source(explicit, engine, source, template, None)
    }

    fn init_fixture_with_view_source(
        explicit: bool,
        engine: EngineKind,
        source: Option<&[u8]>,
        template: &str,
        wxs: Option<&[u8]>,
    ) -> Session {
        let native = engine_provider_compiled(engine);
        assert!(
            native || (source.is_none() && wxs.is_none()),
            "explicit source/WXS fixtures require the selected native engine provider"
        );
        // Authorization/geometry tests still use the complete bridge
        // handshake with the headless QuickJS boundary. They do not request
        // unsupported JavaScript execution. Native fixtures load real,
        // nonempty App/Page source instead of masquerading as headless ones.
        let executable_source = native.then(|| source.unwrap_or(b"App({}); Page({});"));
        let ast = container_ir::parse_wxml(template)
            .unwrap()
            .canonical_json()
            .unwrap();
        let ast_id = format!("sha256:{}", container_ir::hex_digest(&ast));
        let mut manifest = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "raster-owner".into(),
                platform: "weapp".into(),
            },
            app: AppInfo {
                app_json: "app.json".into(),
                entry_module: "app.js".into(),
            },
            routes: vec![Route {
                id: "route:pages/index/index".into(),
                path: "pages/index/index".into(),
                kind: RouteKind::Page,
                config: None,
                entry_module: "page.js".into(),
            }],
            templates: vec![Template {
                id: "template:pages/index/index.wxml".into(),
                wxml_ast: ast_id.clone(),
                bindings: Vec::new(),
                wxs_modules: Default::default(),
            }],
            ..Default::default()
        };
        for capability in [
            "getCurrentPages",
            "wx.createIntersectionObserver",
            "wx.pageScrollTo",
        ] {
            manifest
                .capabilities
                .insert(capability.into(), CapabilitySupport::Partial);
        }
        if let Some(source) = executable_source {
            manifest.modules.push(container_ir::Module {
                id: "module:app.js".into(),
                sha256: container_ir::hex_digest(source),
                format: container_ir::ModuleFormat::Commonjs,
                scope: container_ir::ModuleScope::App,
                dependencies: Vec::new(),
            });
        }
        if let Some(source) = wxs {
            let id = "wxs:shared/counter.wxs";
            manifest.view_scripts.push(container_ir::ViewScriptModule {
                id: id.into(),
                sha256: container_ir::hex_digest(source),
                dependencies: Vec::new(),
            });
            manifest.templates[0]
                .wxs_modules
                .insert("counter".into(), id.into());
        }
        manifest.refresh_integrity().unwrap();
        let mut session = Session::new(
            manifest,
            SessionConfig {
                session_id: "raster-owner".into(),
                engine,
                // These assert presentation/lifecycle semantics, not latency.
                // Keep finite headroom for cold native realms under parallel
                // test contention; the production default remains 50 ms and
                // budget conformance keeps its own explicit limits.
                view_execution: ViewExecutionPolicy {
                    batch_timeout_ms: 2_000,
                },
                host: HostMetadata {
                    window_width: 2,
                    window_height: 1,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        if explicit {
            session.enable_dev_raster_presentation().unwrap();
            session.enable_dev_raster_presentation().unwrap();
        }
        let mut blobs = BTreeMap::new();
        blobs.insert(ast_id, ast);
        if let Some(source) = wxs {
            blobs.insert(
                format!("sha256:{}", container_ir::hex_digest(source)),
                source.to_vec(),
            );
        }
        let mut payload = json!({"blobs":blobs});
        if let Some(source) = executable_source {
            payload["modules"] =
                json!([{"id":"module:app.js", "source":String::from_utf8_lossy(source)}]);
        }
        let init = session.dispatch(envelope(op::APP_INIT, payload));
        assert_eq!(init.messages[0].payload["ok"], true, "{init:?}");
        let launch = session.dispatch(envelope(op::APP_LIFECYCLE, json!({"event":"launch"})));
        assert_eq!(launch.messages[0].payload["ok"], true, "{launch:?}");
        let push = session.dispatch(envelope(op::PAGE_PUSH, json!({"path":"pages/index/index"})));
        assert_eq!(push.messages[0].payload["ok"], true, "{push:?}");
        let render = session.dispatch(envelope(
            op::RENDER_COMMIT,
            json!({
                "templateId":"template:pages/index/index.wxml",
                "useSessionResources":true,
                "viewport":{"x":0,"y":0,"width":2,"height":1}
            }),
        ));
        assert_eq!(render.messages[0].payload["ok"], true, "{render:?}");
        session
    }

    fn target(session: &Session) -> DevRasterPresentationTarget {
        let observation = session.accepted_page_observation().unwrap();
        DevRasterPresentationTarget {
            session_id: session.config.session_id.clone(),
            preview_id: "owned-preview".into(),
            preview_generation: 1,
            frame_id: 41,
            source_frame_id: observation.frame.frame_id,
            render_revision: observation.render_revision,
            config_generation: 1,
            logical_width: 2,
            logical_height: 1,
            width: observation.target.width,
            height: observation.target.height,
        }
    }

    fn query(session: &Session) -> Result<Value, BridgeError> {
        let payload = json!({"selector":"#target"});
        session
            .selector_query_single_result(payload.as_object().unwrap())
            .map(|(_, _, _, result)| result)
    }

    fn assert_input_waits(session: &mut Session) {
        assert!(!session.is_current_frame_presented());
        assert_eq!(query(session).unwrap_err().code, BridgeErrorCode::Render);
        let events = session.dispatch(envelope(op::EVENT_BATCH, json!({"events":[]})));
        assert_eq!(events.messages[0].payload["ok"], false);
        assert_eq!(events.messages[0].payload["error"]["code"], "ERR_CANCELLED");
    }

    #[test]
    fn rejected_layout_ack_never_marks_a_pending_ticket_successful() {
        let mut session = init_fixture(true);
        session.config.view_execution.batch_timeout_ms = 50;
        let ticket = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        // Fault injection: retain the old pixels and ticket while removing
        // their layout provenance, as a failed coordinate transition does.
        session.skia_frame_authority = None;
        for _ in 0..2 {
            assert_eq!(
                session
                    .acknowledge_dev_raster_presentation(&ticket)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Cancelled
            );
            assert!(
                !session
                    .dev_raster_presentation
                    .lease
                    .as_ref()
                    .unwrap()
                    .acknowledged
            );
        }
        assert!(session.dev_raster_publication_context().is_none());
        assert!(session
            .arm_dev_raster_presentation(target(&session))
            .is_err());
        assert_input_waits(&mut session);
    }

    #[test]
    fn size_round_trip_cannot_arm_a_new_ticket_for_old_pixels() {
        let mut session = init_fixture(true);
        session.config.view_execution.batch_timeout_ms = 50;
        let ticket = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap();
        session.notify_viewport_resize(3, 1).unwrap();
        session.notify_viewport_resize(2, 1).unwrap();
        let mut replacement = target(&session);
        replacement.preview_generation += 1;
        assert!(session.arm_dev_raster_presentation(replacement).is_err());
        assert!(session
            .acknowledge_dev_raster_presentation(&ticket)
            .is_err());
        assert_input_waits(&mut session);
    }

    #[test]
    fn legacy_raster_keeps_synchronous_publication_and_revision_ack() {
        let mut session = init_fixture(false);
        assert_eq!(
            session.raster_presentation_policy(),
            RasterPresentationPolicy::Synchronous
        );
        assert!(session.is_current_frame_presented());
        assert!(session.observer_frame_valid);
        assert!(query(&session).unwrap().is_object());
        let revision = session.render_revision();
        assert!(session
            .acknowledge_presentation(revision)
            .unwrap()
            .messages
            .is_empty());
        session.suspend_dev_raster_presentation();
        assert!(session.is_current_frame_presented());
    }

    #[test]
    fn runtime_acceptance_and_ticket_arming_do_not_authorize_presentation() {
        let mut session = init_fixture(true);
        let revision = session.render_revision();
        assert!(!session.observer_frame_valid);
        assert!(session.pending_presentation.is_some());
        assert_input_waits(&mut session);
        assert_eq!(
            session.acknowledge_presentation(revision).unwrap_err().code,
            BridgeErrorCode::UnsupportedCapability
        );
        let expected = target(&session);
        let ticket = session
            .arm_dev_raster_presentation(expected.clone())
            .unwrap();
        assert_eq!(
            session.arm_dev_raster_presentation(expected).unwrap(),
            ticket
        );
        assert_input_waits(&mut session);
        session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap();
        assert!(session.is_current_frame_presented());
        assert!(session.observer_frame_valid);
        assert!(query(&session).unwrap().is_object());
        assert!(session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap()
            .messages
            .is_empty());
    }

    #[test]
    fn view_timeout_revokes_both_pending_and_acknowledged_raster_tickets() {
        for acknowledge_before_fault in [false, true] {
            let mut session = init_fixture(true);
            let publication = target(&session);
            let ticket = session
                .arm_dev_raster_presentation(publication.clone())
                .unwrap();
            if acknowledge_before_fault {
                session
                    .acknowledge_dev_raster_presentation(&ticket)
                    .unwrap();
                assert!(session.is_current_frame_presented());
            }
            let page = session.app_service.pages().current().unwrap().clone();
            let lifecycle = session.app_service.lifecycle().state();
            session.view_execution.borrow_mut().inject_fault_for_test(
                container_core::ViewEngineError::new(
                    container_core::ViewEngineErrorCode::Timeout,
                    "typed test frontier timeout",
                ),
            );

            assert!(!session.is_current_frame_presented());
            assert!(session.arm_dev_raster_presentation(publication).is_err());
            let error = session
                .acknowledge_dev_raster_presentation(&ticket)
                .unwrap_err();
            assert_eq!(error.code, BridgeErrorCode::Engine);
            assert!(error.message.contains("ERR_VIEW_REQUIRES_RESET"));
            assert!(query(&session).is_err());
            assert!(session.retire_faulted_view_authority());
            assert!(session.dev_raster_presentation.lease.is_none());
            assert!(session.accepted_page_observation().is_some());
            assert!(session
                .acknowledge_dev_raster_presentation(&ticket)
                .is_err());
            assert_eq!(session.app_service.pages().current(), Some(&page));
            assert_eq!(session.app_service.lifecycle().state(), lifecycle);
            assert!(!session.engine_execution_is_faulted());
        }
    }

    #[test]
    fn exact_ticket_is_required_for_every_transport_preview_and_geometry_field() {
        let mut session = init_fixture(true);
        let ticket = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        let serialized = serde_json::to_value(&ticket).unwrap();
        for (field, replacement) in [
            ("sessionId", json!("retired-session")),
            ("previewId", json!("mirror-preview")),
            ("previewGeneration", json!("2")),
            ("frameId", json!("42")),
            ("sourceFrameId", json!("9001")),
            ("renderRevision", json!("9001")),
            ("configGeneration", json!("2")),
            ("logicalWidth", json!(3)),
            ("logicalHeight", json!(3)),
            ("width", json!(3)),
            ("height", json!(3)),
        ] {
            let mut wrong = serialized.clone();
            wrong["target"][field] = replacement;
            let wrong = serde_json::from_value(wrong).unwrap();
            assert_eq!(
                session
                    .acknowledge_dev_raster_presentation(&wrong)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Cancelled,
                "{field}"
            );
            assert_input_waits(&mut session);
        }
        for (field, replacement) in [
            ("version", json!("2.0")),
            ("presentationEpoch", json!("01")),
        ] {
            let mut wrong = serialized.clone();
            wrong[field] = replacement;
            let wrong = serde_json::from_value(wrong).unwrap();
            assert_eq!(
                session
                    .acknowledge_dev_raster_presentation(&wrong)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Cancelled
            );
        }
        session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap();
        assert!(session.is_current_frame_presented());
    }

    #[test]
    fn target_identity_wire_preserves_full_u64_range_as_canonical_strings() {
        let session = init_fixture(true);
        for boundary in [9_007_199_254_740_993, u64::MAX] {
            let mut value = target(&session);
            value.preview_generation = boundary;
            value.frame_id = boundary;
            value.source_frame_id = boundary;
            value.render_revision = boundary;
            value.config_generation = boundary;
            let wire = serde_json::to_string(&value).unwrap();
            let encoded: Value = serde_json::from_str(&wire).unwrap();
            for field in [
                "previewGeneration",
                "frameId",
                "sourceFrameId",
                "renderRevision",
                "configGeneration",
            ] {
                assert_eq!(encoded[field], boundary.to_string());
            }
            let decoded: DevRasterPresentationTarget = serde_json::from_str(&wire).unwrap();
            assert_eq!(decoded, value);
        }
    }

    #[test]
    fn target_identity_wire_rejects_numbers_noncanonical_strings_overflow_and_unknown_fields() {
        let session = init_fixture(true);
        let baseline = serde_json::to_value(target(&session)).unwrap();
        for field in [
            "previewGeneration",
            "frameId",
            "sourceFrameId",
            "renderRevision",
            "configGeneration",
        ] {
            for invalid in [
                json!(1),
                json!(9_007_199_254_740_993_u64),
                json!(u64::MAX),
                json!(""),
                json!("01"),
                json!("+1"),
                json!("-1"),
                json!(" 1"),
                json!("1 "),
                json!("1e0"),
                json!("1.0"),
                json!("18446744073709551616"),
                Value::Null,
            ] {
                let mut wire = baseline.clone();
                wire[field] = invalid;
                assert!(
                    serde_json::from_value::<DevRasterPresentationTarget>(wire).is_err(),
                    "{field} must reject numeric or noncanonical identity"
                );
            }
        }
        let mut unknown = baseline;
        unknown["unknownIdentity"] = json!("1");
        assert!(serde_json::from_value::<DevRasterPresentationTarget>(unknown).is_err());
    }

    #[test]
    fn owner_disconnect_requires_a_new_epoch_even_for_identical_pixels() {
        let mut session = init_fixture(true);
        let target = target(&session);
        let first = session.arm_dev_raster_presentation(target.clone()).unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let pixels = session.render_snapshot().unwrap();
        let revision = session.render_revision();
        session.suspend_dev_raster_presentation();
        assert_input_waits(&mut session);
        assert_eq!(
            session
                .acknowledge_dev_raster_presentation(&first)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        let next = session.arm_dev_raster_presentation(target).unwrap();
        assert_ne!(first.presentation_epoch, next.presentation_epoch);
        assert_eq!(
            session
                .acknowledge_dev_raster_presentation(&first)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        session.acknowledge_dev_raster_presentation(&next).unwrap();
        assert!(session.is_current_frame_presented());
        assert_eq!(session.render_revision(), revision);
        assert_eq!(session.render_snapshot().unwrap(), pixels);
    }

    #[test]
    fn unchanged_density_keeps_exact_acknowledged_ticket_without_consuming_an_epoch() {
        let mut session = init_fixture(true);
        let target = target(&session);
        let first = session.arm_dev_raster_presentation(target.clone()).unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let revision = session.render_revision();
        let next_epoch = session.dev_raster_presentation.next_epoch;
        let input = session.last_frame_input(revision).cloned();
        // FPS-only owners can accept an unchanged density candidate without
        // invalidating the only immutable publication that remains on screen.
        let receipt = session
            .prepare_dev_density(1.0)
            .unwrap()
            .unwrap()
            .accept_with_retirement();
        assert_eq!(session.render_revision(), revision);
        assert_eq!(session.last_frame_input(revision), input.as_ref());
        assert_eq!(session.dev_raster_presentation.next_epoch, next_epoch);
        assert_eq!(session.arm_dev_raster_presentation(target).unwrap(), first);
        assert!(session
            .acknowledge_dev_raster_presentation(&first)
            .unwrap()
            .messages
            .is_empty());
        assert!(session.is_current_frame_presented());
        drop(receipt);
    }

    #[test]
    fn dropped_prepared_ticket_keeps_exact_live_authority_and_epoch() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let epoch = session.dev_raster_presentation.next_epoch;
        let mut next_target = target(&session);
        next_target.frame_id += 1;
        let prepared = session
            .prepare_dev_raster_presentation(next_target.clone())
            .unwrap();
        let unpublished = prepared.ticket().clone();
        drop(prepared);
        assert_eq!(session.dev_raster_presentation.next_epoch, epoch);
        assert!(session.is_current_frame_presented());
        assert_eq!(
            session
                .acknowledge_dev_raster_presentation(&unpublished)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        assert!(session
            .acknowledge_dev_raster_presentation(&first)
            .unwrap()
            .messages
            .is_empty());
        let prepared = session
            .prepare_dev_raster_presentation(next_target)
            .unwrap();
        assert_eq!(prepared.ticket(), &unpublished);
        let receipt = prepared.accept();
        assert_eq!(receipt._retired.as_ref().unwrap().ticket, first);
        assert!(receipt._retired.as_ref().unwrap().acknowledged);
        assert_input_waits(&mut session);
        session
            .acknowledge_dev_raster_presentation(&unpublished)
            .unwrap();
        assert!(session.is_current_frame_presented());
        drop(receipt);
    }

    #[test]
    fn duplicate_preparation_preserves_acknowledgment_even_after_epoch_exhaustion() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        session.dev_raster_presentation.next_epoch = None;
        let prepared = session
            .prepare_dev_raster_presentation(first.target.clone())
            .unwrap();
        assert_eq!(prepared.ticket(), &first);
        let receipt = prepared.accept();
        assert!(receipt._retired.is_none());
        assert!(session.is_current_frame_presented());
        assert!(session
            .acknowledge_dev_raster_presentation(&first)
            .unwrap()
            .messages
            .is_empty());
        let no_change = session.prepare_dev_density(1.0).unwrap().unwrap();
        assert!(!no_change.picture().density_changed());
        drop(no_change.accept_with_retirement());
        assert!(session.is_current_frame_presented());
        let mut replacement = first.target.clone();
        replacement.frame_id += 1;
        assert_eq!(
            session
                .prepare_dev_raster_presentation(replacement)
                .err()
                .unwrap()
                .code,
            BridgeErrorCode::Render
        );
        assert!(session.is_current_frame_presented());
        assert_eq!(session.dev_raster_presentation.next_epoch, None);
        drop(receipt);
    }

    #[test]
    fn dropping_the_last_prepared_epoch_does_not_consume_its_identity() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        session.dev_raster_presentation.next_epoch = Some(u64::MAX);
        let mut next_target = first.target.clone();
        next_target.frame_id += 1;
        let prepared = session
            .prepare_dev_raster_presentation(next_target.clone())
            .unwrap();
        assert_eq!(prepared.ticket().presentation_epoch, u64::MAX.to_string());
        drop(prepared);
        assert_eq!(session.dev_raster_presentation.next_epoch, Some(u64::MAX));
        assert!(session.is_current_frame_presented());
        let prepared = session
            .prepare_dev_raster_presentation(next_target)
            .unwrap();
        let ticket = prepared.ticket().clone();
        drop(prepared.accept());
        assert_eq!(session.dev_raster_presentation.next_epoch, None);
        session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap();
        assert!(session.is_current_frame_presented());
    }

    fn density_target(
        mut target: DevRasterPresentationTarget,
        density: &crate::PreparedDevDensity<'_>,
    ) -> DevRasterPresentationTarget {
        target.frame_id += 1;
        target.config_generation += 1;
        target.source_frame_id = density.picture().frame().frame_id;
        target.render_revision = density.picture().render_revision();
        target.width = density.picture().target().width;
        target.height = density.picture().target().height;
        target
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn dropped_density_ticket_keeps_picture_input_ack_and_unpublished_epoch() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let revision = session.render_revision();
        let input = session.last_frame_input(revision).cloned();
        let epoch = session.dev_raster_presentation.next_epoch;
        let pixels = session.render_snapshot().unwrap();
        let mut prepared = session.prepare_dev_density(0.9).unwrap().unwrap();
        let target = density_target(first.target.clone(), &prepared);
        let unpublished = prepared
            .prepare_raster_presentation(target)
            .unwrap()
            .clone();
        assert_eq!(unpublished.target.render_revision, revision + 1);
        drop(prepared);
        assert_eq!(session.render_revision(), revision);
        assert_eq!(session.render_snapshot().unwrap(), pixels);
        assert_eq!(session.last_frame_input(revision), input.as_ref());
        assert_eq!(session.dev_raster_presentation.next_epoch, epoch);
        assert_eq!(
            session
                .acknowledge_dev_raster_presentation(&unpublished)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        assert!(session
            .acknowledge_dev_raster_presentation(&first)
            .unwrap()
            .messages
            .is_empty());
        assert!(session.is_current_frame_presented());
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn prepared_density_validates_candidate_metadata_before_replacing_old_authority() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let epoch = session.dev_raster_presentation.next_epoch;
        let mut density = session.prepare_dev_density(0.9).unwrap().unwrap();
        let exact = density_target(first.target.clone(), &density);
        for change in 0..12 {
            let mut invalid = exact.clone();
            match change {
                0 => invalid.session_id.push_str("-stale"),
                1 => invalid.preview_id = "unsafe.id".into(),
                2 => invalid.preview_generation = 0,
                3 => invalid.frame_id = 0,
                4 => invalid.config_generation = 0,
                5 => invalid.source_frame_id += 1,
                6 => invalid.render_revision = first.target.render_revision,
                7 => invalid.logical_width += 1,
                8 => invalid.logical_height += 1,
                9 => invalid.width += 1,
                10 => invalid.height += 1,
                _ => invalid.preview_id.clear(),
            }
            assert_eq!(
                density
                    .prepare_raster_presentation(invalid)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Cancelled
            );
            assert!(density.presentation_ticket().is_none());
        }
        drop(density);
        assert_eq!(session.dev_raster_presentation.next_epoch, epoch);
        assert_eq!(session.render_revision(), first.target.render_revision);
        assert!(session.is_current_frame_presented());
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn exhausted_density_ticket_is_rejected_before_any_picture_or_input_move() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let revision = session.render_revision();
        let input = session.last_frame_input(revision).cloned();
        session.dev_raster_presentation.next_epoch = None;
        let mut density = session.prepare_dev_density(0.9).unwrap().unwrap();
        let exact = density_target(first.target.clone(), &density);
        assert_eq!(
            density.prepare_raster_presentation(exact).unwrap_err().code,
            BridgeErrorCode::Render
        );
        drop(density);
        assert_eq!(session.render_revision(), revision);
        assert_eq!(session.last_frame_input(revision), input.as_ref());
        assert!(session.is_current_frame_presented());
        assert!(session
            .acknowledge_dev_raster_presentation(&first)
            .unwrap()
            .messages
            .is_empty());
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn same_pixels_new_density_installs_only_its_exact_prepared_ticket() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let pixels = session.render_snapshot().unwrap();
        let revision = session.render_revision();
        let epoch = session.dev_raster_presentation.next_epoch;
        let viewport = session.accepted_page_observation().unwrap().frame.viewport;
        session
            .skia_backend
            .renderer
            .ensure_mut()
            .configure_render_target(viewport, 0.9)
            .unwrap();
        assert_eq!(
            session
                .skia_backend
                .renderer
                .peek()
                .unwrap()
                .accepted_render_scale(),
            Some(1.0)
        );
        let mut density = session.prepare_dev_density(0.9).unwrap().unwrap();
        assert_eq!(
            density.picture().target(),
            RenderTargetSize {
                width: 2,
                height: 1
            }
        );
        assert!(density.picture().density_changed());
        let exact = density_target(first.target.clone(), &density);
        let ticket = density.prepare_raster_presentation(exact).unwrap().clone();
        let receipt = density.accept_with_retirement();
        assert_eq!(receipt.render_revision(), revision + 1);
        assert_eq!(session.render_snapshot().unwrap(), pixels);
        assert_eq!(
            session.dev_raster_presentation.next_epoch,
            epoch.and_then(|value| value.checked_add(1))
        );
        assert_input_waits(&mut session);
        assert_eq!(
            session
                .acknowledge_dev_raster_presentation(&first)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap();
        assert!(session.is_current_frame_presented());
        assert!(session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap()
            .messages
            .is_empty());
        drop(receipt);
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn changed_density_without_a_prepared_publication_retires_old_exact_authority() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let epoch = session.dev_raster_presentation.next_epoch;
        let receipt = session
            .prepare_dev_density(0.9)
            .unwrap()
            .unwrap()
            .accept_with_retirement();
        assert_input_waits(&mut session);
        assert_eq!(session.dev_raster_presentation.next_epoch, epoch);
        assert_eq!(
            session
                .acknowledge_dev_raster_presentation(&first)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        let mut publication = target(&session);
        publication.config_generation += 1;
        publication.frame_id += 1;
        let next = session.arm_dev_raster_presentation(publication).unwrap();
        assert_ne!(next.presentation_epoch, first.presentation_epoch);
        session.acknowledge_dev_raster_presentation(&next).unwrap();
        assert!(session.is_current_frame_presented());
        drop(receipt);
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    #[test]
    fn prepared_density_publication_never_replays_stateful_view_or_ready_in_either_engine() {
        let source = br#"
            var ready = 0;
            App({});
            Page({data:{count:1},onReady:function(){ready++;}});
            exports.inspect = function(){return ready;};
        "#;
        for engine in enabled_native_engines() {
            let mut session = init_fixture_with_view_source(
                true,
                engine,
                Some(source),
                r#"<wxs module="counter" src="../../shared/counter.wxs"/><view id="target" data-call="{{counter.next()}}" data-count="{{count}}" style="width:2px;height:1px"/>"#,
                Some(b"var calls=0;exports.next=function(){calls++;return calls;};"),
            );
            let attribute = |session: &Session| {
                session
                    .skia_backend
                    .renderer
                    .last_frame()
                    .unwrap()
                    .query("#target", false)
                    .unwrap()[0]
                    .attributes["data-call"]
                    .clone()
            };
            let ready = |session: &mut Session| {
                let batch = session.dispatch(envelope(
                    op::MODULE_CALL,
                    json!({"moduleId":"module:app.js","export":"inspect","args":[]}),
                ));
                assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
                batch.messages[0].payload["result"][0].clone()
            };
            assert_eq!(attribute(&session), "1");
            assert_eq!(ready(&mut session), 0);
            let first = session
                .arm_dev_raster_presentation(target(&session))
                .unwrap();
            session.acknowledge_dev_raster_presentation(&first).unwrap();
            assert_eq!(ready(&mut session), 1);
            let view_revision = session.view.revision;
            let input_lifetime = session.input_lifetime_revision;
            let mut density = session.prepare_dev_density(0.9).unwrap().unwrap();
            let next_target = density_target(first.target.clone(), &density);
            let next = density
                .prepare_raster_presentation(next_target)
                .unwrap()
                .clone();
            let receipt = density.accept_with_retirement();
            assert_eq!(attribute(&session), "1");
            assert_eq!(ready(&mut session), 1);
            assert!(session.dev_raster_target_is_current(&next.target));
            session.acknowledge_dev_raster_presentation(&next).unwrap();
            assert_eq!(ready(&mut session), 1);
            assert_eq!(attribute(&session), "1");
            drop(receipt);
            drop(
                session
                    .prepare_dev_density(0.9)
                    .unwrap()
                    .unwrap()
                    .accept_with_retirement(),
            );
            let mut dropped = session.prepare_dev_density(0.8).unwrap().unwrap();
            let target = density_target(next.target.clone(), &dropped);
            dropped.prepare_raster_presentation(target).unwrap();
            drop(dropped);
            assert_eq!(session.view.revision, view_revision);
            assert_eq!(session.input_lifetime_revision, input_lifetime);
            assert_eq!(attribute(&session), "1");
            let page = session.app_service.pages().current().unwrap().id;
            let patch = session.dispatch(envelope(
                op::DATA_PATCH_BATCH,
                json!({
                    "pageId":page.0,"patches":[{"path":"count","op":"set","value":2}]
                }),
            ));
            assert_eq!(patch.messages[0].payload["ok"], true, "{patch:?}");
            let render = session.dispatch(envelope(
                op::RENDER_COMMIT,
                json!({
                    "templateId":"template:pages/index/index.wxml", "useSessionResources":true,
                    "viewport":{"x":0,"y":0,"width":2,"height":1}
                }),
            ));
            assert_eq!(render.messages[0].payload["ok"], true, "{render:?}");
            assert_eq!(
                attribute(&session),
                "2",
                "explicit render detects hidden stateful evaluations during density preparation"
            );
            assert_eq!(ready(&mut session), 1);
        }
    }

    #[test]
    fn effective_density_backend_preparation_preserves_exact_old_picture_input_and_authority() {
        let mut session = init_fixture(true);
        let first = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session.acknowledge_dev_raster_presentation(&first).unwrap();
        let revision = session.render_revision();
        let input = session.last_frame_input(revision).cloned();
        let pixels = session.render_snapshot().unwrap();
        let epoch = session.dev_raster_presentation.next_epoch;
        let mut prepared = session.prepare_dev_density(0.9).unwrap().unwrap();
        let exact = density_target(first.target.clone(), &prepared);
        prepared.prepare_raster_presentation(exact).unwrap();
        drop(prepared);
        assert_eq!(session.render_revision(), revision);
        assert_eq!(session.last_frame_input(revision), input.as_ref());
        assert_eq!(session.render_snapshot().unwrap(), pixels);
        assert_eq!(session.dev_raster_presentation.next_epoch, epoch);
        assert!(session.is_current_frame_presented());
        assert!(session
            .acknowledge_dev_raster_presentation(&first)
            .unwrap()
            .messages
            .is_empty());
    }

    #[test]
    fn hide_show_cannot_revive_same_numeric_revision_authority() {
        let mut session = init_fixture(true);
        let ticket = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap();
        for event in ["hide", "show"] {
            let batch = session.dispatch(envelope(op::APP_LIFECYCLE, json!({"event":event})));
            assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
            assert_input_waits(&mut session);
            assert_eq!(
                session
                    .acknowledge_dev_raster_presentation(&ticket)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Cancelled
            );
        }
    }

    #[test]
    fn unrestricted_renderer_borrow_retires_authority() {
        let mut session = init_fixture(true);
        let ticket = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        session
            .acknowledge_dev_raster_presentation(&ticket)
            .unwrap();
        let _ = session.renderer_mut();
        assert_input_waits(&mut session);
        assert_eq!(
            session
                .acknowledge_dev_raster_presentation(&ticket)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        assert_eq!(
            session
                .acknowledge_presentation(ticket.target.render_revision)
                .unwrap_err()
                .code,
            BridgeErrorCode::UnsupportedCapability
        );
    }

    #[test]
    fn policy_opt_in_is_idempotent_before_init_and_cannot_upgrade_a_live_session() {
        let mut legacy = init_fixture(false);
        assert_eq!(
            legacy.enable_dev_raster_presentation().unwrap_err().code,
            BridgeErrorCode::InvalidRequest
        );
        let mut explicit = init_fixture(true);
        explicit.enable_dev_raster_presentation().unwrap();
        assert_input_waits(&mut explicit);
    }

    #[test]
    fn exhaustion_never_reuses_an_issued_epoch_or_reenables_revision_only_ack() {
        let mut session = init_fixture(true);
        session.dev_raster_presentation.next_epoch = Some(u64::MAX);
        let ticket = session
            .arm_dev_raster_presentation(target(&session))
            .unwrap();
        assert_eq!(ticket.presentation_epoch, u64::MAX.to_string());
        session.suspend_dev_raster_presentation();
        assert_eq!(
            session
                .arm_dev_raster_presentation(target(&session))
                .unwrap_err()
                .code,
            BridgeErrorCode::Render
        );
        assert_input_waits(&mut session);
        assert_eq!(
            session
                .acknowledge_presentation(ticket.target.render_revision)
                .unwrap_err()
                .code,
            BridgeErrorCode::UnsupportedCapability
        );
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    #[test]
    fn real_engine_page_ready_waits_for_receipt_and_runs_once() {
        let source = br#"
            var ready = 0;
            App({});
            Page({onReady:function(){ready += 1;}});
            exports.readyCount = function(){return ready;};
        "#;
        for engine in enabled_native_engines() {
            for explicit in [false, true] {
                let mut session = init_fixture_for_engine(explicit, engine, Some(source));
                let count = |session: &mut Session| {
                    let batch = session.dispatch(envelope(
                        op::MODULE_CALL,
                        json!({
                            "moduleId":"module:app.js", "export":"readyCount", "args":[]
                        }),
                    ));
                    assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
                    batch.messages[0].payload["result"].clone()
                };
                assert_eq!(count(&mut session), json!([if explicit { 0 } else { 1 }]));
                if explicit {
                    assert_input_waits(&mut session);
                    let ticket = session
                        .arm_dev_raster_presentation(target(&session))
                        .unwrap();
                    assert_eq!(count(&mut session), json!([0]));
                    session
                        .acknowledge_dev_raster_presentation(&ticket)
                        .unwrap();
                    assert_eq!(count(&mut session), json!([1]));
                    session
                        .acknowledge_dev_raster_presentation(&ticket)
                        .unwrap();
                    assert_eq!(count(&mut session), json!([1]));
                    session.suspend_dev_raster_presentation();
                    let next = session
                        .arm_dev_raster_presentation(target(&session))
                        .unwrap();
                    session.acknowledge_dev_raster_presentation(&next).unwrap();
                    assert_eq!(count(&mut session), json!([1]));
                }
            }
        }
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    #[test]
    fn native_retained_manifest_ready_survives_owner_retirement_once() {
        let source = br#"
            var ready = 0;
            App({});
            Page({onReady:function(){ready += 1;}});
            exports.readyCount = function(){return ready;};
        "#;
        for engine in enabled_native_engines() {
            let mut session = init_fixture_for_engine(true, engine, Some(source));
            let count = |session: &mut Session| {
                let batch = session.dispatch(envelope(
                    op::MODULE_CALL,
                    json!({"moduleId":"module:app.js","export":"readyCount","args":[]}),
                ));
                assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
                batch.messages[0].payload["result"].clone()
            };
            let revision = session.render_revision();
            let original = session
                .arm_dev_raster_presentation(target(&session))
                .unwrap();
            assert_eq!(count(&mut session), json!([0]));
            session.retire_dev_preview("first-preview-binding").unwrap();
            assert!(session.pending_presentation.is_none());
            assert!(session.has_current_skia_scene());
            assert_input_waits(&mut session);
            assert_eq!(
                session
                    .acknowledge_dev_raster_presentation(&original)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Cancelled
            );
            assert_eq!(count(&mut session), json!([0]));
            let mut next_target = target(&session);
            next_target.preview_generation = 2;
            let next = session.arm_dev_raster_presentation(next_target).unwrap();
            assert_ne!(next.presentation_epoch, original.presentation_epoch);
            assert_eq!(count(&mut session), json!([0]));
            session.acknowledge_dev_raster_presentation(&next).unwrap();
            assert_eq!(count(&mut session), json!([1]));
            session.acknowledge_dev_raster_presentation(&next).unwrap();
            assert_eq!(count(&mut session), json!([1]));
            session
                .retire_dev_preview("second-preview-binding")
                .unwrap();
            assert_input_waits(&mut session);
            let mut last_target = target(&session);
            last_target.preview_generation = 3;
            let last = session.arm_dev_raster_presentation(last_target).unwrap();
            session.acknowledge_dev_raster_presentation(&last).unwrap();
            assert_eq!(count(&mut session), json!([1]));
            assert_eq!(session.render_revision(), revision);
        }
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    #[test]
    fn reconnected_lease_observes_suspended_registration_after_timer_consumes_pending_work() {
        let source = br#"
            var ready = 0, timers = 0, observed = [];
            App({});
            Page({onReady:function(){ready += 1;}});
            exports.observe = function() {
                var page = getCurrentPages()[0];
                var observer = wx.createIntersectionObserver(page, {thresholds:[0]});
                observer.relativeToViewport().observe('#target', function(value) {
                    observed.push(value.intersectionRatio);
                    page.setData({observerCount:observed.length});
                });
            };
            exports.scheduleTimer = function() {
                setTimeout(function(){timers += 1;}, 0);
            };
            exports.inspect = function() {
                return {ready:ready,timers:timers,observed:observed.slice()};
            };
        "#;
        for engine in enabled_native_engines() {
            let mut session = init_fixture_for_engine(true, engine, Some(source));
            let call = |session: &mut Session, name: &str| {
                let batch = session.dispatch(envelope(
                    op::MODULE_CALL,
                    json!({"moduleId":"module:app.js","export":name,"args":[]}),
                ));
                assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
                batch.messages[0].payload["result"][0].clone()
            };
            let first = session
                .arm_dev_raster_presentation(target(&session))
                .unwrap();
            session.acknowledge_dev_raster_presentation(&first).unwrap();
            let revision = session.render_revision();
            assert_eq!(
                call(&mut session, "inspect"),
                json!({
                    "ready":1,"timers":0,"observed":[]
                })
            );

            // Disconnect keeps pixels but withdraws geometry. Register the
            // real JS callback while suspended, then let a real timer turn
            // consume the pending observation marker without a usable frame.
            session.suspend_dev_raster_presentation();
            call(&mut session, "observe");
            assert!(session.observer_observation_pending);
            call(&mut session, "scheduleTimer");
            let suspended = session.poll_timers(unix_now_ns().saturating_add(1_000_000_000));
            assert!(!suspended
                .messages
                .iter()
                .any(|message| message.payload["type"] == "observer.batch"));
            assert!(!session.observer_observation_pending);
            assert_input_waits(&mut session);
            assert_eq!(
                call(&mut session, "inspect"),
                json!({
                    "ready":1,"timers":1,"observed":[]
                })
            );
            assert_eq!(session.render_revision(), revision);

            let mut reconnect_target = target(&session);
            reconnect_target.preview_generation += 1;
            let reconnect = session
                .arm_dev_raster_presentation(reconnect_target)
                .unwrap();
            assert_ne!(reconnect.presentation_epoch, first.presentation_epoch);
            assert_eq!(
                reconnect.target.render_revision,
                first.target.render_revision
            );
            assert_input_waits(&mut session);
            let accepted = session
                .acknowledge_dev_raster_presentation(&reconnect)
                .unwrap();
            let batches: Vec<_> = accepted
                .messages
                .iter()
                .filter(|message| message.payload["type"] == "observer.batch")
                .collect();
            assert_eq!(batches.len(), 1, "{accepted:?}");
            assert_eq!(
                batches[0].payload["observations"].as_array().unwrap().len(),
                1
            );
            let observed = call(&mut session, "inspect");
            assert_eq!(observed["ready"], 1);
            assert_eq!(observed["timers"], 1);
            assert_eq!(observed["observed"].as_array().unwrap().len(), 1);
            assert_eq!(observed["observed"][0].as_f64(), Some(1.0));
            assert_eq!(
                session.app_service.pages().current().unwrap().data["observerCount"],
                1
            );
            assert!(session.is_current_frame_presented());
            assert_eq!(session.render_revision(), revision);

            // The same accepted ticket is the dedupe key. It cannot replay
            // ready, observer callbacks or their setData effects.
            let template_revision = session.view.template_revision;
            assert!(session
                .acknowledge_dev_raster_presentation(&reconnect)
                .unwrap()
                .messages
                .is_empty());
            assert_eq!(call(&mut session, "inspect"), observed);
            assert_eq!(session.view.template_revision, template_revision);
        }
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    #[test]
    fn selector_scroll_timer_waits_for_reconnected_presentation_but_numeric_intent_does_not() {
        let source = br#"
            var ready = 0, timers = 0, scrolls = 0, successes = 0, completed = 0;
            var failures = [];
            App({});
            Page({
                onReady:function(){ready += 1;},
                onPageScroll:function(){scrolls += 1;}
            });
            function schedule(options) {
                setTimeout(function() {
                    timers += 1;
                    options.duration = 0;
                    options.success = function(){successes += 1;};
                    options.fail = function(error){failures.push(error.code);};
                    options.complete = function(){completed += 1;};
                    wx.pageScrollTo(options);
                }, 0);
            }
            exports.scheduleSelector = function(){schedule({selector:'#target'});};
            exports.scheduleNumeric = function(){schedule({scrollTop:0});};
            exports.inspect = function() {
                return {ready:ready,timers:timers,scrolls:scrolls,successes:successes,
                    completed:completed,failures:failures.slice()};
            };
        "#;
        for engine in enabled_native_engines() {
            let mut session = init_fixture_with_template(
                true,
                engine,
                Some(source),
                "<view style=\"height:40px\"><view id=\"target\" style=\"margin-top:20px;width:2px;height:1px\"/></view>",
            );
            let call = |session: &mut Session, name: &str| {
                let batch = session.dispatch(envelope(
                    op::MODULE_CALL,
                    json!({"moduleId":"module:app.js","export":name,"args":[]}),
                ));
                assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
                batch.messages[0].payload["result"][0].clone()
            };
            let first = session
                .arm_dev_raster_presentation(target(&session))
                .unwrap();
            session.acknowledge_dev_raster_presentation(&first).unwrap();
            let revision = session.render_revision();
            let frame = session.skia_backend.renderer.last_frame().unwrap().clone();
            let pixels = session.render_snapshot().unwrap();
            let scrolling = format!("{:?}", session.scrolling);

            session.suspend_dev_raster_presentation();
            call(&mut session, "scheduleSelector");
            let suspended = session.poll_timers(unix_now_ns().saturating_add(1_000_000_000));
            assert!(
                suspended
                    .messages
                    .iter()
                    .all(|message| message.op != op::ERROR),
                "API rejection must reach fail/complete callbacks: {suspended:?}"
            );
            assert_eq!(
                call(&mut session, "inspect"),
                json!({
                    "ready":1,"timers":1,"scrolls":0,"successes":0,
                    "completed":1,"failures":["ERR_RENDER"]
                })
            );
            assert_input_waits(&mut session);
            assert_eq!(session.render_revision(), revision);
            assert_eq!(session.skia_backend.renderer.last_frame(), Some(&frame));
            assert_eq!(session.render_snapshot().unwrap(), pixels);
            assert_eq!(format!("{:?}", session.scrolling), scrolling);
            // Even an invalid selector is refused before the retained tree's
            // selector parser or geometry can be consulted.
            let invalid_selector = json!({"selector":"[", "duration":0});
            assert_eq!(
                session
                    .page_scroll_to(invalid_selector.as_object().unwrap(), None, None)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Render
            );

            let mut reconnect_target = target(&session);
            reconnect_target.preview_generation += 1;
            let reconnect = session
                .arm_dev_raster_presentation(reconnect_target)
                .unwrap();
            assert_ne!(reconnect.presentation_epoch, first.presentation_epoch);
            session
                .acknowledge_dev_raster_presentation(&reconnect)
                .unwrap();
            call(&mut session, "scheduleSelector");
            session.poll_timers(unix_now_ns().saturating_add(1_000_000_000));
            assert_eq!(
                call(&mut session, "inspect"),
                json!({
                    "ready":1,"timers":2,"scrolls":1,"successes":1,
                    "completed":2,"failures":["ERR_RENDER"]
                })
            );
            assert!(session.render_revision() > revision);
            assert!(
                session
                    .skia_backend
                    .renderer
                    .last_frame()
                    .unwrap()
                    .root
                    .scroll_offset
                    .unwrap()
                    .scroll_top
                    > 0.0
            );

            // Business timers and explicit numeric scroll intent continue
            // while the newly scrolled pixels await their own presentation.
            session.suspend_dev_raster_presentation();
            call(&mut session, "scheduleNumeric");
            session.poll_timers(unix_now_ns().saturating_add(1_000_000_000));
            assert_eq!(
                call(&mut session, "inspect"),
                json!({
                    "ready":1,"timers":3,"scrolls":2,"successes":2,
                    "completed":3,"failures":["ERR_RENDER"]
                })
            );
            assert_eq!(
                session
                    .skia_backend
                    .renderer
                    .last_frame()
                    .unwrap()
                    .root
                    .scroll_offset
                    .unwrap()
                    .scroll_top,
                0.0
            );
        }
    }

    #[test]
    fn prepared_ticket_borrows_exact_accepted_pixels_without_readback_or_clone() {
        let mut session = init_fixture(true);
        let (frame_pointer, pixels_pointer, snapshot_pointer, revision, target_size) = {
            let observed = session.accepted_page_observation().unwrap();
            let snapshot = observed.snapshot.unwrap();
            (
                observed.frame as *const RenderFrame,
                snapshot.pixels.as_ptr(),
                snapshot as *const RenderSnapshot,
                observed.render_revision,
                observed.target,
            )
        };
        let target = target(&session);
        let epoch = session.dev_raster_presentation.next_epoch;
        let prepared = session
            .prepare_dev_raster_presentation(target.clone())
            .unwrap();
        let observed = prepared.accepted_page_observation();
        let snapshot = observed.snapshot.unwrap();
        assert_eq!(observed.frame as *const RenderFrame, frame_pointer);
        assert_eq!(snapshot as *const RenderSnapshot, snapshot_pointer);
        assert_eq!(snapshot.pixels.as_ptr(), pixels_pointer);
        assert_eq!(observed.render_revision, revision);
        assert_eq!(observed.target, target_size);
        assert_eq!(prepared.ticket().target, target);
        assert_eq!(snapshot.frame_id, prepared.ticket().target.source_frame_id);
        drop(prepared);
        assert_eq!(session.dev_raster_presentation.next_epoch, epoch);
        assert!(!session.is_current_frame_presented());
        assert_eq!(
            session
                .accepted_page_observation()
                .unwrap()
                .snapshot
                .unwrap()
                .pixels
                .as_ptr(),
            pixels_pointer
        );
    }

    #[test]
    fn current_ticket_observation_tracks_prepare_accept_ack_suspend_and_input_lifetime() {
        // The same full bridge handshake works with the headless boundary or
        // an actually compiled provider. This case proves authorization state;
        // it does not claim native JS execution when the provider is absent.
        let mut session = init_fixture(true);
        let exact = target(&session);
        assert!(session.current_dev_raster_presentation_ticket().is_none());
        let prepared = session
            .prepare_dev_raster_presentation(exact.clone())
            .unwrap();
        let proposed = prepared.ticket().clone();
        drop(prepared);
        assert!(session.current_dev_raster_presentation_ticket().is_none());
        let issued = session.arm_dev_raster_presentation(exact.clone()).unwrap();
        assert_eq!(issued, proposed, "discarding preparation spent an epoch");
        assert_eq!(
            session.current_dev_raster_presentation_ticket(),
            Some(&issued)
        );
        assert!(!session.is_current_frame_presented());
        session
            .acknowledge_dev_raster_presentation(&issued)
            .unwrap();
        assert_eq!(
            session.current_dev_raster_presentation_ticket(),
            Some(&issued)
        );
        session.suspend_dev_raster_presentation();
        assert!(session.current_dev_raster_presentation_ticket().is_none());
        let next = session.arm_dev_raster_presentation(exact).unwrap();
        assert_ne!(issued.presentation_epoch, next.presentation_epoch);
        assert_eq!(
            session.current_dev_raster_presentation_ticket(),
            Some(&next)
        );
        let previous = session.input_lifetime_revision;
        session.retire_browser_input_lifetime();
        assert_ne!(session.input_lifetime_revision, previous);
        assert!(session.current_dev_raster_presentation_ticket().is_none());
    }

    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn surface_recovery_handshake_is_independent_and_pure() {
        let host = WebHost::new();
        let contract: Value = serde_json::from_str(host.surface_recovery_contract_json()).unwrap();
        assert_eq!(
            contract,
            json!({"version":"1.0","retainedExternalFrame":"1.0"})
        );
        assert!(!host.has_session());
    }

    #[test]
    fn handshake_is_pure_and_does_not_require_a_loaded_session() {
        let mut host = WebHost::new();
        let contract: Value =
            serde_json::from_str(host.external_presentation_contract_json()).unwrap();
        assert_eq!(
            contract,
            json!({"version":"1.0","consumedInput":"1.0","ackOutcome":"1.0","physicalTarget":"1.0"})
        );
        assert!(!host.has_session());
        assert!(!host.is_initialized());
        assert!(host.acknowledge_presentation_outcome_json(1).is_err());
        assert!(host.render_target_json(1).is_err());
        assert!(!host.has_session());
    }

    #[test]
    fn observation_handshake_is_pure_and_legacy_state_shape_is_separate() {
        let host = WebHost::new();
        let contract: Value = serde_json::from_str(host.observation_contract_json()).unwrap();
        assert_eq!(contract, json!({"version":"1.0","inputLifetime":"1.0"}));
        assert!(!host.has_session());
        assert!(host.observation_state_json().is_err());
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    mod native {
        use super::*;
        use container_bridge::op;
        use container_ir::*;

        const HOME: &str = "pages/home/index";
        const SECOND: &str = "pages/second/index";
        const TEMPLATE: &str = "template:pages/home/index.wxml";

        fn engines() -> Vec<EngineKind> {
            vec![
                #[cfg(feature = "quickjs-native")]
                EngineKind::Quickjs,
                #[cfg(feature = "v8-native")]
                EngineKind::V8,
            ]
        }

        fn dispatch(host: &mut WebHost, operation: &str, payload: Value) -> BridgeBatch {
            let batch = host
                .dispatch(BridgeEnvelope::request(
                    "session-1",
                    operation,
                    operation,
                    payload,
                ))
                .unwrap();
            assert!(
                batch
                    .messages
                    .iter()
                    .all(|message| message.payload["ok"] != false && message.op != op::ERROR),
                "{batch:?}"
            );
            batch
        }

        fn fixture(engine: EngineKind, ready_body: &str) -> (WebHost, Value) {
            fixture_with_policy(engine, ready_body, Default::default())
        }

        fn fixture_with_policy(
            engine: EngineKind,
            ready_body: &str,
            execution: container_runtime::EngineExecutionPolicy,
        ) -> (WebHost, Value) {
            fixture_with_renderer(
                engine,
                ready_body,
                execution,
                WebRendererMode::ExternalFrame,
            )
        }

        fn fixture_with_renderer(
            engine: EngineKind,
            ready_body: &str,
            execution: container_runtime::EngineExecutionPolicy,
            renderer_mode: WebRendererMode,
        ) -> (WebHost, Value) {
            let page = format!("Page({{data:{{count:1}},onReady(){{{ready_body}}}}});");
            let sources = [
                (
                    "module:app.js",
                    "App({ready:0});exports.inspect=()=>({ready:getApp().ready});".to_owned(),
                    ModuleScope::App,
                ),
                ("module:pages/home/index.js", page, ModuleScope::Page),
                (
                    "module:pages/second/index.js",
                    "Page({data:{count:9}});".to_owned(),
                    ModuleScope::Page,
                ),
            ];
            let mut manifest = ContainerManifestV1 {
                compiler: CompilerInfo {
                    name: "weapp-vite".into(),
                    commit: "external-ack-real-engine".into(),
                    platform: "weapp".into(),
                },
                app: AppInfo {
                    app_json: "app.json".into(),
                    entry_module: "module:app.js".into(),
                },
                capabilities: std::collections::BTreeMap::from([
                    ("wx.navigateTo".into(), CapabilitySupport::Full),
                    ("wx.setStorageSync".into(), CapabilitySupport::Full),
                ]),
                routes: [HOME, SECOND]
                    .into_iter()
                    .map(|path| Route {
                        id: format!("route:{path}"),
                        path: path.into(),
                        kind: RouteKind::Page,
                        config: None,
                        entry_module: format!("module:{path}.js"),
                    })
                    .collect(),
                ..Default::default()
            };
            let mut modules = Vec::new();
            for (id, source, scope) in sources {
                manifest.modules.push(Module {
                    id: id.into(),
                    sha256: hex_digest(source.as_bytes()),
                    format: ModuleFormat::Commonjs,
                    scope,
                    dependencies: vec![],
                });
                modules.push(json!({"id":id,"source":source}));
            }
            let bytes =
                parse_wxml(r#"<view id="root" data-count="{{count}}" style="height:1000px"/>"#)
                    .unwrap()
                    .canonical_json()
                    .unwrap();
            let pointer = format!("sha256:{}", hex_digest(&bytes));
            manifest.templates.push(Template {
                id: TEMPLATE.into(),
                wxml_ast: pointer.clone(),
                bindings: vec![],
                wxs_modules: Default::default(),
            });
            manifest.refresh_integrity().unwrap();
            let mut config = SessionConfig {
                engine,
                engine_execution: execution,
                ..Default::default()
            };
            config.host.window_width = 100;
            config.host.window_height = 50;
            let mut host = WebHost::new();
            host.load_manifest_json_with_options(
                serde_json::to_vec(&manifest).unwrap(),
                config,
                WebSessionOptions { renderer_mode },
            )
            .unwrap();
            let blobs = json!({pointer:bytes});
            dispatch(
                &mut host,
                op::APP_INIT,
                json!({"modules":modules,"blobs":blobs.clone()}),
            );
            dispatch(&mut host, op::APP_LIFECYCLE, json!({"event":"launch"}));
            dispatch(&mut host, op::PAGE_PUSH, json!({"path":HOME}));
            (
                host,
                json!({"templateId":TEMPLATE,"viewport":{"x":0,"y":0,"width":100,"height":50},"blobs":blobs}),
            )
        }

        fn render(host: &mut WebHost, payload: &Value) -> u64 {
            dispatch(host, op::RENDER_COMMIT, payload.clone());
            host.render_revision().unwrap()
        }
        fn ack(host: &mut WebHost, revision: u64) -> Value {
            serde_json::from_slice(
                &host
                    .acknowledge_presentation_outcome_json(revision)
                    .unwrap(),
            )
            .unwrap()
        }
        fn ready_count(host: &mut WebHost) -> Value {
            dispatch(
                host,
                op::MODULE_CALL,
                json!({"moduleId":"module:app.js","export":"inspect"}),
            )
            .messages[0]
                .payload["result"][0]["ready"]
                .clone()
        }

        fn recovery_expected(host: &WebHost) -> Value {
            let state: Value = serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap();
            let observation: Value =
                serde_json::from_slice(&host.observation_state_json().unwrap()).unwrap();
            json!({"sessionId":state["sessionId"],"pageId":state["currentPage"]["pageId"],
                "routePath":state["currentPage"]["path"],"rendererProfile":state["rendererProfile"],
                "templateRevision":state["templateRevision"],"renderRevision":state["renderRevision"],
                "inputLifetimeRevision":observation["inputLifetimeRevision"],
                "viewport":{"x":0,"y":0,"width":state["viewport"]["width"],"height":state["viewport"]["height"]}})
        }

        fn recover(host: &mut WebHost, expected: &Value) -> Value {
            serde_json::from_slice(
                &host
                    .recover_external_frame_json(&serde_json::to_vec(expected).unwrap())
                    .unwrap(),
            )
            .unwrap()
        }

        #[test]
        fn retained_recovery_preserves_real_engine_state_and_needs_a_new_ack() {
            for engine in engines() {
                let (mut host, payload) = fixture(
                    engine,
                    "getApp().ready++;wx.setStorageSync('recovery-keep',9);",
                );
                let first = render(&mut host, &payload);
                let expected = recovery_expected(&host);
                let frame = host.render_frame_json().unwrap();
                let binary = host.render_frame_binary().unwrap();
                assert_eq!(&binary[..4], b"WCF1");
                let metadata_len = u32::from_le_bytes(binary[4..8].try_into().unwrap()) as usize;
                assert_eq!(&binary[8..8 + metadata_len], &frame);
                assert_eq!(binary.len(), 8 + metadata_len);
                let proof: Value =
                    serde_json::from_slice(&host.last_frame_input_json(first).unwrap()).unwrap();
                let view = host.view_revision().unwrap();
                // snapshot() explicitly rasterizes external frames on demand.
                // Inspect the cache without creating diagnostic pixels.
                assert!(host
                    .session
                    .session()
                    .unwrap()
                    .renderer()
                    .snapshot_ref()
                    .is_none());
                let result = recover(&mut host, &expected);
                assert_eq!(result["kind"], "retained");
                assert_eq!(host.render_revision().unwrap(), first + 1);
                assert_eq!(host.render_frame_json().unwrap(), frame);
                assert_eq!(host.view_revision().unwrap(), view);
                assert!(!host.session.session().unwrap().is_current_frame_presented());
                assert!(host
                    .session
                    .session()
                    .unwrap()
                    .renderer()
                    .snapshot_ref()
                    .is_none());
                assert!(host.acknowledge_presentation(first).is_err());
                let current = host.render_revision().unwrap();
                let new_proof: Value =
                    serde_json::from_slice(&host.last_frame_input_json(current).unwrap()).unwrap();
                assert_eq!(new_proof["consumedInput"], proof["consumedInput"]);
                assert_eq!(ack(&mut host, current)["inputEnabled"], true);
                assert_eq!(ready_count(&mut host), 1);
                let expected = recovery_expected(&host);
                assert_eq!(recover(&mut host, &expected)["kind"], "retained");
                let current = host.render_revision().unwrap();
                assert_eq!(ack(&mut host, current)["inputEnabled"], true);
                assert_eq!(
                    ready_count(&mut host),
                    1,
                    "recovery cannot repeat the ready callback"
                );
                assert_eq!(
                    host.session
                        .session()
                        .unwrap()
                        .app_service()
                        .storage()
                        .get("recovery-keep"),
                    Some(&json!(9))
                );
            }
        }

        #[test]
        fn dirty_recovery_revokes_old_native_ack_until_normal_render() {
            for engine in engines() {
                let (mut host, payload) = fixture(engine, "getApp().ready++;");
                let first = render(&mut host, &payload);
                let page = host
                    .session
                    .session()
                    .unwrap()
                    .app_service()
                    .pages()
                    .current()
                    .unwrap()
                    .id;
                dispatch(
                    &mut host,
                    op::DATA_PATCH_BATCH,
                    json!({"pageId":page.0,"patches":[{"path":"count","op":"set","value":2}]}),
                );
                let expected = recovery_expected(&host);
                let result = recover(&mut host, &expected);
                assert_eq!(result["kind"], "render-required");
                assert_eq!(host.render_revision().unwrap(), first);
                assert!(host
                    .session
                    .session()
                    .unwrap()
                    .last_frame_input(first)
                    .is_none());
                assert!(host.acknowledge_presentation(first).is_err());
                let next = render(&mut host, &payload);
                assert!(next > first);
                assert_eq!(ack(&mut host, next)["inputEnabled"], true);
            }
        }

        #[test]
        fn recovery_stale_expected_inputs_are_atomic_at_the_native_boundary() {
            for engine in engines() {
                let (mut host, payload) = fixture(engine, "getApp().ready++;");
                let first = render(&mut host, &payload);
                let expected = recovery_expected(&host);
                let proof = host.last_frame_input_json(first).unwrap();
                let state = host.observation_state_json().unwrap();
                for (key, value) in [
                    ("sessionId", json!("other-session")),
                    ("pageId", json!("99")),
                    ("routePath", json!(SECOND)),
                    ("rendererProfile", json!("skyline-compat")),
                    ("templateRevision", json!("99")),
                    ("renderRevision", json!("99")),
                    ("inputLifetimeRevision", json!("99")),
                    ("viewport", json!({"x":0,"y":0,"width":101,"height":50})),
                ] {
                    let mut stale = expected.clone();
                    stale[key] = value;
                    assert!(
                        matches!(host.recover_external_frame_json(&serde_json::to_vec(&stale).unwrap()),
                        Err(HostSessionError::BridgeBatch(error)) if error.code == container_bridge::BridgeErrorCode::Cancelled),
                        "{key}"
                    );
                    assert_eq!(host.observation_state_json().unwrap(), state);
                    assert_eq!(host.last_frame_input_json(first).unwrap(), proof);
                }
            }
        }

        #[test]
        fn physical_target_is_revision_bound_and_scale_preserves_clone_input() {
            for engine in engines() {
                let (mut host, payload) = fixture(engine, "getApp().ready++;");
                let revision = render(&mut host, &payload);
                let target: Value =
                    serde_json::from_slice(&host.render_target_json(revision).unwrap()).unwrap();
                assert_eq!(target["width"], 100);
                assert_eq!(target["height"], 50);
                assert_eq!(target["renderRevision"], revision.to_string());
                let viewport = host
                    .session
                    .accepted_page_observation()
                    .unwrap()
                    .unwrap()
                    .frame
                    .viewport;
                host.session
                    .session_mut()
                    .unwrap()
                    .renderer_mut()
                    .configure_render_target(viewport, 3.0)
                    .unwrap();
                assert_eq!(host.render_revision().unwrap(), revision);
                assert_eq!(
                    serde_json::from_slice::<Value>(&host.render_target_json(revision).unwrap())
                        .unwrap(),
                    target
                );
                assert!(matches!(host.render_target_json(0),
                    Err(HostSessionError::BridgeBatch(error)) if error.code == container_bridge::BridgeErrorCode::Cancelled));
                let proof: Value =
                    serde_json::from_slice(&host.last_frame_input_json(revision).unwrap()).unwrap();
                host.set_render_scale(1.5).unwrap();
                let scaled = host.render_revision().unwrap();
                assert_ne!(scaled, revision);
                assert!(host.render_target_json(revision).is_err());
                let actual: Value =
                    serde_json::from_slice(&host.render_target_json(scaled).unwrap()).unwrap();
                assert_eq!(actual["width"], 150);
                assert_eq!(actual["height"], 75);
                assert_eq!(actual["renderRevision"], scaled.to_string());
                let retained: Value =
                    serde_json::from_slice(&host.last_frame_input_json(scaled).unwrap()).unwrap();
                assert_eq!(proof["consumedInput"], retained["consumedInput"]);
                assert_eq!(ready_count(&mut host), 0);
                assert!(host.set_render_scale(500.0).is_err());
                assert_eq!(host.render_revision().unwrap(), scaled);
                assert_eq!(
                    serde_json::from_slice::<Value>(&host.render_target_json(scaled).unwrap())
                        .unwrap(),
                    actual
                );
            }
        }

        #[test]
        fn ready_set_data_keeps_old_consumed_input_and_genuine_input_authority() {
            for engine in engines() {
                let (mut host, payload) =
                    fixture(engine, "getApp().ready++;this.setData({count:2});");
                let revision = render(&mut host, &payload);
                let before = host.last_frame_input_json(revision).unwrap();
                let proof: Value = serde_json::from_slice(&before).unwrap();
                let final_outcome = ack(&mut host, revision);
                assert_eq!(final_outcome["acknowledged"], true);
                assert_eq!(final_outcome["inputEnabled"], true);
                assert_eq!(final_outcome["requiresRestart"], false);
                assert!(final_outcome.get("consumedInput").is_none());
                assert!(final_outcome.get("scheduling").is_none());
                assert_eq!(final_outcome["renderRevision"], revision.to_string());
                let consumed = proof["consumedInput"]["templateRevision"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
                let latest = final_outcome["observedState"]["templateRevision"]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
                assert!(
                    latest > consumed,
                    "ready setData must remain a new scheduling demand"
                );
                assert_eq!(host.last_frame_input_json(revision).unwrap(), before);
                assert_eq!(ready_count(&mut host), 1);
                let duplicate = ack(&mut host, revision);
                assert_eq!(duplicate["inputEnabled"], true);
                assert_eq!(duplicate["batch"]["messages"], json!([]));
                assert_eq!(ready_count(&mut host), 1);

                let (mut legacy, legacy_payload) =
                    fixture(engine, "getApp().ready++;this.setData({count:2});");
                let legacy_revision = render(&mut legacy, &legacy_payload);
                let legacy_batch = legacy.acknowledge_presentation(legacy_revision).unwrap();
                assert_eq!(
                    final_outcome["batch"],
                    serde_json::to_value(legacy_batch).unwrap()
                );
            }
        }

        #[test]
        fn ordinary_ready_error_is_sticky_for_duplicates_without_replaying_effects() {
            for engine in engines() {
                let body = "getApp().ready++;this.setData({count:2});if(getApp().ready===1)throw new Error('ready-contract-fixture');";
                let (mut host, payload) = fixture(engine, body);
                let revision = render(&mut host, &payload);
                let final_outcome = ack(&mut host, revision);
                assert_eq!(final_outcome["acknowledged"], true);
                assert_eq!(final_outcome["inputEnabled"], false);
                assert_eq!(final_outcome["requiresRestart"], false);
                assert!(final_outcome["batch"]["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|message| message["op"] == op::ERROR));
                let duplicate = ack(&mut host, revision);
                assert_eq!(duplicate["inputEnabled"], false);
                assert_eq!(duplicate["batch"]["messages"], json!([]));
                assert_eq!(ready_count(&mut host), 1);
                // A real new publication is required to reconsider blocking.
                let next = render(&mut host, &payload);
                assert!(next > revision);
                assert_eq!(ack(&mut host, next)["inputEnabled"], true);

                // Mixing legacy/new entry points cannot erase a blocked token.
                let (mut legacy, payload) = fixture(engine, body);
                let revision = render(&mut legacy, &payload);
                let batch = legacy.acknowledge_presentation(revision).unwrap();
                assert!(batch.messages.iter().any(|message| message.op == op::ERROR));
                let final_outcome = ack(&mut legacy, revision);
                assert_eq!(final_outcome["inputEnabled"], false);
                assert_eq!(final_outcome["batch"]["messages"], json!([]));
            }
        }

        #[test]
        fn ready_navigation_preserves_effects_and_observes_the_new_page_without_input() {
            for engine in engines() {
                let (mut host, payload) = fixture(
                    engine,
                    "getApp().ready++;wx.navigateTo({url:'/pages/second/index'});",
                );
                let revision = render(&mut host, &payload);
                let final_outcome = ack(&mut host, revision);
                assert_eq!(final_outcome["acknowledged"], true);
                assert_eq!(final_outcome["inputEnabled"], false);
                assert_eq!(
                    final_outcome["observedState"]["currentPage"]["path"],
                    SECOND
                );
                assert!(!final_outcome["batch"]["messages"]
                    .as_array()
                    .unwrap()
                    .is_empty());
                let proof: Value =
                    serde_json::from_slice(&host.last_frame_input_json(revision).unwrap()).unwrap();
                assert!(proof["consumedInput"].is_null());
            }
        }

        #[test]
        fn hide_resize_retire_and_page_return_cannot_revive_acknowledged_old_pixels() {
            for engine in engines() {
                for boundary in ["hide-show", "resize", "retire", "page-return"] {
                    let (mut host, mut payload) = fixture(engine, "getApp().ready++;");
                    let revision = render(&mut host, &payload);
                    assert_eq!(ack(&mut host, revision)["inputEnabled"], true);
                    match boundary {
                        "hide-show" => {
                            dispatch(&mut host, op::APP_LIFECYCLE, json!({"event":"hide"}));
                            dispatch(&mut host, op::APP_LIFECYCLE, json!({"event":"show"}));
                        }
                        "resize" => {
                            host.notify_window_metrics_json(
                                serde_json::to_vec(&json!({
                                    "windowWidth":120,"windowHeight":60,"pixelRatio":1,
                                    "screenWidth":120,"screenHeight":60,"statusBarHeight":0,
                                    "screenTop":0,"deviceOrientation":"landscape"
                                }))
                                .unwrap(),
                            )
                            .unwrap();
                            payload["viewport"]["width"] = json!(120);
                            payload["viewport"]["height"] = json!(60);
                        }
                        "retire" => {
                            host.retire_browser_preview("contract-retired").unwrap();
                        }
                        "page-return" => {
                            dispatch(&mut host, op::PAGE_PUSH, json!({"path":SECOND}));
                            dispatch(&mut host, op::PAGE_POP, json!({}));
                        }
                        _ => unreachable!(),
                    }
                    // A hard boundary can retire layout authority as well as
                    // input. Legacy duplicate receipts may only return a
                    // disabled outcome or the explicit stale-owner error.
                    match host.acknowledge_presentation_outcome_json(revision) {
                        Ok(bytes) => {
                            let duplicate: Value = serde_json::from_slice(&bytes).unwrap();
                            assert_eq!(duplicate["acknowledged"], true, "{boundary}");
                            assert_eq!(duplicate["inputEnabled"], false, "{boundary}");
                        }
                        Err(HostSessionError::BridgeBatch(error)) => {
                            assert_eq!(
                                error.code,
                                container_bridge::BridgeErrorCode::Cancelled,
                                "{boundary}: {error:?}"
                            );
                            assert!(
                                !host.session.session().unwrap().is_current_frame_presented(),
                                "{boundary}"
                            );
                        }
                        Err(error) => panic!("{boundary}: {error:?}"),
                    }
                    let next = render(&mut host, &payload);
                    assert!(host
                        .acknowledge_presentation_outcome_json(revision)
                        .is_err());
                    assert_eq!(ack(&mut host, next)["inputEnabled"], true, "{boundary}");
                }
            }
        }

        #[test]
        fn manual_frame_ack_keeps_legacy_batch_but_cannot_claim_generated_input() {
            for engine in engines() {
                let (mut host, payload) = fixture(engine, "getApp().ready++;");
                let revision = render(&mut host, &payload);
                assert_eq!(ack(&mut host, revision)["inputEnabled"], true);
                let frame: Value =
                    serde_json::from_slice(&host.render_frame_json().unwrap()).unwrap();
                dispatch(&mut host, op::RENDER_COMMIT, json!({"frame":frame}));
                let revision = host.render_revision().unwrap();
                assert!(host
                    .acknowledge_presentation(revision)
                    .unwrap()
                    .messages
                    .is_empty());
                assert_eq!(ack(&mut host, revision)["inputEnabled"], false);
            }
        }

        #[cfg(feature = "quickjs-native")]
        #[test]
        fn bounded_ready_fault_preserves_committed_effects_and_requires_restart() {
            let (mut host, payload) = fixture_with_policy(
                EngineKind::Quickjs,
                "getApp().ready++;this.setData({count:2});while(true){}",
                container_runtime::EngineExecutionPolicy {
                    bootstrap_timeout_ms: Some(1000),
                    turn_timeout_ms: Some(25),
                },
            );
            let revision = render(&mut host, &payload);
            let final_outcome = ack(&mut host, revision);
            assert_eq!(final_outcome["acknowledged"], true);
            assert_eq!(final_outcome["inputEnabled"], false);
            assert_eq!(final_outcome["requiresRestart"], true);
            assert!(final_outcome["observedState"]["executionFault"].is_object());
            assert!(final_outcome["batch"]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["payload"]["requiresRestart"] == true));
        }

        fn observation(host: &WebHost) -> Value {
            serde_json::from_slice(&host.observation_state_json().unwrap()).unwrap()
        }
        fn lifetime(host: &WebHost) -> u64 {
            observation(host)["inputLifetimeRevision"]
                .as_str()
                .unwrap()
                .parse()
                .unwrap()
        }

        #[test]
        fn same_native_batch_hide_show_and_push_pop_keep_hard_retirement_evidence() {
            for engine in engines() {
                let (mut host, _) = fixture(engine, "");
                let initial = observation(&host);
                let before = lifetime(&host);
                let messages = vec![
                    BridgeEnvelope::request(
                        "session-1",
                        "hide-once",
                        op::APP_LIFECYCLE,
                        json!({"event":"hide"}),
                    ),
                    BridgeEnvelope::request(
                        "session-1",
                        "show-once",
                        op::APP_LIFECYCLE,
                        json!({"event":"show"}),
                    ),
                ];
                let batch: BridgeBatch = serde_json::from_slice(
                    &host
                        .dispatch_batch_json(
                            serde_json::to_vec(&json!({"messages":messages})).unwrap(),
                        )
                        .unwrap(),
                )
                .unwrap();
                assert!(!batch.messages.iter().any(|message| message.op == op::ERROR));
                assert!(lifetime(&host) > before);
                assert_eq!(
                    observation(&host)["state"]["currentPage"],
                    initial["state"]["currentPage"]
                );
                assert_eq!(observation(&host)["state"]["lifecycle"], "Active");
                let before = lifetime(&host);
                let messages = vec![
                    BridgeEnvelope::request(
                        "session-1",
                        "push-once",
                        op::PAGE_PUSH,
                        json!({"path":SECOND}),
                    ),
                    BridgeEnvelope::request("session-1", "pop-once", op::PAGE_POP, json!({})),
                ];
                let _: BridgeBatch = serde_json::from_slice(
                    &host
                        .dispatch_batch_json(
                            serde_json::to_vec(&json!({"messages":messages})).unwrap(),
                        )
                        .unwrap(),
                )
                .unwrap();
                assert!(lifetime(&host) > before);
                assert_eq!(
                    observation(&host)["state"]["currentPage"],
                    initial["state"]["currentPage"]
                );
            }
        }

        #[test]
        fn repeated_real_dom_prepare_does_not_advance_hard_input_lifetime() {
            for engine in engines() {
                let (mut host, payload) = fixture_with_renderer(
                    engine,
                    "",
                    Default::default(),
                    WebRendererMode::BrowserView,
                );
                let before = lifetime(&host);
                let mut previous = 0;
                for _ in 0..6 {
                    let batch = dispatch(
                        &mut host,
                        op::VIEW_PREPARE,
                        json!({"version":"1.0","surfaceGeneration":"1","render":payload}),
                    );
                    let revision = batch.messages[0].payload["submission"]["key"]
                        ["presentationRevision"]
                        .as_str()
                        .unwrap()
                        .parse::<u64>()
                        .unwrap();
                    assert!(revision > previous);
                    previous = revision;
                    assert_eq!(lifetime(&host), before);
                }
            }
        }

        #[test]
        fn render_ready_set_data_scale_and_diagnostic_capture_do_not_retire_logical_lifetime() {
            for engine in engines() {
                let (mut host, payload) =
                    fixture(engine, "getApp().ready++;this.setData({count:2});");
                let before = lifetime(&host);
                let revision = render(&mut host, &payload);
                let _ = ack(&mut host, revision);
                assert_eq!(lifetime(&host), before);
                host.set_render_scale(2.0).unwrap();
                assert_eq!(lifetime(&host), before);
                let _ = host
                    .session
                    .session_mut()
                    .unwrap()
                    .capture_render_snapshot();
                assert_eq!(lifetime(&host), before);
                let _ = render(&mut host, &payload);
                assert_eq!(lifetime(&host), before);
            }
        }

        #[test]
        fn failed_real_resize_retains_committed_viewport_and_lifetime_once() {
            for engine in engines() {
                let (mut host, payload) = fixture(engine,
                    "getApp().ready++;this.onResize=function(){getApp().ready++;throw new Error('resize-after-commit-once');};");
                let revision = render(&mut host, &payload);
                let _ = ack(&mut host, revision);
                assert_eq!(ready_count(&mut host), 1);
                let before = lifetime(&host);
                let metrics = json!({"windowWidth":120,"windowHeight":60,"pixelRatio":2.0,
                    "screenWidth":120,"screenHeight":60,"statusBarHeight":0.0,"screenTop":0.0,
                    "deviceOrientation":"landscape"});
                let result = host.notify_window_metrics_json(serde_json::to_vec(&metrics).unwrap());
                match result {
                    Err(error) => assert!(error.to_string().contains("resize-after-commit-once")),
                    Ok(bytes) => {
                        let batch: BridgeBatch = serde_json::from_slice(&bytes).unwrap();
                        assert!(batch.messages.iter().any(|message| message.op == op::ERROR));
                    }
                }
                let after = observation(&host);
                assert!(lifetime(&host) > before);
                assert_eq!(after["state"]["viewport"], json!({"width":120,"height":60}));
                assert_eq!(
                    ready_count(&mut host),
                    2,
                    "original failing callback must not replay during pure state refresh"
                );
            }
        }
    }

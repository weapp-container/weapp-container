    use super::*;

    fn test_session_config() -> SessionConfig {
        let mut config = SessionConfig::default();
        if !engine_provider_compiled(config.engine) {
            config.engine = EngineKind::V8;
        }
        config
    }

    fn owner_api_manifest() -> container_ir::ContainerManifestV1 {
        use container_ir::{AppInfo, CompilerInfo, ContainerManifestV1};
        ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "web-owner-api-contract".into(),
                platform: "weapp".into(),
            },
            app: AppInfo {
                app_json: "app.json".into(),
                entry_module: "app.js".into(),
            },
            ..Default::default()
        }
    }

    #[test]
    fn owner_operations_require_a_loaded_session() {
        let mut host = WebHost::new();
        let key = PresentationKey {
            session_id: "session-1".into(),
            page_id: 1,
            document_revision: 1,
            presentation_revision: 1,
            surface_generation: 1,
            profile: container_ir::RendererProfile::WebView,
        };
        assert!(matches!(
            host.browser_view_resource(&key, &"a".repeat(64)),
            Err(HostSessionError::NotLoaded)
        ));
        assert!(matches!(
            host.retire_browser_preview("worker-exit"),
            Err(HostSessionError::NotLoaded)
        ));
        assert!(matches!(
            host.set_render_scale(2.0),
            Err(HostSessionError::NotLoaded)
        ));
        assert!(matches!(
            host.runtime_state_json(),
            Err(HostSessionError::NotLoaded)
        ));
        assert!(!host.has_session());
    }

    #[test]
    fn browser_storage_snapshot_round_trips_before_application_start() {
        use serde_json::{json, Value};

        let mut host = WebHost::new();
        host.load_manifest_json(
            serde_json::to_vec(&owner_api_manifest()).unwrap(),
            test_session_config(),
        )
        .unwrap();
        let snapshot = json!({
            "values": {"shop:cart": [{"id": "atlas", "quantity": 1}]},
            "undefinedKeys": ["legacy"]
        });

        host.restore_storage_snapshot_json(&serde_json::to_vec(&snapshot).unwrap())
            .unwrap();

        let actual: Value = serde_json::from_slice(&host.storage_snapshot_json().unwrap()).unwrap();
        assert_eq!(actual["undefinedKeys"], snapshot["undefinedKeys"]);
        assert_eq!(
            actual["values"]["shop:cart"],
            snapshot["values"]["shop:cart"]
        );
        assert_eq!(actual["values"]["legacy"], Value::Null);
        assert!(!host.session_initialized());
    }

    #[test]
    fn runtime_state_tracks_navigation_and_effective_profile_without_exporting_page_data() {
        use container_bridge::op;
        use container_ir::{RendererProfile, RendererProfiles, Route, RouteKind};
        use serde_json::{json, Value};

        let mut manifest = owner_api_manifest();
        manifest.schema_version = 3;
        for path in ["pages/home/index", "pages/detail/index"] {
            manifest.routes.push(Route {
                id: format!("route:{path}"),
                path: path.into(),
                kind: RouteKind::Page,
                config: None,
                entry_module: format!("{path}.js"),
            });
        }
        manifest.rendering = Some(RendererProfiles {
            pages: [("pages/detail/index".into(), RendererProfile::SkylineCompat)].into(),
            ..Default::default()
        });
        let mut host = WebHost::new();
        host.load_manifest_json_with_options(
            serde_json::to_vec(&manifest).unwrap(),
            test_session_config(),
            WebSessionOptions {
                renderer_mode: WebRendererMode::ExternalFrame,
            },
        )
        .unwrap();
        let state = |host: &WebHost| -> Value {
            serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap()
        };
        let initial = state(&host);
        assert_eq!(initial["schemaVersion"], 1);
        assert_eq!(initial["sessionId"], "session-1");
        assert_eq!(initial["currentPage"], Value::Null);
        assert_eq!(initial["rendererProfile"], "skia");
        assert_eq!(initial["declaredRendererProfile"], "skia");
        assert_eq!(initial["lifecycle"], "Created");
        assert_eq!(initial["executionFault"], Value::Null);
        assert_eq!(initial["requiresRestart"], false);
        assert_eq!(initial["viewRevision"], "0");
        assert_eq!(initial["templateRevision"], "0");
        assert_eq!(initial["renderRevision"], "0");
        assert_eq!(initial["viewport"], json!({"width": 0, "height": 0}));
        assert_eq!(initial.as_object().unwrap().len(), 14);

        host.start_session("state-init").unwrap();
        for (operation, payload) in [
            (op::APP_LIFECYCLE, json!({"event":"launch"})),
            (op::PAGE_PUSH, json!({"path":"pages/home/index"})),
        ] {
            let batch = host
                .dispatch(BridgeEnvelope::request(
                    "session-1",
                    operation,
                    operation,
                    payload,
                ))
                .unwrap();
            assert!(
                batch.messages.iter().all(|m| m.payload["ok"] != false),
                "{batch:?}"
            );
        }
        let home = state(&host);
        assert_eq!(home["lifecycle"], "Active");
        assert_eq!(home["currentPage"]["path"], "pages/home/index");
        assert!(home["currentPage"]["pageId"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .is_ok());
        assert_eq!(home["currentPage"].as_object().unwrap().len(), 2);
        assert_eq!(home["rendererProfile"], "skia");
        let push = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "state-detail",
                op::PAGE_PUSH,
                json!({"path":"pages/detail/index"}),
            ))
            .unwrap();
        assert!(
            push.messages.iter().all(|m| m.payload["ok"] != false),
            "{push:?}"
        );
        let detail = state(&host);
        assert_eq!(detail["currentPage"]["path"], "pages/detail/index");
        assert_ne!(
            detail["currentPage"]["pageId"],
            home["currentPage"]["pageId"]
        );
        assert_eq!(detail["rendererProfile"], "skyline-compat");
        assert_eq!(detail["declaredRendererProfile"], "skyline-compat");
        let pop = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "state-back",
                op::PAGE_POP,
                json!({}),
            ))
            .unwrap();
        assert!(
            pop.messages.iter().all(|m| m.payload["ok"] != false),
            "{pop:?}"
        );
        let returned = state(&host);
        assert_eq!(returned["currentPage"], home["currentPage"]);
        assert_eq!(returned["rendererProfile"], "skia");
        assert_eq!(returned["declaredRendererProfile"], "skia");
        assert_eq!(
            returned["templateRevision"],
            host.session
                .session()
                .unwrap()
                .view()
                .template_revision
                .to_string()
        );
        assert_eq!(
            returned["viewRevision"],
            host.view_revision().unwrap().to_string()
        );
        assert_eq!(
            returned["renderRevision"],
            host.render_revision().unwrap().to_string()
        );
        assert_eq!(
            state(&host),
            returned,
            "observation must not enter JS or mutate state"
        );
        host.unload();
        assert!(matches!(
            host.runtime_state_json(),
            Err(HostSessionError::NotLoaded)
        ));
    }

    #[test]
    fn runtime_state_preserves_declared_route_profile_under_explicit_browser_force_mode() {
        use container_bridge::op;
        use container_ir::{RendererProfile, RendererProfiles, Route, RouteKind};
        use serde_json::{json, Value};
        let mut manifest = owner_api_manifest();
        manifest.schema_version = 3;
        for path in ["pages/home/index", "pages/detail/index"] {
            manifest.routes.push(Route {
                id: format!("route:{path}"),
                path: path.into(),
                kind: RouteKind::Page,
                config: None,
                entry_module: format!("{path}.js"),
            });
        }
        manifest.rendering = Some(RendererProfiles {
            pages: [("pages/detail/index".into(), RendererProfile::SkylineCompat)].into(),
            ..Default::default()
        });
        let mut host = WebHost::new();
        host.load_manifest_json_with_options(
            serde_json::to_vec(&manifest).unwrap(),
            test_session_config(),
            WebSessionOptions {
                renderer_mode: WebRendererMode::BrowserView,
            },
        )
        .unwrap();
        host.start_session("forced-state-init").unwrap();
        host.dispatch_lifecycle("forced-state-launch", "launch")
            .unwrap();
        for (index, (path, declared)) in [
            ("pages/home/index", "skia"),
            ("pages/detail/index", "skyline-compat"),
        ]
        .into_iter()
        .enumerate()
        {
            let batch = host
                .dispatch(BridgeEnvelope::request(
                    "session-1",
                    format!("forced-state-push-{index}"),
                    op::PAGE_PUSH,
                    json!({"path":path,"data":{"secret":"not exported"}}),
                ))
                .unwrap();
            assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
            let bytes = host.runtime_state_json().unwrap();
            let state: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(state["currentPage"]["path"], path);
            assert_eq!(state["rendererProfile"], "webview");
            assert_eq!(state["declaredRendererProfile"], declared);
            assert!(state["currentPage"].get("data").is_none());
            assert_eq!(
                host.runtime_state_json().unwrap(),
                bytes,
                "state observations must not enter JS or revise input"
            );
        }
    }

    #[test]
    fn runtime_state_separates_accepted_event_activity_from_template_input() {
        use container_bridge::op;
        use container_ir::{Route, RouteKind};
        use serde_json::{json, Value};
        let mut manifest = owner_api_manifest();
        manifest.routes.push(Route {
            id: "route:pages/home/index".into(),
            path: "pages/home/index".into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: "pages/home/index.js".into(),
        });
        let mut host = WebHost::new();
        host.load_manifest_json_with_options(
            serde_json::to_vec(&manifest).unwrap(),
            test_session_config(),
            WebSessionOptions {
                renderer_mode: WebRendererMode::ExternalFrame,
            },
        )
        .unwrap();
        host.start_session("revision-init").unwrap();
        host.dispatch_lifecycle("revision-launch", "launch")
            .unwrap();
        for (id, operation, payload) in [
            (
                "revision-page",
                op::PAGE_PUSH,
                json!({"path":"pages/home/index"}),
            ),
            (
                "revision-frame",
                op::RENDER_COMMIT,
                json!({"frame":{
                    "frameId":1,"viewport":{"x":0,"y":0,"width":10,"height":10},
                    "root":{"id":"page","bounds":{"x":0,"y":0,"width":10,"height":10},
                        "opacity":1,"children":[]}
                }}),
            ),
        ] {
            let batch = host
                .dispatch(BridgeEnvelope::request("session-1", id, operation, payload))
                .unwrap();
            assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
        }
        host.acknowledge_presentation(host.render_revision().unwrap())
            .unwrap();
        let state = |host: &WebHost| -> Value {
            serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap()
        };
        let before = state(&host);
        let batch = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "revision-tap",
                op::EVENT_BATCH,
                json!({"events":[{"type":"tap","x":5,"y":5}]}),
            ))
            .unwrap();
        assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
        assert_eq!(batch.messages[0].payload["events"], 1);
        let after_event = state(&host);
        assert_ne!(after_event["viewRevision"], before["viewRevision"]);
        assert_eq!(after_event["templateRevision"], before["templateRevision"]);
        let batch = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "revision-patch",
                op::DATA_PATCH_BATCH,
                json!({"pageId":1,"patches":[{"path":"count","op":"set","value":1}]}),
            ))
            .unwrap();
        assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
        let patched = state(&host);
        assert_ne!(patched["templateRevision"], after_event["templateRevision"]);
        assert_eq!(
            state(&host),
            patched,
            "pure observation must not create another demand"
        );
    }

    #[test]
    fn explicit_policy_parser_preserves_old_options_literals_and_rejects_silent_loss() {
        use serde_json::json;
        // This exact old public literal must continue to compile without a new
        // field or a Default update in embedding applications.
        let legacy_literal = WebSessionOptions {
            renderer_mode: WebRendererMode::BrowserView,
        };
        let (_, legacy) =
            WebSessionOptions::parse_config_json(r#"{"renderer_mode":"browser-view"}"#).unwrap();
        assert_eq!(legacy, legacy_literal);
        let (_, new_legacy, no_policy) =
            WebSessionOptions::parse_config_json_with_policy(r#"{"renderer_mode":"browser-view"}"#)
                .unwrap();
        assert_eq!(new_legacy, legacy_literal);
        assert_eq!(no_policy, None);
        for (policy, expected) in [
            (json!({"mode":"manifest"}), WebRendererPolicy::Manifest),
            (
                json!({"mode":"force","profile":"webview"}),
                WebRendererPolicy::Force {
                    profile: container_ir::RendererProfile::WebView,
                },
            ),
            (
                json!({"mode":"force","profile":"skyline-compat"}),
                WebRendererPolicy::Force {
                    profile: container_ir::RendererProfile::SkylineCompat,
                },
            ),
        ] {
            let input =
                json!({"renderer_mode":"external-frame", "renderer_policy":policy}).to_string();
            let (_, options, parsed) =
                WebSessionOptions::parse_config_json_with_policy(&input).unwrap();
            assert_eq!(options.renderer_mode, WebRendererMode::ExternalFrame);
            assert_eq!(parsed, Some(expected));
            assert!(
                WebSessionOptions::parse_config_json(&input)
                    .unwrap_err()
                    .contains("requires parse_config_json_with_policy"),
                "the old two-value parser must never discard a valid explicit policy"
            );
        }
        for invalid in [
            json!(null),
            json!("manifest"),
            json!({"mode":"auto"}),
            json!({"mode":"manifest","profile":"webview"}),
            json!({"mode":"force"}),
            json!({"mode":"force","profile":"skyline"}),
            json!({"mode":"force","profile":"skia","extra":true}),
        ] {
            assert!(WebSessionOptions::parse_config_json_with_policy(
                &json!({
                    "renderer_mode":"external-frame", "renderer_policy":invalid,
                })
                .to_string()
            )
            .unwrap_err()
            .starts_with("ERR_RENDER"));
        }
    }

    fn mixed_renderer_policy_manifest() -> container_ir::ContainerManifestV1 {
        use container_ir::{RendererProfile, RendererProfiles, Route, RouteKind};
        let mut manifest = owner_api_manifest();
        manifest.schema_version = container_ir::RENDERING_MANIFEST_SCHEMA_VERSION;
        manifest.rendering = Some(RendererProfiles::default());
        for (path, profile) in [
            ("pages/native/index", RendererProfile::Skia),
            ("pages/browser/index", RendererProfile::WebView),
            ("pages/skyline/index", RendererProfile::SkylineCompat),
        ] {
            manifest.routes.push(Route {
                id: format!("route:{path}"),
                path: path.into(),
                kind: RouteKind::Page,
                config: None,
                entry_module: format!("{path}.js"),
            });
            manifest
                .rendering
                .as_mut()
                .unwrap()
                .pages
                .insert(path.into(), profile);
        }
        manifest
    }

    #[test]
    fn explicit_manifest_policy_keeps_real_route_profiles_without_transport_override() {
        use container_bridge::op;
        use serde_json::{json, Value};
        for mode in [WebRendererMode::ExternalFrame, WebRendererMode::BrowserView] {
            let mut host = WebHost::new();
            host.load_manifest_json_with_renderer_policy(
                serde_json::to_vec(&mixed_renderer_policy_manifest()).unwrap(),
                test_session_config(),
                WebSessionOptions {
                    renderer_mode: mode,
                },
                WebRendererPolicy::Manifest,
            )
            .unwrap();
            assert!(
                host.session
                    .session()
                    .unwrap()
                    .config()
                    .browser_view_enabled
            );
            assert_eq!(
                host.session.session().unwrap().config().renderer_override,
                None
            );
            host.start_session("policy-init").unwrap();
            for (path, profile) in [
                ("pages/native/index", "skia"),
                ("pages/browser/index", "webview"),
                ("pages/skyline/index", "skyline-compat"),
            ] {
                let batch = host
                    .dispatch(BridgeEnvelope::request(
                        "session-1",
                        path,
                        op::PAGE_PUSH,
                        json!({"path":path}),
                    ))
                    .unwrap();
                assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
                let state: Value =
                    serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap();
                assert_eq!(state["rendererProfile"], profile);
                assert_eq!(state["declaredRendererProfile"], profile);
                assert_eq!(state["rendererPolicy"], json!({"mode":"manifest"}));
                assert_eq!(state["transportBackend"], mode.as_str());
                assert_eq!(state["currentPage"]["path"], path);
                // The low-level host exposes semantic truth. Fixed-family
                // admission belongs to the serialized Worker owner.
            }
        }
    }

    #[test]
    fn explicit_force_and_conflicting_policy_loads_are_observable_and_atomic() {
        use container_ir::RendererProfile;
        use serde_json::{json, Value};
        let bytes = serde_json::to_vec(&mixed_renderer_policy_manifest()).unwrap();
        let mut host = WebHost::new();
        host.load_manifest_json_with_renderer_policy(
            &bytes,
            test_session_config(),
            WebSessionOptions {
                renderer_mode: WebRendererMode::ExternalFrame,
            },
            WebRendererPolicy::Force {
                profile: RendererProfile::SkylineCompat,
            },
        )
        .unwrap();
        host.start_session("force-init").unwrap();
        host.dispatch(BridgeEnvelope::request(
            "session-1",
            "force-browser",
            container_bridge::op::PAGE_PUSH,
            json!({"path":"pages/browser/index"}),
        ))
        .unwrap();
        let before = host.runtime_state_json().unwrap();
        let state: Value = serde_json::from_slice(&before).unwrap();
        assert_eq!(state["declaredRendererProfile"], "webview");
        assert_eq!(state["rendererProfile"], "skyline-compat");
        assert_eq!(
            state["rendererPolicy"],
            json!({"mode":"force","profile":"skyline-compat"})
        );
        for (config, options, policy) in [
            (
                test_session_config(),
                WebSessionOptions {
                    renderer_mode: WebRendererMode::ExternalFrame,
                },
                WebRendererPolicy::Force {
                    profile: RendererProfile::WebView,
                },
            ),
            (
                SessionConfig {
                    renderer_override: Some(RendererProfile::WebView),
                    ..test_session_config()
                },
                WebSessionOptions {
                    renderer_mode: WebRendererMode::ExternalFrame,
                },
                WebRendererPolicy::Manifest,
            ),
            (
                test_session_config(),
                WebSessionOptions {
                    renderer_mode: WebRendererMode::Software,
                },
                WebRendererPolicy::Manifest,
            ),
        ] {
            assert!(host
                .load_manifest_json_with_renderer_policy(&bytes, config, options, policy)
                .is_err());
            assert_eq!(
                host.runtime_state_json().unwrap(),
                before,
                "a rejected policy must preserve the running host"
            );
        }
        host.unload();
        assert_eq!(host.renderer_policy, None);
        assert_eq!(host.info().backend, WebBackend::Stub);
    }

    #[test]
    fn owner_window_observation_is_atomic_and_density_does_not_change_device_metrics() {
        use container_bridge::op;
        use serde_json::json;
        let mut host = WebHost::new();
        host.load_manifest_json_with_options(
            serde_json::to_vec(&owner_api_manifest()).unwrap(),
            test_session_config(),
            WebSessionOptions {
                renderer_mode: WebRendererMode::ExternalFrame,
            },
        )
        .unwrap();
        host.start_session("owner-init").unwrap();
        let observation = json!({
            "windowWidth":375,"windowHeight":667,"pixelRatio":2.75,
            "screenWidth":393,"screenHeight":873,"statusBarHeight":24.0,
            "screenTop":0.0,"deviceOrientation":"portrait"
        });
        let input = serde_json::to_vec(&observation).unwrap();
        let updated: BridgeBatch =
            serde_json::from_slice(&host.notify_window_metrics_json(&input).unwrap()).unwrap();
        assert_eq!(updated.messages[0].payload["type"], "host.resize");
        let metrics = host.session.session().unwrap().config().host.clone();
        let state: serde_json::Value =
            serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap();
        assert_eq!(state["viewport"], json!({"width":375,"height":667}));
        let lifecycle = host.lifecycle_sequence().unwrap();
        let revision = host.view_revision().unwrap();
        host.dispatch(BridgeEnvelope::request(
            "session-1",
            "owner-render",
            op::RENDER_COMMIT,
            json!({"frame": {
                "frameId":1,"viewport":{"x":0,"y":0,"width":375,"height":667},
                "root":{"id":"page","bounds":{"x":0,"y":0,"width":375,"height":667},
                    "opacity":1,"children":[]}
            }}),
        ))
        .unwrap();
        let frame = host.render_frame_json().unwrap();
        host.set_render_scale(2.0).unwrap();
        assert_eq!(host.render_frame_json().unwrap(), frame);
        assert_eq!(host.view_revision().unwrap(), revision);
        assert_eq!(host.lifecycle_sequence().unwrap(), lifecycle);
        let actual = &host.session.session().unwrap().config().host;
        assert_eq!(actual.window_width, metrics.window_width);
        assert_eq!(actual.window_height, metrics.window_height);
        assert_eq!(actual.display_metrics, metrics.display_metrics);
        let render_revision = host.render_revision().unwrap();
        assert!(matches!(
            host.set_render_scale(f64::NAN),
            Err(HostSessionError::Render(_))
        ));
        assert_eq!(host.render_revision().unwrap(), render_revision);
        assert_eq!(host.render_frame_json().unwrap(), frame);

        let mut invalid = observation;
        invalid["pixelRatio"] = json!(0);
        assert!(host
            .notify_window_metrics_json(serde_json::to_vec(&invalid).unwrap())
            .is_err());
        assert!(host.notify_window_metrics_json(b"{").is_err());
        let state: serde_json::Value =
            serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap();
        assert_eq!(state["viewport"], json!({"width":375,"height":667}));
        let actual = &host.session.session().unwrap().config().host;
        assert_eq!(actual.window_width, metrics.window_width);
        assert_eq!(actual.window_height, metrics.window_height);
        assert_eq!(actual.display_metrics, metrics.display_metrics);
        let duplicate: BridgeBatch =
            serde_json::from_slice(&host.notify_window_metrics_json(input).unwrap()).unwrap();
        assert!(duplicate.messages.is_empty());
    }

    #[test]
    fn owner_resource_reads_require_current_view_authority_and_retirement_revokes_it() {
        use container_bridge::op;
        use container_ir::{hex_digest, parse_wxml, Asset, Route, RouteKind, Template};
        use serde_json::json;
        let bytes = b"declared browser asset";
        let digest = hex_digest(bytes);
        let wxml = parse_wxml("<view/>").unwrap().canonical_json().unwrap();
        let template_digest = hex_digest(&wxml);
        let template_blob = format!("sha256:{template_digest}");
        let asset_blob = format!("sha256:{digest}");
        let mut manifest = owner_api_manifest();
        manifest.routes.push(Route {
            id: "route:pages/index/index".into(),
            path: "pages/index/index".into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: "pages/index/index.js".into(),
        });
        manifest.templates.push(Template {
            id: "template:pages/index/index.wxml".into(),
            wxml_ast: template_blob.clone(),
            bindings: vec![],
            wxs_modules: Default::default(),
        });
        manifest.assets.push(Asset {
            path: "assets/data.bin".into(),
            sha256: digest.clone(),
            mime: "application/octet-stream".into(),
            size: bytes.len() as u64,
        });
        let mut host = WebHost::new();
        host.load_manifest_json_with_options(
            serde_json::to_vec(&manifest).unwrap(),
            test_session_config(),
            WebSessionOptions {
                renderer_mode: WebRendererMode::BrowserView,
            },
        )
        .unwrap();
        for (operation, payload) in [
            (
                op::APP_INIT,
                json!({"blobs":{template_blob:wxml,asset_blob:bytes.as_slice()}}),
            ),
            (op::APP_LIFECYCLE, json!({"event":"launch"})),
            (op::PAGE_PUSH, json!({"path":"pages/index/index"})),
        ] {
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
                    .all(|message| message.payload["ok"] != false),
                "{batch:?}"
            );
        }
        let submission = host
            .session
            .session_mut()
            .unwrap()
            .prepare_browser_view(
                &json!({"templateId":"template:pages/index/index.wxml","useSessionResources":true,
                    "viewport":{"width":375,"height":667}}),
                1,
            )
            .unwrap();
        assert!(!host.session.session().unwrap().is_current_frame_presented());
        let runtime: serde_json::Value =
            serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap();
        assert_eq!(runtime["rendererProfile"], "webview");
        assert_eq!(
            host.browser_view_resource(&submission.key, &digest)
                .unwrap(),
            bytes
        );
        assert!(host
            .browser_view_resource(&submission.key, &template_digest)
            .is_err());
        let mut stale = submission.key.clone();
        stale.surface_generation += 1;
        assert!(host.browser_view_resource(&stale, &digest).is_err());
        stale = submission.key.clone();
        stale.session_id = "other-session".into();
        assert!(host.browser_view_resource(&stale, &digest).is_err());
        assert!(host
            .load_manifest_json(b"{}", test_session_config())
            .is_err());
        assert_eq!(host.info().backend, WebBackend::BrowserViewExport);
        assert_eq!(
            host.browser_view_resource(&submission.key, &digest)
                .unwrap(),
            bytes
        );
        host.retire_browser_preview("worker-exit").unwrap();
        assert!(host
            .browser_view_resource(&submission.key, &digest)
            .is_err());
    }

    #[test]
    fn web_renderer_options_are_explicit_and_reject_invalid_modes_without_fallback() {
        let (config, options) = WebSessionOptions::parse_config_json("{}").unwrap();
        assert_eq!(config.engine, EngineKind::Quickjs);
        assert_eq!(options.renderer_mode, WebRendererMode::Software);
        let (config, options) = WebSessionOptions::parse_config_json(
            r#"{"session_id":"external-web","engine":"quickjs","renderer_mode":"external-frame"}"#,
        )
        .unwrap();
        assert_eq!(config.session_id, "external-web");
        assert_eq!(options.renderer_mode, WebRendererMode::ExternalFrame);
        let (config, options) = WebSessionOptions::parse_config_json(
            r#"{"renderer_mode":"browser-view","engine_execution":{"turn_timeout_ms":250,"bootstrap_timeout_ms":5000}}"#,
        ).unwrap();
        assert_eq!(options.renderer_mode, WebRendererMode::BrowserView);
        assert_eq!(config.engine_execution.turn_timeout_ms, Some(250));
        assert_eq!(config.engine_execution.bootstrap_timeout_ms, Some(5000));
        for invalid in [
            r#"{"renderer_mode":"canvaskit"}"#,
            r#"{"renderer_mode":"auto"}"#,
            r#"{"renderer_mode":""}"#,
            r#"{"renderer_mode":null}"#,
            r#"{"renderer_mode":false}"#,
            r#"{"renderer_mode":3}"#,
        ] {
            assert!(WebSessionOptions::parse_config_json(invalid)
                .unwrap_err()
                .starts_with("ERR_RENDER:"));
        }
        assert!(WebSessionOptions::parse_config_json("not-json")
            .unwrap_err()
            .starts_with("ERR_INVALID_MANIFEST:"));
    }

    #[test]
    fn browser_view_is_an_explicit_document_export_boundary_without_raster_fallback() {
        let mut host = WebHost::new();
        host.load_manifest_json_with_options(
            serde_json::to_vec(&owner_api_manifest()).unwrap(),
            SessionConfig {
                renderer_override: Some(container_ir::RendererProfile::Skia),
                ..Default::default()
            },
            WebSessionOptions {
                renderer_mode: WebRendererMode::BrowserView,
            },
        )
        .unwrap();
        assert_eq!(host.info().backend, WebBackend::BrowserViewExport);
        assert_eq!(host.info().capabilities.renderer, "browser-view-export");
        assert!(host.info().capabilities.browser_view);
        assert!(!host.info().capabilities.gpu_surface);
        assert!(!host.info().capabilities.native_surface);
        let session = host.session.session().unwrap();
        assert!(session.config().browser_view_enabled);
        assert_eq!(
            session.config().renderer_override,
            Some(container_ir::RendererProfile::WebView)
        );
        assert_eq!(
            session.config().page_render_mode,
            container_render_skia::PageRenderMode::ExternalFrame
        );
        assert!(!session.is_current_frame_presented());
        for operation in [
            host.render_frame_json().map(|_| ()),
            host.render_snapshot_json().map(|_| ()),
            host.render_snapshot().map(|_| ()),
            host.render_snapshot_rgba().map(|_| ()),
            host.canvas_snapshot_json("canvas").map(|_| ()),
            host.canvas_snapshot_rgba("canvas").map(|_| ()),
            host.set_render_scale(2.0),
            host.acknowledge_presentation(1).map(|_| ()),
        ] {
            assert!(matches!(
                operation,
                Err(HostSessionError::Session(
                    container_runtime::SessionError::UnsupportedCapability(_)
                ))
            ));
        }
        host.unload();
        assert_eq!(host.info(), HostInfo::current());
        assert!(!host.info().capabilities.browser_view);
    }

    #[cfg(all(feature = "quickjs-native", not(target_arch = "wasm32")))]
    #[test]
    fn runtime_state_remains_readable_after_an_interrupted_appservice_turn() {
        use std::process::{Child, Command, Stdio};
        use std::time::{Duration, Instant};

        struct OwnedChild(Option<Child>);
        impl Drop for OwnedChild {
            fn drop(&mut self) {
                if let Some(mut process) = self.0.take() {
                    if let Err(error) = process.kill() {
                        eprintln!("owned Web state test child kill reported: {error}");
                    }
                    if let Err(error) = process.wait() {
                        eprintln!("owned Web state test child cleanup failed: {error}");
                    }
                }
            }
        }
        // Even the finite slow fixture has an independent exact-child watchdog:
        // failure of the engine interrupt cannot stall the rest of the suite.
        let mut owned = OwnedChild(Some(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::runtime_state_fault_child",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("WEAPP_CONTAINER_WEB_STATE_FAULT_CHILD", "1")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn owned Web state test child"),
        ));
        let started = Instant::now();
        loop {
            let process = owned.0.as_mut().unwrap();
            if process.try_wait().unwrap().is_some() {
                let output = owned.0.take().unwrap().wait_with_output().unwrap();
                assert!(
                    output.status.success(),
                    "stdout: {}\nstderr: {}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(15),
                "Web runtime state fixture exceeded its independent watchdog"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(all(feature = "quickjs-native", not(target_arch = "wasm32")))]
    #[test]
    #[ignore = "runs only in its owned watchdog child"]
    fn runtime_state_fault_child() {
        use container_bridge::op;
        use container_ir::{hex_digest, Module, ModuleFormat, ModuleScope};
        use container_runtime::EngineExecutionPolicy;
        use serde_json::{json, Value};

        assert_eq!(
            std::env::var("WEAPP_CONTAINER_WEB_STATE_FAULT_CHILD").as_deref(),
            Ok("1")
        );
        // Finite even if interruption breaks; the owner policy should stop it
        // long before its two-second/fixed-iteration limit.
        let source = "App({}); exports.slow=function(){var end=Date.now()+2000;var i=0;for(;i<200000000 && Date.now()<end;i++){}return i;};exports.safe=function(){return 42;};";
        let mut manifest = owner_api_manifest();
        manifest.modules.push(Module {
            id: "module:app.js".into(),
            sha256: hex_digest(source.as_bytes()),
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::App,
            dependencies: Vec::new(),
        });
        let mut host = WebHost::new();
        host.load_manifest_json_with_options(
            serde_json::to_vec(&manifest).unwrap(),
            SessionConfig {
                engine_execution: EngineExecutionPolicy {
                    turn_timeout_ms: Some(250),
                    bootstrap_timeout_ms: Some(5000),
                },
                ..Default::default()
            },
            WebSessionOptions {
                renderer_mode: WebRendererMode::BrowserView,
            },
        )
        .unwrap();
        let init = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "state-fault-init",
                op::APP_INIT,
                json!({"modules":[{"id":"module:app.js","source":source}]}),
            ))
            .unwrap();
        assert!(
            init.messages.iter().all(|m| m.payload["ok"] != false),
            "{init:?}"
        );
        let before: Value = serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap();
        let fault = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "state-fault-call",
                op::MODULE_CALL,
                json!({"moduleId":"module:app.js","export":"slow","args":[]}),
            ))
            .unwrap();
        assert!(
            fault
                .messages
                .iter()
                .any(|m| m.payload["error"]["code"] == "ERR_TIMEOUT"),
            "{fault:?}"
        );
        let state: Value = serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap();
        assert_eq!(state["requiresRestart"], true);
        assert_eq!(state["executionFault"]["code"], "ERR_TIMEOUT");
        assert_eq!(state["currentPage"], before["currentPage"]);
        assert_eq!(state["rendererProfile"], "webview");
        assert_eq!(state["viewRevision"], before["viewRevision"]);
        assert_eq!(state["renderRevision"], before["renderRevision"]);
        assert_eq!(
            host.runtime_state_json().unwrap(),
            serde_json::to_vec(&state).unwrap()
        );
        let rejected = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "state-fault-rejected",
                op::MODULE_CALL,
                json!({"moduleId":"module:app.js","export":"safe","args":[]}),
            ))
            .unwrap();
        assert!(
            rejected.messages.iter().any(|m| m.payload["ok"] == false),
            "{rejected:?}"
        );
        let after: Value = serde_json::from_slice(&host.runtime_state_json().unwrap()).unwrap();
        assert_eq!(after["executionFault"], state["executionFault"]);
        assert_eq!(after["requiresRestart"], true);
        host.unload();
        assert!(matches!(
            host.runtime_state_json(),
            Err(HostSessionError::NotLoaded)
        ));
    }

    #[test]
    fn external_consumed_input_export_is_revision_bound_and_never_uses_latest_state() {
        use container_bridge::op;
        use container_ir::{
            hex_digest, parse_wxml, AppInfo, CompilerInfo, ContainerManifestV1, Route, RouteKind,
            Template,
        };
        use serde_json::{json, Value};
        let bytes = parse_wxml(r#"<view id="root" data-count="{{count}}"/>"#)
            .unwrap()
            .canonical_json()
            .unwrap();
        let pointer = format!("sha256:{}", hex_digest(&bytes));
        let manifest = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "external-input-wire-fixture".into(),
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
                entry_module: "pages/index/index.js".into(),
            }],
            templates: vec![Template {
                id: "template:pages/index/index.wxml".into(),
                wxml_ast: pointer.clone(),
                bindings: vec![],
                wxs_modules: Default::default(),
            }],
            ..Default::default()
        };
        let mut host = WebHost::new();
        assert!(matches!(
            host.last_frame_input_json(1),
            Err(HostSessionError::NotLoaded)
        ));
        host.load_manifest_json_with_options(
            serde_json::to_vec(&manifest).unwrap(),
            test_session_config(),
            WebSessionOptions {
                renderer_mode: WebRendererMode::ExternalFrame,
            },
        )
        .unwrap();
        host.start_session("input-init").unwrap();
        host.dispatch_lifecycle("input-launch", "launch").unwrap();
        let dispatch = |host: &mut WebHost, operation, payload| {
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
                    .all(|message| message.payload["ok"] != false),
                "{batch:?}"
            );
        };
        dispatch(
            &mut host,
            op::PAGE_PUSH,
            json!({"path":"pages/index/index","data":{"count":1}}),
        );
        dispatch(
            &mut host,
            op::RENDER_COMMIT,
            json!({
                "templateId":"template:pages/index/index.wxml", "frameId":901,
                "viewport":{"x":12.5,"y":-7.25,"width":100.1,"height":50.2},
                "blobs":{pointer:bytes},
            }),
        );
        let revision = host.render_revision().unwrap();
        let encoded = host.last_frame_input_json(revision).unwrap();
        let proof: Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(proof["version"], "1.0");
        assert_eq!(proof["sessionId"], "session-1");
        assert_eq!(proof["renderRevision"], revision.to_string());
        let input = &proof["consumedInput"];
        assert!(input["pageId"].is_string());
        assert!(input["templateRevision"].is_string());
        assert_eq!(input["routePath"], "pages/index/index");
        let exported: Value = serde_json::from_slice(&host.render_frame_json().unwrap()).unwrap();
        assert_eq!(input["viewport"], exported["viewport"]);
        assert_eq!(
            input["viewport"],
            json!({"x":12.5,"y":-7.25,"width":100.1,"height":50.2})
        );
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
        assert_eq!(host.last_frame_input_json(revision).unwrap(), encoded);
        host.acknowledge_presentation(revision).unwrap();
        assert_eq!(host.last_frame_input_json(revision).unwrap(), encoded);
        host.set_render_scale(2.0).unwrap();
        let scaled = host.render_revision().unwrap();
        assert!(scaled > revision);
        assert!(
            matches!(host.last_frame_input_json(revision), Err(HostSessionError::BridgeBatch(error)) if error.code == container_bridge::BridgeErrorCode::Cancelled)
        );
        let scaled_proof: Value =
            serde_json::from_slice(&host.last_frame_input_json(scaled).unwrap()).unwrap();
        assert_eq!(scaled_proof["consumedInput"], *input);
        let manual: Value = serde_json::from_slice(&host.render_frame_json().unwrap()).unwrap();
        dispatch(&mut host, op::RENDER_COMMIT, json!({"frame":manual}));
        let manual_revision = host.render_revision().unwrap();
        let manual_proof: Value =
            serde_json::from_slice(&host.last_frame_input_json(manual_revision).unwrap()).unwrap();
        assert!(manual_proof["consumedInput"].is_null());
        assert_eq!(manual_proof["renderRevision"], manual_revision.to_string());
        host.unload();
        assert!(matches!(
            host.last_frame_input_json(manual_revision),
            Err(HostSessionError::NotLoaded)
        ));
    }

    #[test]
    fn external_renderer_exports_frame_and_keeps_software_diagnostics_separate() {
        use container_bridge::op;
        use container_ir::{AppInfo, CompilerInfo, ContainerManifestV1};
        use serde_json::json;

        let manifest = serde_json::to_vec(&ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "web-external-frame-test".into(),
                platform: "weapp".into(),
            },
            app: AppInfo {
                app_json: "app.json".into(),
                entry_module: "app.js".into(),
            },
            ..Default::default()
        })
        .unwrap();
        let mut host = WebHost::new();
        host.load_manifest_json_with_options(
            &manifest,
            test_session_config(),
            WebSessionOptions {
                renderer_mode: WebRendererMode::ExternalFrame,
            },
        )
        .unwrap();
        assert_eq!(host.info().backend, WebBackend::ExternalFrameExport);
        assert_eq!(host.info().capabilities.renderer, "external-frame-export");
        assert!(!host.info().capabilities.gpu_surface);
        host.start_session("external-init").unwrap();
        let render_request = BridgeEnvelope::request(
            "session-1",
            "external-render",
            op::RENDER_COMMIT,
            json!({"frame": {
                "frameId": 4,
                "viewport": {"x":0,"y":0,"width":1,"height":1},
                "root": {"id":"page","bounds":{"x":0,"y":0,"width":1,"height":1},
                    "background":{"red":12,"green":34,"blue":56,"alpha":255},
                    "opacity":1,"children":[]}
            }}),
        );
        let render = host.dispatch(render_request.clone()).unwrap();
        assert_eq!(
            render.messages[0].payload["backend"],
            "external-frame-export"
        );
        let exported: serde_json::Value =
            serde_json::from_slice(&host.render_frame_json().unwrap()).unwrap();
        assert_eq!(exported["frame_id"], 4);
        assert_eq!(host.render_snapshot_rgba().unwrap(), [12, 34, 56, 255]);
        assert!(!host.has_gpu_surface().unwrap());
        assert_eq!(host.info().capabilities.renderer, "external-frame-export");

        let revision = host.render_revision().unwrap();
        assert_eq!(revision, 1);
        assert!(host.acknowledge_presentation(4).is_err());
        host.acknowledge_presentation(revision).unwrap();
        assert!(host
            .acknowledge_presentation(revision)
            .unwrap()
            .messages
            .is_empty());

        // An application may reuse frameId while density/scrolling changes the
        // accepted presentation. Only the renderer-owned token can ACK it.
        host.dispatch(render_request).unwrap();
        let next_revision = host.render_revision().unwrap();
        assert!(next_revision > revision);
        assert!(host.acknowledge_presentation(revision).is_err());
        host.acknowledge_presentation(next_revision).unwrap();

        // A bad reload must retain both the old session and presentation mode.
        assert!(host
            .load_manifest_json(b"{}", test_session_config())
            .is_err());
        assert_eq!(host.info().capabilities.renderer, "external-frame-export");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&host.render_frame_json().unwrap())
                .unwrap()["frame_id"],
            4
        );

        host.load_manifest_json(&manifest, test_session_config())
            .unwrap();
        assert_eq!(host.info(), HostInfo::current());
        host.unload();
        assert_eq!(host.info(), HostInfo::current());
    }

    #[test]
    fn exposes_web_capability_metadata() {
        let info = HostInfo::current();
        assert_eq!(info.platform, "web");
        assert!(info.capabilities.web);
        assert!(!info.capabilities.native_surface);
        assert_eq!(info.backend, WebBackend::Stub);
        assert_eq!(info.capabilities.renderer, "software-fallback");
        assert!(!info.capabilities.browser_view);
        assert!(!info.capabilities.gpu_surface);
        assert_eq!(
            info.capabilities.quickjs,
            engine_provider_compiled(EngineKind::Quickjs)
        );
        assert_eq!(
            info.capabilities.v8,
            engine_provider_compiled(EngineKind::V8)
        );
    }

    #[test]
    fn loads_manifest_and_dispatches_bridge_batch() {
        use container_bridge::op;
        use container_ir::{AppInfo, CompilerInfo, ContainerManifestV1, Integrity};
        use serde_json::json;

        let manifest = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "web-host-test".into(),
                platform: "weapp".into(),
            },
            app: AppInfo {
                app_json: "app.json".into(),
                entry_module: "app.js".into(),
            },
            integrity: Integrity {
                algorithm: "sha256".into(),
                root: String::new(),
            },
            ..Default::default()
        };
        let mut host = WebHost::new();
        assert!(matches!(
            host.render_frame_json(),
            Err(HostSessionError::NotLoaded)
        ));
        host.load_manifest_json(
            serde_json::to_vec(&manifest).unwrap(),
            test_session_config(),
        )
        .unwrap();
        assert!(matches!(
            host.render_frame_json(),
            Err(HostSessionError::NoRenderFrame)
        ));
        let response = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "r1",
                op::APP_INIT,
                json!({}),
            ))
            .unwrap();
        assert_eq!(response.messages.len(), 2);
        assert!(host.session_initialized());
        assert_eq!(
            host.session.session().unwrap().provider_name(),
            "browser-native"
        );
        for name in [
            "wx.login",
            "wx.checkSession",
            "wx.getLocation",
        ] {
            let denied = host
                .dispatch(BridgeEnvelope::request(
                    "session-1",
                    format!("missing-{name}"),
                    op::API_CALL,
                    json!({"name":name}),
                ))
                .unwrap();
            assert_eq!(
                denied.messages[0].payload["ok"], false,
                "unconfigured browser API fabricated success: {name}"
            );
            assert_eq!(
                denied.messages[0].payload["error"]["code"],
                "ERR_UNSUPPORTED_CAPABILITY"
            );
        }
        assert_eq!(response.messages[0].payload["host"]["kind"], "web");
        assert_eq!(
            response.messages[0].payload["engineProviderAvailable"],
            engine_provider_compiled(host.session.session().unwrap().config().engine)
        );
        let render = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "render-1",
                op::RENDER_COMMIT,
                json!({
                    "frame": {
                        "frameId": 3,
                        "viewport": {"x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0},
                        "root": {
                            "id": "root",
                            "bounds": {"x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0},
                            "background": {"red": 12, "green": 34, "blue": 56, "alpha": 255},
                            "opacity": 1.0,
                            "children": []
                        }
                    }
                }),
            ))
            .unwrap();
        assert_eq!(render.messages[0].payload["frameId"], 3);
        let snapshot: serde_json::Value =
            serde_json::from_slice(&host.render_snapshot_json().unwrap()).unwrap();
        assert_eq!(snapshot["frame_id"], 3);
        assert_eq!(snapshot["width"], 1);
        assert_eq!(snapshot["pixels"], serde_json::json!([12, 34, 56, 255]));
        assert_eq!(host.render_snapshot_rgba().unwrap(), vec![12, 34, 56, 255]);
        let frame: serde_json::Value =
            serde_json::from_slice(&host.render_frame_json().unwrap()).unwrap();
        assert_eq!(frame["frame_id"], 3);
        assert_eq!(frame["root"]["background"]["green"], 34);
        assert_eq!(frame["root"]["children"], serde_json::json!([]));
        assert_eq!(host.render_snapshot_rgba().unwrap(), vec![12, 34, 56, 255]);
        host.unload();
        assert!(matches!(
            host.render_frame_json(),
            Err(HostSessionError::NotLoaded)
        ));
    }

    #[test]
    fn v8_session_matches_shared_runtime_provider_availability() {
        use container_ir::{AppInfo, CompilerInfo, ContainerManifestV1, Integrity};
        use container_runtime::SessionError;

        let manifest = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "web-v8-provider".into(),
                platform: "weapp".into(),
            },
            app: AppInfo {
                app_json: "app.json".into(),
                entry_module: "app.js".into(),
            },
            integrity: Integrity {
                algorithm: "sha256".into(),
                root: String::new(),
            },
            ..Default::default()
        };
        let config = SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        };
        let mut host = WebHost::new();
        // The runtime's feature set can be unified through the simulator or
        // another host even when this crate's forwarding feature is absent.
        // Assert the provider that was actually compiled, including the
        // genuine provider-free build, without accepting a fallback.
        let result = host.load_manifest_json(serde_json::to_vec(&manifest).unwrap(), config);
        if engine_provider_compiled(EngineKind::V8) {
            result.expect("a compiled V8 provider must construct a native session");
            let init = host
                .start_session("v8-init")
                .expect("app.init must succeed");
            assert_eq!(init.messages[0].payload["engine"], "v8");
            assert_eq!(init.messages[0].payload["engineProviderAvailable"], true);
            assert!(host.session_initialized());
        } else {
            let error = result.expect_err("V8 must fail when the shared runtime has no provider");
            assert!(matches!(
                error,
                HostSessionError::Session(SessionError::EngineUnavailable {
                    engine: EngineKind::V8
                })
            ));
            assert!(error.to_string().contains("ERR_ENGINE"));
            assert!(!host.has_session());
            assert!(!host.is_initialized());
        }
    }

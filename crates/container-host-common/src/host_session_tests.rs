    use super::*;
    use container_bridge::op;
    use container_ir::{AppInfo, CapabilitySupport, CompilerInfo, ContainerManifestV1, Integrity};
    use serde_json::json;

    fn manifest_json() -> Vec<u8> {
        let manifest = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "host-common-test".into(),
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
        let mut manifest = manifest;
        manifest
            .capabilities
            .insert("wx.timer".into(), CapabilitySupport::Full);
        manifest
            .capabilities
            .insert("wx.canvas.draw".into(), CapabilitySupport::Partial);
        serde_json::to_vec(&manifest).unwrap()
    }

    fn view_script_manifest_json() -> Vec<u8> {
        let mut manifest: ContainerManifestV1 = serde_json::from_slice(&manifest_json()).unwrap();
        manifest.view_scripts.push(container_ir::ViewScriptModule {
            id: "wxs:shared/format.wxs".into(),
            sha256: container_ir::hex_digest(b"module.exports = {};"),
            dependencies: Vec::new(),
        });
        manifest.refresh_integrity().unwrap();
        serde_json::to_vec(&manifest).unwrap()
    }

    fn legacy_view_script_manifest_json() -> Vec<u8> {
        let source = b"module.exports = {};";
        let mut manifest: ContainerManifestV1 = serde_json::from_slice(&manifest_json()).unwrap();
        manifest.assets.push(container_ir::Asset {
            path: "shared/legacy.wxs".into(),
            sha256: container_ir::hex_digest(source),
            mime: "application/javascript".into(),
            size: source.len() as u64,
        });
        manifest.refresh_integrity().unwrap();
        serde_json::to_vec(&manifest).unwrap()
    }

    #[test]
    fn declared_view_manifest_requires_the_selected_native_provider() {
        for engine in [
            container_core::EngineKind::Quickjs,
            container_core::EngineKind::V8,
        ] {
            // Query the shared runtime: workspace feature unification can
            // enable a provider through a different host dependency.
            let result = HostSession::from_manifest_json(
                view_script_manifest_json(),
                SessionConfig {
                    engine,
                    ..SessionConfig::default()
                },
            );
            if container_runtime::engine_provider_compiled(engine) {
                let host = result.unwrap();
                assert!(host.has_session());
                assert!(!host.initialized());
                assert_eq!(host.session().unwrap().config().engine, engine);
                // Loading the handle admits a declared View program. Its
                // source bytes and execution are verified during app.init.
                assert_eq!(host.session().unwrap().manifest().view_scripts.len(), 1);
            } else {
                let error = result.unwrap_err();
                assert!(matches!(
                    error,
                    HostSessionError::Session(SessionError::EngineUnavailable { engine: unavailable })
                        if unavailable == engine
                ));
                assert!(error.to_string().contains("ERR_ENGINE"));
            }
        }
    }

    #[test]
    fn legacy_view_manifest_is_rejected_before_creating_a_host_handle() {
        let error = HostSession::from_manifest_json(
            legacy_view_script_manifest_json(),
            SessionConfig::default(),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            HostSessionError::Session(SessionError::UnsupportedCapability(_))
        ));
        assert!(error.to_string().contains("ERR_UNSUPPORTED_CAPABILITY"));
    }

    fn dom_config(id: &str) -> SessionConfig {
        SessionConfig {
            session_id: id.into(),
            browser_view_enabled: true,
            renderer_override: Some(container_ir::RendererProfile::WebView),
            page_render_mode: container_render_skia::PageRenderMode::ExternalFrame,
            ..SessionConfig::default()
        }
    }

    #[test]
    fn host_target_configuration_stays_lazy_and_rejects_unloaded_or_invalid_updates() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 375.0,
            height: 667.0,
        };
        let mut host = HostSession::empty();
        assert!(matches!(
            host.stage_skia_render_target(viewport, 2.0),
            Err(HostSessionError::NotLoaded)
        ));
        assert!(matches!(
            host.repaint_current_skia_page(2.0),
            Err(HostSessionError::NotLoaded)
        ));
        host.load_manifest_json(manifest_json(), dom_config("target-lazy"))
            .unwrap();
        host.start("target-start").unwrap();
        let target = host.validate_skia_render_target(viewport, 2.0).unwrap();
        assert_eq!(
            target,
            RenderTargetSize {
                width: 750,
                height: 1334
            }
        );
        assert_eq!(
            host.stage_skia_render_target(viewport, 2.0).unwrap(),
            target
        );
        assert!(host.stage_skia_render_target(viewport, f64::NAN).is_err());
        assert_eq!(host.repaint_current_skia_page(2.0).unwrap(), None);
        assert_eq!(host.render_revision(), 0);
        assert!(host.accepted_page_observation().unwrap().is_none());
        assert!(!host.page_render_status().unwrap().page_object_initialized);
    }

    #[test]
    fn ordinary_dom_load_and_passive_reads_never_initialize_skia() {
        let mut host = HostSession::empty();
        assert!(matches!(
            host.accepted_page_observation(),
            Err(HostSessionError::NotLoaded)
        ));
        assert!(matches!(
            host.page_render_status(),
            Err(HostSessionError::NotLoaded)
        ));
        assert!(matches!(
            host.render_target_for_revision(0),
            Err(HostSessionError::NotLoaded)
        ));
        host.load_manifest_json(manifest_json(), dom_config("dom"))
            .unwrap();
        assert!(host.session().unwrap().renderer_if_initialized().is_none());
        host.start("dom-start").unwrap();
        assert_eq!(host.render_revision(), 0);
        assert_eq!(host.render_duration_ms().unwrap(), 0.0);
        assert_eq!(host.renderer_backend().unwrap(), "external-frame-export");
        assert!(!host.has_native_surface().unwrap());
        assert!(!host.has_gpu_surface().unwrap());
        assert!(host.accepted_page_observation().unwrap().is_none());
        assert!(!host.page_render_status().unwrap().page_object_initialized);
        assert!(matches!(host.render_target_for_revision(1),
            Err(HostSessionError::BridgeBatch(error)) if error.code == container_bridge::BridgeErrorCode::Cancelled));
        #[cfg(all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        ))]
        assert!(!host.has_metal_context().unwrap());
        assert!(matches!(
            host.render_snapshot(),
            Err(HostSessionError::NoRenderFrame)
        ));
        assert!(matches!(
            host.render_snapshot_ref(),
            Err(HostSessionError::NoRenderFrame)
        ));
        assert!(matches!(
            host.capture_render_snapshot(),
            Err(HostSessionError::NoRenderFrame)
        ));
        assert!(matches!(
            host.render_root_id(),
            Err(HostSessionError::NoRenderFrame)
        ));
        assert!(matches!(
            host.canvas_snapshot("missing"),
            Err(HostSessionError::NoRenderFrame)
        ));
        let mut replacement: ContainerManifestV1 =
            serde_json::from_slice(&manifest_json()).unwrap();
        replacement.assets.push(container_ir::Asset {
            path: "development.txt".into(),
            sha256: container_ir::hex_digest(b""),
            mime: "text/plain".into(),
            size: 0,
        });
        replacement.refresh_integrity().unwrap();
        host.replace_manifest_json(serde_json::to_vec(&replacement).unwrap())
            .unwrap();
        assert!(host.session().unwrap().renderer_if_initialized().is_none());

        // The old getter deliberately opts in to concrete Skia ownership, but
        // does not present a DOM document or change its authority namespace.
        let session = host.session().unwrap();
        assert!(session.renderer().last_frame().is_none());
        assert!(session.renderer_if_initialized().is_some());
        assert!(!session.is_current_frame_presented());
    }

    #[test]
    fn host_page_observation_borrows_the_same_accepted_pixels_and_target() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        let viewport = container_render_skia::Rect {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 3.0,
        };
        host.session_mut()
            .unwrap()
            .renderer_mut()
            .commit(container_render_skia::RenderFrame {
                images: Default::default(),
                frame_id: 8000,
                viewport,
                root: container_render_skia::RenderNode::new("host-observed", viewport),
            })
            .unwrap();
        let observed = host.accepted_page_observation().unwrap().unwrap();
        assert_eq!(observed.render_revision, host.render_revision());
        assert_eq!(
            observed.target,
            host.render_target_for_revision(observed.render_revision)
                .unwrap()
        );
        assert_eq!(
            observed.snapshot.unwrap().pixels.as_ptr(),
            host.render_snapshot_ref().unwrap().pixels.as_ptr()
        );
        assert_eq!(observed.snapshot.unwrap(), &host.render_snapshot().unwrap());
        assert_eq!(observed.frame.root.id, host.render_root_id().unwrap());
        assert_eq!(
            host.page_render_status().unwrap().last_render_ms,
            host.render_duration_ms().unwrap()
        );
        assert!(matches!(host.render_target_for_revision(8000),
            Err(HostSessionError::BridgeBatch(error)) if error.code == container_bridge::BridgeErrorCode::Cancelled));
        host.unload();
        assert!(matches!(
            host.accepted_page_observation(),
            Err(HostSessionError::NotLoaded)
        ));
    }

    #[test]
    fn ordinary_dom_reload_failure_keeps_the_unallocated_running_session() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), dom_config("running-dom")).unwrap();
        host.start("dom-start").unwrap();
        host.session_mut()
            .unwrap()
            .app_service_mut()
            .set_storage("running", json!(true))
            .unwrap();
        let valid_manifest = manifest_json();
        for bytes in [b"{}".as_slice(), valid_manifest.as_slice()] {
            let mut config = dom_config("replacement");
            if bytes != b"{}" {
                config.session_id = " ".into();
            }
            assert!(host.load_manifest_json(bytes, config).is_err());
            let retained = host.session().unwrap();
            assert_eq!(retained.config().session_id, "running-dom");
            assert!(retained.initialized());
            assert_eq!(
                retained.app_service().storage().get("running"),
                Some(&json!(true))
            );
            assert!(retained.renderer_if_initialized().is_none());
        }
        host.load_manifest_json(manifest_json(), dom_config("replacement"))
            .unwrap();
        let replacement = host.session().unwrap();
        assert_eq!(replacement.config().session_id, "replacement");
        assert!(!replacement.initialized());
        assert!(replacement.app_service().storage().is_empty());
        assert!(replacement.renderer_if_initialized().is_none());
    }

    #[test]
    fn renderer_preparation_failure_preserves_the_running_session() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        host.start("initial-start").unwrap();
        host.session_mut()
            .unwrap()
            .app_service_mut()
            .set_storage("running", json!(true))
            .unwrap();
        let prepared = std::cell::Cell::new(0);
        let config = SessionConfig {
            session_id: "replacement".into(),
            ..SessionConfig::default()
        };
        let error = host
            .load_manifest_json_with_renderer(manifest_json(), config.clone(), |_| {
                prepared.set(prepared.get() + 1);
                Err(RenderError::Unsupported("required-host-font-decoder"))
            })
            .unwrap_err();
        assert!(matches!(error, HostSessionError::Render(_)));
        assert_eq!(prepared.get(), 1);
        assert!(host.initialized());
        assert_eq!(host.session().unwrap().config().session_id, "session-1");
        assert_eq!(
            host.session()
                .unwrap()
                .app_service()
                .storage()
                .get("running"),
            Some(&json!(true))
        );
        assert!(host
            .load_manifest_json_with_renderer(b"{}", config.clone(), |_| {
                prepared.set(prepared.get() + 1);
                Ok(())
            })
            .is_err());
        assert_eq!(prepared.get(), 1, "invalid manifests never enter the host");
        host.load_manifest_json_with_renderer(manifest_json(), config, |_| {
            prepared.set(prepared.get() + 1);
            Ok(())
        })
        .unwrap();
        assert_eq!(prepared.get(), 2);
        assert!(!host.initialized());
        assert_eq!(host.session().unwrap().config().session_id, "replacement");
        assert!(host.session().unwrap().app_service().storage().is_empty());
    }

    #[test]
    fn declared_view_full_reload_uses_a_fresh_session_when_the_provider_exists() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        host.start("initial-start").unwrap();
        host.session_mut()
            .unwrap()
            .app_service_mut()
            .set_storage("previous-session", json!(true))
            .unwrap();
        let result = host.load_manifest_json(
            view_script_manifest_json(),
            SessionConfig {
                session_id: "replacement-session".into(),
                ..SessionConfig::default()
            },
        );
        if container_runtime::engine_provider_compiled(container_core::EngineKind::Quickjs) {
            result.unwrap();
            assert!(!host.initialized());
            assert_eq!(
                host.session().unwrap().config().session_id,
                "replacement-session"
            );
            assert!(host.session().unwrap().app_service().storage().is_empty());
        } else {
            let error = result.unwrap_err();
            assert!(matches!(
                error,
                HostSessionError::Session(SessionError::EngineUnavailable {
                    engine: container_core::EngineKind::Quickjs
                })
            ));
            assert!(error.to_string().contains("ERR_ENGINE"));
            assert!(host.initialized());
            assert_eq!(host.session().unwrap().config().session_id, "session-1");
            assert_eq!(
                host.session()
                    .unwrap()
                    .app_service()
                    .storage()
                    .get("previous-session"),
                Some(&json!(true))
            );
        }
    }

    #[test]
    fn rejected_view_reloads_preserve_the_previous_live_host_session() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        host.start("initial-start").unwrap();
        let push = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "page",
                op::PAGE_PUSH,
                json!({"path":"pages/index/index", "data":{"retained":true}}),
            ))
            .unwrap();
        assert_eq!(push.messages[0].payload["ok"], true);
        host.session_mut()
            .unwrap()
            .app_service_mut()
            .set_storage("retained", json!(true))
            .unwrap();
        let old_manifest = host.session().unwrap().manifest().clone();
        let error = host
            .load_manifest_json(
                legacy_view_script_manifest_json(),
                SessionConfig {
                    session_id: "replacement-session".into(),
                    ..SessionConfig::default()
                },
            )
            .unwrap_err();
        assert!(matches!(
            error,
            HostSessionError::Session(SessionError::UnsupportedCapability(_))
        ));
        let error = host
            .replace_manifest_json(legacy_view_script_manifest_json())
            .unwrap_err();
        assert!(matches!(
            error,
            HostSessionError::Session(SessionError::UnsupportedCapability(_))
        ));
        let error = host
            .replace_manifest_json(view_script_manifest_json())
            .unwrap_err();
        if container_runtime::engine_provider_compiled(container_core::EngineKind::Quickjs) {
            // Declared View support does not permit changing executable
            // inputs behind a running session. This needs a full reload.
            assert!(matches!(
                error,
                HostSessionError::Session(SessionError::Config(_))
            ));
            assert!(error.to_string().contains("restart the session"));
        } else {
            // Metadata-only replacement enforces the same selected-provider
            // requirement as construction and full replacement.
            assert!(matches!(
                error,
                HostSessionError::Session(SessionError::EngineUnavailable {
                    engine: container_core::EngineKind::Quickjs
                })
            ));
            assert!(error.to_string().contains("ERR_ENGINE"));
        }
        let session = host.session().unwrap();
        assert_eq!(session.manifest(), &old_manifest);
        assert_eq!(session.config().session_id, "session-1");
        assert!(session.initialized());
        assert_eq!(session.app_service().pages().len(), 1);
        assert_eq!(
            session.app_service().pages().current().unwrap().data["retained"],
            true
        );
        assert_eq!(
            session.app_service().storage().get("retained"),
            Some(&json!(true))
        );
        let resumed = host.start("still-live").unwrap();
        assert_eq!(resumed.messages[0].payload["ok"], true);
    }

    #[test]
    fn rejects_dispatch_before_manifest_load() {
        let mut host = HostSession::empty();
        let envelope = BridgeEnvelope::request("session-1", "r1", op::APP_INIT, json!({}));
        assert!(matches!(
            host.dispatch(envelope),
            Err(HostSessionError::NotLoaded)
        ));
    }

    #[test]
    fn json_dispatch_returns_a_complete_batch() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        let envelope = BridgeEnvelope::request("session-1", "r1", op::APP_INIT, json!({}));
        let response = host
            .dispatch_json(serde_json::to_vec(&envelope).unwrap())
            .unwrap();
        let batch: BridgeBatch = serde_json::from_slice(&response).unwrap();
        assert_eq!(batch.messages.len(), 2);
        assert!(host.initialized());
    }

    #[test]
    fn json_dispatch_accepts_one_validated_batch_and_applies_messages_in_order() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        let input = BridgeBatch::new(vec![
            BridgeEnvelope::request("session-1", "init", op::APP_INIT, json!({})),
            BridgeEnvelope::request(
                "session-1",
                "push",
                op::PAGE_PUSH,
                json!({"path":"pages/home/index"}),
            ),
        ]);
        let output = host
            .dispatch_json(serde_json::to_vec(&input).unwrap())
            .unwrap();
        let batch: BridgeBatch = serde_json::from_slice(&output).unwrap();
        // app.init and page.push each emit a response and diagnostic. The
        // order is the order submitted by the host.
        assert_eq!(batch.messages.len(), 4);
        assert_eq!(batch.messages[0].request_id, "init");
        assert_eq!(batch.messages[0].op, op::APP_INIT);
        assert_eq!(batch.messages[2].request_id, "push");
        assert_eq!(batch.messages[2].payload["ok"], true);
        assert_eq!(host.session().unwrap().app_service().pages().len(), 1);
    }

    #[test]
    fn batch_validation_happens_before_any_runtime_mutation() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        let input = BridgeBatch::new(vec![
            BridgeEnvelope::request("session-1", "init", op::APP_INIT, json!({})),
            // The second envelope is malformed for this batch because it
            // belongs to another session. The first message must not run.
            BridgeEnvelope::request("other-session", "push", op::PAGE_PUSH, json!({})),
        ]);
        let error = host
            .dispatch_batch(input)
            .expect_err("mixed-session batch must be rejected");
        assert!(matches!(error, HostSessionError::BridgeBatch(_)));
        assert!(!host.initialized());
        assert_eq!(
            host.session().unwrap().app_service().pages().len(),
            0,
            "rejected batch must not mutate the page stack"
        );
    }

    #[test]
    fn batch_cancel_and_deadline_are_observable_without_partial_mutation() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        let mut expired = BridgeEnvelope::request(
            "session-1",
            "expired",
            op::PAGE_PUSH,
            json!({"path":"pages/expired/index"}),
        );
        expired.deadline_ns = Some(1);
        let cancelled = BridgeEnvelope::request(
            "session-1",
            "cancel",
            op::CANCEL,
            json!({"cancelToken":"batch-cancel"}),
        );
        let mut blocked = BridgeEnvelope::request(
            "session-1",
            "blocked",
            op::PAGE_PUSH,
            json!({"path":"pages/blocked/index"}),
        );
        blocked.cancel_token = Some("batch-cancel".into());
        let output = host
            .dispatch_batch(BridgeBatch::new(vec![
                BridgeEnvelope::request("session-1", "init", op::APP_INIT, json!({})),
                expired,
                cancelled,
                blocked,
            ]))
            .unwrap();
        assert_eq!(output.messages[2].payload["error"]["code"], "ERR_TIMEOUT");
        assert_eq!(output.messages[3].payload["cancelled"], true);
        assert_eq!(output.messages[4].payload["error"]["code"], "ERR_CANCELLED");
        assert_eq!(host.session().unwrap().app_service().pages().len(), 0);
    }

    #[test]
    fn start_and_lifecycle_helpers_preserve_core_ordering() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        assert_eq!(host.lifecycle_state().unwrap(), LifecycleState::Created);
        assert_eq!(host.lifecycle_sequence().unwrap(), 0);
        let init = host.start("init").unwrap();
        assert_eq!(init.messages[0].payload["ok"], true);
        let launch = host.lifecycle("launch", "launch").unwrap();
        assert_eq!(launch.messages[0].payload["state"], "Active");
        assert_eq!(host.lifecycle_state().unwrap(), LifecycleState::Active);
        assert_eq!(host.lifecycle_sequence().unwrap(), 1);
        host.lifecycle("hide", "hide").unwrap();
        assert_eq!(host.lifecycle_state().unwrap(), LifecycleState::Background);
        assert_eq!(host.lifecycle_sequence().unwrap(), 2);
    }

    #[test]
    fn complete_window_json_validates_before_mutation_and_preserves_display_on_legacy_resize() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        host.start("init").unwrap();
        let observation = json!({
            "windowWidth":393,"windowHeight":800,"pixelRatio":2.75,
            "screenWidth":393,"screenHeight":873,"statusBarHeight":24.0,
            "screenTop":0.0,"deviceOrientation":"portrait"
        });
        let bytes = serde_json::to_vec(&observation).unwrap();
        let batch: BridgeBatch =
            serde_json::from_slice(&host.notify_window_metrics_json(&bytes).unwrap()).unwrap();
        assert_eq!(batch.messages[0].payload["type"], "host.resize");
        let previous = host.session().unwrap().config().host.clone();
        for invalid in [
            b"{".as_slice().to_vec(),
            serde_json::to_vec(&json!({"windowWidth":1,"windowHeight":2})).unwrap(),
            serde_json::to_vec(&{
                let mut invalid = observation.clone();
                invalid["pixelRatio"] = json!(0);
                invalid
            })
            .unwrap(),
        ] {
            assert!(host.notify_window_metrics_json(invalid).is_err());
            let actual = &host.session().unwrap().config().host;
            assert_eq!(actual.window_width, previous.window_width);
            assert_eq!(actual.window_height, previous.window_height);
            assert_eq!(actual.display_metrics, previous.display_metrics);
        }
        let duplicate: BridgeBatch =
            serde_json::from_slice(&host.notify_window_metrics_json(bytes).unwrap()).unwrap();
        assert!(duplicate.messages.is_empty());
        host.notify_viewport_resize_json(500, 600).unwrap();
        let actual = &host.session().unwrap().config().host;
        assert_eq!((actual.window_width, actual.window_height), (500, 600));
        assert_eq!(actual.display_metrics, previous.display_metrics);
    }

    #[test]
    fn poll_timers_is_batch_oriented_and_requires_a_loaded_session() {
        let mut empty = HostSession::empty();
        assert!(matches!(
            empty.poll_timers(0),
            Err(HostSessionError::NotLoaded)
        ));

        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        // Timers are inert until the app.init handshake has completed.
        assert!(host.poll_timers(u64::MAX).unwrap().messages.is_empty());
        host.start("init").unwrap();
        let set = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "timer",
                op::API_CALL,
                json!({"name":"setTimeout", "delayMs":1, "callbackId":"host-cb"}),
            ))
            .unwrap();
        let timer_id = set.messages[0].payload["timerId"].as_u64().unwrap();
        let due_ns = host
            .session()
            .unwrap()
            .app_service()
            .timers()
            .entries()
            .find(|entry| entry.id.0 == timer_id)
            .unwrap()
            .due_ns;
        let fired = host.poll_timers(due_ns).unwrap();
        assert_eq!(fired.messages.len(), 1);
        assert_eq!(
            fired.messages[0].payload["timers"][0]["callbackId"],
            "host-cb"
        );

        let json = host.poll_timers_json(u64::MAX).unwrap();
        let batch: BridgeBatch = serde_json::from_slice(&json).unwrap();
        assert!(batch.messages.is_empty());
    }

    #[test]
    fn render_snapshot_is_one_host_consumable_batch() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        assert!(matches!(
            host.render_snapshot(),
            Err(HostSessionError::NoRenderFrame)
        ));
        assert!(matches!(
            host.render_root_id(),
            Err(HostSessionError::NoRenderFrame)
        ));
        host.start("init").unwrap();
        let response = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "render",
                op::RENDER_COMMIT,
                json!({
                    "frame": {
                        "frameId": 11,
                        "viewport": {"x": 0.0, "y": 0.0, "width": 2.0, "height": 1.0},
                        "root": {
                            "id": "root",
                            "bounds": {"x": 0.0, "y": 0.0, "width": 2.0, "height": 1.0},
                            "background": {"red": 1, "green": 2, "blue": 3, "alpha": 255},
                            "opacity": 1.0,
                            "children": []
                        }
                    }
                }),
            ))
            .unwrap();
        assert_eq!(response.messages[0].payload["frameId"], 11);
        assert_eq!(host.render_root_id().unwrap(), "root");
        let bytes = host.render_snapshot_json().unwrap();
        let snapshot: container_render_skia::RenderSnapshot =
            serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            (snapshot.frame_id, snapshot.width, snapshot.height),
            (11, 2, 1)
        );
        assert_eq!(snapshot.pixels, vec![1, 2, 3, 255, 1, 2, 3, 255]);
    }

    #[test]
    fn canvas_snapshot_is_independent_from_page_snapshot() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        host.start("init").unwrap();
        assert!(host.session().unwrap().renderer_if_initialized().is_none());
        let response = host
            .dispatch(BridgeEnvelope::request(
                "session-1",
                "canvas",
                op::API_CALL,
                json!({
                    "name": "wx.canvas.draw",
                    "canvasId": "main",
                    "width": 1,
                    "height": 1,
                    "commands": [
                        {"op": "setFillStyle", "args": ["#0a141e"]},
                        {"op": "fillRect", "args": [0, 0, 1, 1]}
                    ]
                }),
            ))
            .unwrap();
        assert_eq!(response.messages[0].payload["ok"], true);
        assert!(host.session().unwrap().renderer_if_initialized().is_none());
        assert_eq!(host.render_revision(), 0, "Canvas is not a page commit");
        let snapshot: RenderSnapshot =
            serde_json::from_slice(&host.canvas_snapshot_json("main").unwrap()).unwrap();
        assert_eq!((snapshot.width, snapshot.height), (1, 1));
        assert_eq!(snapshot.pixels, vec![10, 20, 30, 255]);
        assert!(matches!(
            host.render_snapshot(),
            Err(HostSessionError::NoRenderFrame)
        ));
    }

    #[test]
    fn failed_reload_preserves_the_running_session() {
        let mut host =
            HostSession::from_manifest_json(manifest_json(), SessionConfig::default()).unwrap();
        let init = BridgeEnvelope::request("session-1", "r1", op::APP_INIT, json!({}));
        host.dispatch(init).unwrap();
        assert!(host.initialized());
        let error = host.load_manifest_json(b"{}", SessionConfig::default());
        assert!(error.is_err());
        assert!(host.initialized());
    }

    #[test]
    fn ffi_write_refuses_to_overwrite_a_live_output() {
        let mut output = FfiBuffer {
            data: std::ptr::dangling_mut::<u8>(),
            len: 1,
        };
        assert_eq!(
            unsafe { ffi_write(&mut output, b"leak".to_vec()) },
            FFI_INVALID_ARGUMENT
        );
        assert_eq!(output.data, std::ptr::dangling_mut::<u8>());
        assert_eq!(output.len, 1);
    }

    #[test]
    fn ffi_buffer_release_is_idempotent_and_clears_ownership() {
        let mut output = FfiBuffer::empty();
        assert_eq!(
            unsafe { ffi_write(&mut output, b"bridge-result".to_vec()) },
            FFI_OK
        );
        assert!(!output.data.is_null());
        assert_eq!(output.len, 13);
        unsafe { ffi_buffer_free(&mut output) };
        assert!(output.data.is_null());
        assert_eq!(output.len, 0);
        // Native callers can safely run cleanup in both the success and
        // error paths; a second release does not touch an already-cleared
        // allocation.
        unsafe { ffi_buffer_free(&mut output) };
        assert!(output.data.is_null());
        assert_eq!(output.len, 0);
    }

    #[test]
    fn ffi_input_accepts_only_null_empty_and_valid_non_empty_buffers() {
        // A null pointer is a valid representation for an empty C string or
        // byte batch, but accepting it for a non-empty input would turn a
        // malformed JNI/Swift/ArkTS call into undefined behaviour.
        assert_eq!(
            unsafe { ffi_input(std::ptr::null(), 0) },
            Ok::<&[u8], i32>(&[])
        );
        assert_eq!(
            unsafe { ffi_input(std::ptr::null(), 1) },
            Err(FFI_INVALID_ARGUMENT)
        );

        let input = *b"container";
        assert_eq!(
            unsafe { ffi_input(input.as_ptr(), input.len()) },
            Ok(input.as_slice())
        );
    }

    #[test]
    fn ffi_write_error_is_structured_and_owns_a_releasable_buffer() {
        let mut output = FfiBuffer::empty();
        assert_eq!(
            unsafe { ffi_write_error(&mut output, "invalid manifest") },
            FFI_ERR
        );
        let payload: serde_json::Value =
            serde_json::from_slice(unsafe { std::slice::from_raw_parts(output.data, output.len) })
                .expect("FFI error output is JSON");
        assert_eq!(payload["ok"], false);
        assert_eq!(payload["error"], "invalid manifest");
        unsafe { ffi_buffer_free(&mut output) };
        assert!(output.data.is_null());
        assert_eq!(output.len, 0);
    }

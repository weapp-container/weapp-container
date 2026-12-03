    use super::*;
    use container_ir::{
        AppInfo, CompilerInfo, Module, ModuleFormat, ModuleScope, Route, RouteKind, Template,
    };

    const ID: &str = "logical-resize";

    fn request(operation: &str, payload: Value) -> BridgeEnvelope {
        BridgeEnvelope::request(ID, format!("test-{operation}"), operation, payload)
    }

    fn fixture(engine: EngineKind, mode: PageRenderMode, source: Option<&str>) -> Session {
        fixture_with_render(engine, mode, source, true)
    }

    fn fixture_with_render(
        engine: EngineKind,
        mode: PageRenderMode,
        source: Option<&str>,
        render: bool,
    ) -> Session {
        fixture_with_template(
            engine,
            mode,
            source,
            render,
            "<view id=\"target\" style=\"width:2px;height:1px\">{{count}}</view>",
        )
    }

    fn fixture_with_template(
        engine: EngineKind,
        mode: PageRenderMode,
        source: Option<&str>,
        render: bool,
        template: &str,
    ) -> Session {
        fixture_with_template_capabilities(engine, mode, source, render, template, &[])
    }

    fn fixture_with_template_capabilities(
        engine: EngineKind,
        mode: PageRenderMode,
        source: Option<&str>,
        render: bool,
        template: &str,
        extra_capabilities: &[&str],
    ) -> Session {
        let native = engine_provider_compiled(engine);
        assert!(
            native || source.is_none(),
            "native source requires its real engine"
        );
        let source = native.then(|| source.unwrap_or("App({}); Page({});"));
        let ast = container_ir::parse_wxml(template)
            .unwrap()
            .canonical_json()
            .unwrap();
        let pointer = format!("sha256:{}", container_ir::hex_digest(&ast));
        let mut manifest = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "logical-resize".into(),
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
                wxml_ast: pointer.clone(),
                bindings: vec![],
                wxs_modules: Default::default(),
            }],
            ..Default::default()
        };
        for name in [
            "wx.getWindowInfo",
            "wx.getSystemInfoSync",
            "wx.setStorageSync",
            "wx.getStorageSync",
            "wx.navigateTo",
            "wx.navigateBack",
            "getCurrentPages",
        ]
        .into_iter()
        .chain(extra_capabilities.iter().copied())
        {
            manifest
                .capabilities
                .insert(name.into(), CapabilitySupport::Partial);
        }
        if let Some(source) = source {
            manifest.modules.push(Module {
                id: "module:app.js".into(),
                sha256: container_ir::hex_digest(source.as_bytes()),
                format: ModuleFormat::Commonjs,
                scope: ModuleScope::App,
                dependencies: vec![],
            });
        }
        manifest.refresh_integrity().unwrap();
        let mut session = Session::new(
            manifest,
            SessionConfig {
                session_id: ID.into(),
                engine,
                page_render_mode: mode,
                host: HostMetadata {
                    window_width: 2,
                    window_height: 1,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        let mut payload = json!({"blobs":{pointer:ast}});
        if let Some(source) = source {
            payload["modules"] = json!([{"id":"module:app.js","source":source}]);
        }
        for (operation, payload) in [
            (op::APP_INIT, payload),
            (op::APP_LIFECYCLE, json!({"event":"launch"})),
            (op::PAGE_PUSH, json!({"path":"pages/index/index"})),
            (
                op::RENDER_COMMIT,
                json!({
                    "templateId":"template:pages/index/index.wxml", "useSessionResources":true,
                    "viewport":{"x":0,"y":0,"width":2,"height":1},
                }),
            ),
        ] {
            if operation == op::RENDER_COMMIT && !render {
                continue;
            }
            let batch = session.dispatch(request(operation, payload));
            assert_eq!(
                batch.messages[0].payload["ok"], true,
                "{operation}: {batch:?}"
            );
        }
        session
    }

    fn viewport() -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            width: 3.0,
            height: 2.0,
        }
    }

    fn resize_count(batch: &BridgeBatch) -> usize {
        batch
            .messages
            .iter()
            .filter(|message| message.payload["type"] == "host.resize")
            .count()
    }

    #[test]
    fn dropping_prepared_resize_keeps_old_picture_and_retires_old_input() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::ExternalFrame, None);
        let revision = session.render_revision();
        let old_frame = std::ptr::from_ref(session.skia_backend.renderer.last_frame().unwrap());
        let lifetime = session.input_lifetime_revision;
        let mut candidate = session.prepare_dev_logical_resize(viewport(), 2.0).unwrap();
        assert!(candidate.picture().unwrap().snapshot().is_none());
        assert_eq!(
            candidate.picture().unwrap().target(),
            RenderTargetSize {
                width: 6,
                height: 4
            }
        );
        assert_eq!(
            candidate.consumed_page_input().unwrap().viewport,
            viewport()
        );
        let effects = candidate.take_effects();
        assert_eq!(resize_count(&effects), 1);
        drop(candidate);
        assert_eq!(session.config.host.window_width, 2);
        assert_eq!(session.config.host.window_height, 1);
        assert_eq!(session.render_revision(), revision);
        assert_eq!(
            std::ptr::from_ref(session.skia_backend.renderer.last_frame().unwrap()),
            old_frame
        );
        assert_eq!(
            session.input_lifetime_revision,
            lifetime.map(|value| value + 1)
        );
        assert!(session.committed_frame_input.is_none());
        assert!(session.presented_revision.is_none());
        assert!(!session.observer_frame_valid);
    }

    #[test]
    fn acceptance_has_exact_consumed_input_and_defers_ready_until_owner_ack() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::ExternalFrame, None);
        let previous = session.render_revision();
        let before = session.view.template_revision;
        let mut receipt = session
            .prepare_dev_logical_resize(viewport(), 2.0)
            .unwrap()
            .accept_with_retirement();
        assert_eq!(receipt.render_revision(), Some(previous + 1));
        assert_eq!(
            receipt.consumed_page_input().unwrap().template_revision,
            before
        );
        assert_eq!(
            receipt.consumed_page_input(),
            session.last_frame_input(previous + 1)
        );
        assert_eq!(session.config.host.window_width, 3);
        assert_eq!(session.config.host.window_height, 2);
        assert!(!session.observer_frame_valid);
        assert!(session.presented_revision.is_none());
        assert!(session.pending_presentation.is_some());
        assert_eq!(resize_count(&receipt.take_effects()), 1);
        assert!(receipt.take_effects().messages.is_empty());
        let revision = receipt.render_revision().unwrap();
        drop(receipt); // Represents external-store unlock before completion.
        session.acknowledge_presentation(revision).unwrap();
        assert!(session.observer_frame_valid);
        assert_eq!(session.presented_revision, Some(revision));
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn resize_retains_animation_capture_and_installs_the_resized_raw_scene(engine: EngineKind) {
        let mut session = fixture_with_template(
            engine, PageRenderMode::ExternalFrame,
            Some("App({});Page({data:{anim:{actions:[{animates:[{type:'opacity',args:[1]}],option:{duration:100,delay:0,timingFunction:'linear',transformOrigin:'center'}}]}}});"),
            true, "<view id=\"target\" style=\"width:2px;height:1px;opacity:0.2\" animation=\"{{anim}}\"/>",
        );
        let captured = session
            .pending_native_animations
            .as_ref()
            .unwrap()
            .1
            .playback
            .captured_at;
        session.animation_clock.advance_to(captured).unwrap();
        session
            .acknowledge_presentation(session.render_revision())
            .unwrap();
        session
            .animation_clock
            .advance_to(captured + std::time::Duration::from_millis(50))
            .unwrap();
        let previous = session.render_revision();
        let receipt = session
            .prepare_dev_logical_resize(viewport(), 1.0)
            .unwrap()
            .accept_with_retirement();
        let resized = receipt.render_revision().unwrap();
        assert_eq!(resized, previous + 1);
        drop(receipt);
        assert_eq!(
            session.pending_native_animations.as_ref().unwrap().0,
            resized
        );
        assert_eq!(session.committed_animation_sample.unwrap().0, resized);
        assert!(session.retained_animation_scene.is_some());
        let frame = session.skia_backend.renderer.last_frame().unwrap();
        assert_eq!(frame.viewport, viewport());
        assert!((frame.root.children[0].opacity - 0.6).abs() < 1.0e-5);
        session.acknowledge_presentation(resized).unwrap();
        assert!(session.pending_native_animations.is_none());
        let template = session.view.template_revision;
        session
            .animation_clock
            .advance_to(captured + std::time::Duration::from_millis(66))
            .unwrap();
        let batch = session.poll_timers(0);
        assert!(
            batch.messages.iter().all(|message| message.op != op::ERROR),
            "{batch:?}"
        );
        assert_eq!(session.view.template_revision, template);
        assert_eq!(session.render_revision(), resized + 1);
        let sample = session.skia_backend.renderer.last_frame().unwrap();
        assert_eq!(sample.viewport, viewport());
        assert!((sample.root.children[0].opacity - 0.728).abs() < 1.0e-5);
        assert_eq!(
            session
                .last_frame_input(session.render_revision())
                .unwrap()
                .viewport,
            viewport()
        );
    }

    #[cfg(feature = "quickjs-native")]
    #[test]
    fn quickjs_logical_resize_preserves_animation_run_and_replaces_retained_scene() {
        resize_retains_animation_capture_and_installs_the_resized_raw_scene(EngineKind::Quickjs);
    }

    #[cfg(feature = "v8-native")]
    #[test]
    fn v8_logical_resize_preserves_animation_run_and_replaces_retained_scene() {
        resize_retains_animation_capture_and_installs_the_resized_raw_scene(EngineKind::V8);
    }

    #[test]
    fn post_hook_template_failure_retains_effect_batch_and_old_accepted_frame() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::ExternalFrame, None);
        let revision = session.render_revision();
        let pointer = session.manifest.templates[0].wxml_ast.clone();
        let mut resources = (*session.render_blobs).clone();
        resources.insert(pointer, b"invalid AST fixture".to_vec());
        session.render_blobs = Arc::new(resources);
        let failure = match session.prepare_dev_logical_resize(viewport(), 1.0) {
            Ok(_) => panic!("invalid AST accepted"),
            Err(failure) => failure,
        };
        assert_eq!(failure.error.code, BridgeErrorCode::Render);
        assert_eq!(resize_count(&failure.effects), 1);
        assert_eq!(session.render_revision(), revision);
        assert_eq!(session.config.host.window_width, 2);
        assert_eq!(session.config.host.window_height, 1);
    }

    #[test]
    fn settings_before_first_scene_keep_renderer_lazy_until_ordinary_pump() {
        let mut session = fixture_with_render(
            EngineKind::Quickjs,
            PageRenderMode::ExternalFrame,
            None,
            false,
        );
        assert!(session.skia_backend.renderer.peek().is_none());
        let mut candidate = session.prepare_dev_logical_resize(viewport(), 2.0).unwrap();
        assert!(candidate.picture().is_none());
        assert!(candidate.consumed_page_input().is_none());
        assert!(!candidate.requires_exact_raster_presentation());
        assert_eq!(resize_count(&candidate.take_effects()), 1);
        drop(candidate);
        assert!(session.skia_backend.renderer.peek().is_none());
        assert_eq!(session.config.host.window_width, 2);
        assert_eq!(session.render_revision(), 0);

        let mut receipt = session
            .prepare_dev_logical_resize(viewport(), 2.0)
            .unwrap()
            .accept_with_retirement();
        assert!(receipt.render_revision().is_none());
        assert!(receipt.consumed_page_input().is_none());
        assert_eq!(resize_count(&receipt.take_effects()), 1);
        assert!(session.skia_backend.renderer.peek().is_none());
        assert_eq!(session.config.host.window_width, 3);
        assert_eq!(session.render_revision(), 0);
        assert!(session.view.last_frame_id.is_none());
        assert!(session.accepted_view_document.is_none());
        assert!(session.pending_presentation.is_none());
        drop(receipt);
        let batch = session.dispatch(request(
            op::RENDER_COMMIT,
            json!({
                "templateId":"template:pages/index/index.wxml", "useSessionResources":true,
                "viewport":viewport(),
            }),
        ));
        assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
        assert_eq!(session.render_revision(), 1);
        assert_eq!(
            session.skia_backend.renderer.peek().unwrap().render_scale(),
            2.0
        );
        assert_eq!(
            session.accepted_page_observation().unwrap().target,
            RenderTargetSize {
                width: 6,
                height: 4
            }
        );
    }

    #[test]
    fn settings_after_navigation_never_relabel_the_old_page_scene() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::ExternalFrame, None);
        let old_revision = session.render_revision();
        let old_page = session.app_service.pages().current().unwrap().id;
        let old_frame = std::ptr::from_ref(session.skia_backend.renderer.last_frame().unwrap());
        let old_document = session.accepted_view_document.as_ref().unwrap().page_id;
        let pushed = session.dispatch(request(op::PAGE_PUSH, json!({"path":"pages/index/index"})));
        assert_eq!(pushed.messages[0].payload["ok"], true, "{pushed:?}");
        let new_page = session.app_service.pages().current().unwrap().id;
        assert_ne!(new_page, old_page);
        assert!(!session.has_current_skia_scene());
        let candidate = session.prepare_dev_logical_resize(viewport(), 2.0).unwrap();
        assert!(candidate.picture().is_none());
        assert!(candidate.consumed_page_input().is_none());
        let receipt = candidate.accept_with_retirement();
        assert!(receipt.render_revision().is_none());
        assert_eq!(session.app_service.pages().current().unwrap().id, new_page);
        assert_eq!(session.render_revision(), old_revision);
        assert_eq!(
            std::ptr::from_ref(session.skia_backend.renderer.last_frame().unwrap()),
            old_frame
        );
        assert_eq!(
            session.accepted_view_document.as_ref().unwrap().page_id,
            old_document
        );
        assert!(!session.has_current_skia_scene());
        assert!(session.last_frame_input(old_revision).is_none());
        assert!(session.pending_presentation.is_none());
        assert_eq!(
            session.skia_backend.renderer.peek().unwrap().render_scale(),
            2.0
        );
        drop(receipt);
    }

    #[test]
    fn invalid_target_fails_before_resize_or_lifetime_retirement() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::ExternalFrame, None);
        let revision = session.render_revision();
        let lifetime = session.input_lifetime_revision;
        let failure = match session.prepare_dev_logical_resize(viewport(), 0.0) {
            Ok(_) => panic!("invalid density accepted"),
            Err(failure) => failure,
        };
        assert!(failure.effects.messages.is_empty());
        assert_eq!(session.render_revision(), revision);
        assert_eq!(session.input_lifetime_revision, lifetime);
        assert_eq!(session.config.host.window_width, 2);
    }

    #[test]
    fn geometry_abort_preserves_independent_metadata_and_newer_geometry() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::ExternalFrame, None);
        let previous = OwnedWindowGeometry::capture(&session.config.host);
        session.mark_engine_host_environment_dirty().unwrap();
        session.config.host.window_width = 3;
        let undo = session.capture_logical_geometry_undo(previous);
        session.config.host.user_agent = "callback metadata".into();
        undo.restore(
            &mut session.config.host,
            &mut session.engine_host_environment,
        );
        assert_eq!(session.config.host.window_width, 2);
        assert_eq!(session.config.host.user_agent, "callback metadata");

        let previous = OwnedWindowGeometry::capture(&session.config.host);
        session.mark_engine_host_environment_dirty().unwrap();
        session.config.host.window_width = 3;
        let undo = session.capture_logical_geometry_undo(previous);
        session.mark_engine_host_environment_dirty().unwrap();
        session.config.host.window_width = 4;
        session.config.host.window_height = 5;
        undo.restore(
            &mut session.config.host,
            &mut session.engine_host_environment,
        );
        assert_eq!(session.config.host.window_width, 4);
        assert_eq!(session.config.host.window_height, 5);
        assert_eq!(session.config.host.user_agent, "callback metadata");
    }

    #[test]
    fn pre_hook_fence_rejects_away_and_back_and_lifecycle_round_trips() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::ExternalFrame, None);
        let source = LogicalResizeSource::capture(&mut session).unwrap();
        session.invalidate_browser_presentation();
        let fence = LogicalResizeFence::capture(&mut session, source).unwrap();
        fence.validate(&mut session).unwrap();
        session.invalidate_browser_presentation();
        session.invalidate_browser_presentation();
        assert_eq!(
            fence.validate(&mut session).unwrap_err().code,
            BridgeErrorCode::Cancelled
        );

        let source = LogicalResizeSource::capture(&mut session).unwrap();
        let fence = LogicalResizeFence::capture(&mut session, source).unwrap();
        session
            .app_service
            .dispatch_lifecycle(LifecycleEvent::Hide)
            .unwrap();
        session
            .app_service
            .dispatch_lifecycle(LifecycleEvent::Show)
            .unwrap();
        assert_eq!(
            fence.validate(&mut session).unwrap_err().code,
            BridgeErrorCode::Cancelled
        );
    }

    #[test]
    fn raster_candidate_has_real_pixels_before_acceptance() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::Raster, None);
        let revision = session.render_revision();
        let candidate = session.prepare_dev_logical_resize(viewport(), 1.0).unwrap();
        let snapshot = candidate
            .picture()
            .unwrap()
            .snapshot()
            .expect("paint/readback completed");
        assert_eq!((snapshot.width, snapshot.height), (3, 2));
        assert_eq!(candidate.picture().unwrap().render_revision(), revision + 1);
        drop(candidate);
        assert_eq!(session.render_revision(), revision);
    }

    #[cfg(any(
        feature = "skia-gpu-gles",
        all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        )
    ))]
    #[test]
    fn native_gpu_logical_candidate_never_creates_cpu_snapshot() {
        let mut session = fixture(EngineKind::Quickjs, PageRenderMode::NativeGpu, None);
        let candidate = session.prepare_dev_logical_resize(viewport(), 2.0).unwrap();
        assert!(candidate.picture().unwrap().snapshot().is_none());
        assert_eq!(
            candidate.picture().unwrap().page_render_mode(),
            PageRenderMode::NativeGpu
        );
        let receipt = candidate.accept_with_retirement();
        assert!(session.skia_backend.renderer.snapshot_ref().is_none());
        assert!(session.pending_presentation.is_some());
        drop(receipt);
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn native_abort_preserves_hooks_and_repairs_next_raw_entry(engine: EngineKind) {
        let source = r#"
            globalThis.resizeTrace = [];
            globalThis.readResize = function() {
                return { trace: resizeTrace.slice(), width: wx.getWindowInfo().windowWidth,
                    stored: wx.getStorageSync('resize-count') };
            };
            App({});
            Page({ data: {count: 0}, onResize: function() {
                this.setData({count: this.data.count + 1});
                resizeTrace.push(wx.getWindowInfo().windowWidth);
                wx.setStorageSync('resize-count', this.data.count);
                Promise.resolve().then(function() { resizeTrace.push('promise'); });
            }});
        "#;
        let mut session = fixture(engine, PageRenderMode::ExternalFrame, Some(source));
        let revision = session.render_revision();
        let mut candidate = session.prepare_dev_logical_resize(viewport(), 1.0).unwrap();
        let consumed = candidate.consumed_page_input().unwrap().clone();
        let effects = candidate.take_effects();
        assert_eq!(resize_count(&effects), 1);
        drop(candidate);
        assert_eq!(session.render_revision(), revision);
        assert_eq!(
            session.app_service.pages().current().unwrap().data["count"],
            1
        );
        assert_eq!(consumed.template_revision, session.view.template_revision);
        let observed = session
            .call_engine(
                CallTarget::Global {
                    name: "readResize".into(),
                },
                vec![],
            )
            .unwrap();
        assert_eq!(observed[0]["width"], 2);
        assert_eq!(observed[0]["stored"], 1);
        assert_eq!(observed[0]["trace"], json!([3, "promise"]));
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn native_resize_navigation_away_and_back_rejects_old_candidate(engine: EngineKind) {
        let source = r#"
            globalThis.resizeNavigation = [];
            globalThis.resizeCalls = 0;
            globalThis.readNavigation = function() {
                return { trace: resizeNavigation.slice(), calls: resizeCalls,
                    width: wx.getWindowInfo().windowWidth,
                    stored: wx.getStorageSync('resize-once') };
            };
            App({});
            Page({ data: {count: 0}, onResize: function() {
                resizeCalls++;
                this.setData({count: resizeCalls});
                wx.setStorageSync('resize-once', resizeCalls);
                resizeNavigation.push('resize');
                wx.navigateTo({url:'/pages/index/index', success:function() {
                    resizeNavigation.push('away');
                    wx.navigateBack({delta:1, success:function() {
                        resizeNavigation.push('back');
                    }});
                }});
            }});
        "#;
        let mut session = fixture(engine, PageRenderMode::ExternalFrame, Some(source));
        let revision = session.render_revision();
        let frame = std::ptr::from_ref(session.skia_backend.renderer.last_frame().unwrap());
        let page = session.app_service.pages().current().unwrap().id;
        let template_revision = session.view.template_revision;
        let lifetime = session.input_lifetime_revision.unwrap();
        let failure = match session.prepare_dev_logical_resize(viewport(), 1.0) {
            Ok(_) => panic!("navigation round-trip accepted the retired source candidate"),
            Err(failure) => failure,
        };
        assert_eq!(failure.error.code, BridgeErrorCode::Cancelled);
        assert_eq!(resize_count(&failure.effects), 1);
        assert_eq!(session.app_service.pages().len(), 1);
        assert_eq!(session.app_service.pages().current().unwrap().id, page);
        assert!(session.input_lifetime_revision.unwrap() >= lifetime + 3);
        assert_eq!(
            session.app_service.pages().current().unwrap().data["count"],
            1
        );
        assert!(session.view.template_revision > template_revision);
        assert_eq!(session.render_revision(), revision);
        assert_eq!(
            std::ptr::from_ref(session.skia_backend.renderer.last_frame().unwrap()),
            frame
        );
        assert_eq!(session.config.host.window_width, 2);
        assert_eq!(session.config.host.window_height, 1);
        assert!(session.execution_fault().is_none());
        let observed = session
            .call_engine(
                CallTarget::Global {
                    name: "readNavigation".into(),
                },
                vec![],
            )
            .unwrap();
        assert_eq!(
            observed[0],
            json!({
                "trace":["resize","away","back"], "calls":1, "width":2, "stored":1,
            })
        );
        // Data changed during the failed attempt, so this ordinary render is
        // genuinely dirty. It must not replay the resize hook or its effects.
        let rendered = session.dispatch(request(
            op::RENDER_COMMIT,
            json!({
                "templateId":"template:pages/index/index.wxml", "useSessionResources":true,
                "viewport":{"x":0,"y":0,"width":2,"height":1},
            }),
        ));
        assert_eq!(rendered.messages[0].payload["ok"], true, "{rendered:?}");
        assert_eq!(session.render_revision(), revision + 1);
        let after = session
            .call_engine(
                CallTarget::Global {
                    name: "readNavigation".into(),
                },
                vec![],
            )
            .unwrap();
        assert_eq!(after, observed);
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn native_window_listener_navigation_rejects_old_candidate(engine: EngineKind) {
        let source = r#"
            globalThis.resizeNavigation = [];
            globalThis.resizeCalls = 0;
            globalThis.eventWidth = null;
            globalThis.readNavigation = function() {
                return { trace: resizeNavigation.slice(), calls: resizeCalls, eventWidth: eventWidth,
                    width: wx.getWindowInfo().windowWidth,
                    stored: wx.getStorageSync('resize-once') };
            };
            App({});
            Page({ data: {count: 0} });
            wx.onWindowResize(function(event) {
                eventWidth = event.size.windowWidth;
                resizeCalls++;
                getCurrentPages()[0].setData({count: resizeCalls});
                wx.setStorageSync('resize-once', resizeCalls);
                resizeNavigation.push('resize');
                wx.navigateTo({url:'/pages/index/index', success:function() {
                    resizeNavigation.push('away');
                    wx.navigateBack({delta:1, success:function() {
                        resizeNavigation.push('back');
                    }});
                }});
            });
        "#;
        let mut session = fixture_with_template_capabilities(
            engine,
            PageRenderMode::ExternalFrame,
            Some(source),
            true,
            "<view id=\"target\" style=\"width:2px;height:1px\">{{count}}</view>",
            &["wx.onWindowResize", "wx.offWindowResize"],
        );
        let revision = session.render_revision();
        let frame = std::ptr::from_ref(session.skia_backend.renderer.last_frame().unwrap());
        let page = session.app_service.pages().current().unwrap().id;
        let template_revision = session.view.template_revision;
        let lifetime = session.input_lifetime_revision.unwrap();
        let failure = match session.prepare_dev_logical_resize(viewport(), 1.0) {
            Ok(_) => panic!("navigation round-trip accepted the retired source candidate"),
            Err(failure) => failure,
        };
        assert_eq!(failure.error.code, BridgeErrorCode::Cancelled);
        assert_eq!(resize_count(&failure.effects), 1);
        assert_eq!(session.app_service.pages().len(), 1);
        assert_eq!(session.app_service.pages().current().unwrap().id, page);
        assert!(session.input_lifetime_revision.unwrap() >= lifetime + 3);
        assert_eq!(
            session.app_service.pages().current().unwrap().data["count"],
            1
        );
        assert!(session.view.template_revision > template_revision);
        assert_eq!(session.render_revision(), revision);
        assert_eq!(
            std::ptr::from_ref(session.skia_backend.renderer.last_frame().unwrap()),
            frame
        );
        assert_eq!(session.config.host.window_width, 2);
        assert_eq!(session.config.host.window_height, 1);
        assert!(session.execution_fault().is_none());
        let observed = session
            .call_engine(
                CallTarget::Global {
                    name: "readNavigation".into(),
                },
                vec![],
            )
            .unwrap();
        assert_eq!(
            observed[0],
            json!({
                "trace":["resize","away","back"], "calls":1, "eventWidth":3, "width":2, "stored":1,
            })
        );
        // Data changed during the failed attempt, so this ordinary render is
        // genuinely dirty. It must not replay the window listener or its effects.
        let rendered = session.dispatch(request(
            op::RENDER_COMMIT,
            json!({
                "templateId":"template:pages/index/index.wxml", "useSessionResources":true,
                "viewport":{"x":0,"y":0,"width":2,"height":1},
            }),
        ));
        assert_eq!(rendered.messages[0].payload["ok"], true, "{rendered:?}");
        assert_eq!(session.render_revision(), revision + 1);
        let after = session
            .call_engine(
                CallTarget::Global {
                    name: "readNavigation".into(),
                },
                vec![],
            )
            .unwrap();
        assert_eq!(after, observed);
    }

    #[cfg(feature = "quickjs-native")]
    #[test]
    fn quickjs_window_listener_navigation_round_trip_never_republishes_old_source() {
        native_window_listener_navigation_rejects_old_candidate(EngineKind::Quickjs);
    }

    #[cfg(feature = "v8-native")]
    #[test]
    fn v8_window_listener_navigation_round_trip_never_republishes_old_source() {
        native_window_listener_navigation_rejects_old_candidate(EngineKind::V8);
    }

    #[cfg(feature = "quickjs-native")]
    #[test]
    fn quickjs_resize_hook_navigation_round_trip_never_republishes_old_source() {
        native_resize_navigation_away_and_back_rejects_old_candidate(EngineKind::Quickjs);
    }

    #[cfg(feature = "v8-native")]
    #[test]
    fn v8_resize_hook_navigation_round_trip_never_republishes_old_source() {
        native_resize_navigation_away_and_back_rejects_old_candidate(EngineKind::V8);
    }

    #[cfg(feature = "quickjs-native")]
    #[test]
    fn quickjs_abort_keeps_one_resize_and_repairs_raw_mirror() {
        native_abort_preserves_hooks_and_repairs_next_raw_entry(EngineKind::Quickjs);
    }

    #[cfg(feature = "v8-native")]
    #[test]
    fn v8_abort_keeps_one_resize_and_repairs_raw_mirror() {
        native_abort_preserves_hooks_and_repairs_next_raw_entry(EngineKind::V8);
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn native_c2_budget_failure_keeps_hooks_pixels_and_recovery(engine: EngineKind) {
        let source = r#"
            globalThis.resizeTrace = [];
            globalThis.readResize = function() {
                return { trace: resizeTrace.slice(), width: wx.getWindowInfo().windowWidth,
                    stored: wx.getStorageSync('resize-count') };
            };
            App({});
            Page({ data: { count: 0, deep: false }, onResize: function() {
                var count = this.data.count + 1;
                this.setData({ count: count, deep: count === 1 });
                wx.setStorageSync('resize-count', count);
                resizeTrace.push(wx.getWindowInfo().windowWidth);
                Promise.resolve().then(function() { resizeTrace.push('promise'); });
            }});
        "#;
        // The initial accepted page omits the deep subtree. The real first
        // resize hook reveals 33 simultaneous opacity groups, exceeding the
        // renderer's 32-layer contract after View/layout and before acceptance.
        // This uses tiny real pixels and no fault-injection or allocator hook.
        let mut template = String::from(
            r#"<view id="target" style="width:2px;height:1px">{{count}}<view wx:if="{{deep}}">"#,
        );
        for _ in 0..33 {
            template.push_str(r#"<view style="opacity:0.5;width:1px;height:1px">"#);
        }
        template.push_str("<view />");
        for _ in 0..33 {
            template.push_str("</view>");
        }
        template.push_str("</view></view>");
        let mut session = fixture_with_template(
            engine,
            PageRenderMode::Raster,
            Some(source),
            true,
            &template,
        );
        let (revision, frame_id, frame_pointer, pixel_pointer, pixels) = {
            let observed = session.accepted_page_observation().unwrap();
            let snapshot = observed.snapshot.unwrap();
            (
                observed.render_revision,
                observed.frame.frame_id,
                std::ptr::from_ref(observed.frame),
                snapshot.pixels.as_ptr(),
                snapshot.pixels.clone(),
            )
        };
        let input_lifetime = session.input_lifetime_revision;
        let failure = match session.prepare_dev_logical_resize(viewport(), 1.0) {
            Ok(_) => panic!("33 opacity groups unexpectedly accepted a resize candidate"),
            Err(failure) => failure,
        };
        assert_eq!(failure.error.code, BridgeErrorCode::Render);
        assert!(
            failure.error.message.contains(
                &container_render_skia::RenderError::CompositingBudgetExceeded.to_string()
            ),
            "failure did not originate in the renderer's real layer budget: {failure:?}"
        );
        assert_eq!(resize_count(&failure.effects), 1);
        assert!(
            failure.effects.messages.iter().any(|message| {
                message.payload["effects"]
                    .as_array()
                    .is_some_and(|batches| {
                        batches.iter().any(|batch| {
                            batch["events"].as_array().is_some_and(|events| {
                                events
                                    .iter()
                                    .any(|event| event["type"] == "storage.patch.batch")
                            })
                        })
                    })
            }),
            "consumed storage effect was lost after C2 rejection: {:?}",
            failure.effects
        );
        assert_eq!(
            session.app_service.pages().current().unwrap().data["count"],
            1
        );
        assert_eq!(
            session.app_service.pages().current().unwrap().data["deep"],
            true
        );
        assert_eq!(
            session.app_service.storage().get("resize-count"),
            Some(&json!(1))
        );
        assert_eq!(session.render_revision(), revision);
        let observed = session.accepted_page_observation().unwrap();
        assert_eq!(observed.frame.frame_id, frame_id);
        assert_eq!(std::ptr::from_ref(observed.frame), frame_pointer);
        let snapshot = observed.snapshot.unwrap();
        assert_eq!(snapshot.pixels.as_ptr(), pixel_pointer);
        assert_eq!(snapshot.pixels, pixels);
        assert_eq!(session.config.host.window_width, 2);
        assert_eq!(session.config.host.window_height, 1);
        // Legacy Raster readiness is intentionally permissive; inspect the
        // actual retired input and observer authority instead of that policy.
        assert_ne!(session.input_lifetime_revision, input_lifetime);
        assert!(session.presented_revision.is_none());
        assert!(session.pending_presentation.is_none());
        assert!(!session.observer_frame_valid);
        assert!(session.execution_fault().is_none());
        let observed = session
            .call_engine(
                CallTarget::Global {
                    name: "readResize".into(),
                },
                vec![],
            )
            .unwrap();
        assert_eq!(observed[0]["width"], 2);
        assert_eq!(observed[0]["stored"], 1);
        assert_eq!(observed[0]["trace"], json!([3, "promise"]));

        // The second real hook sees the retained count and removes the deep
        // subtree. It runs once for this retry, not a compensating reverse hook.
        let mut receipt = session
            .prepare_dev_logical_resize(viewport(), 1.0)
            .unwrap()
            .accept_with_retirement();
        let next_revision = receipt.render_revision().unwrap();
        assert_eq!(next_revision, revision + 1);
        assert_eq!(resize_count(&receipt.take_effects()), 1);
        drop(receipt);
        assert_eq!(
            session.app_service.pages().current().unwrap().data["count"],
            2
        );
        assert_eq!(
            session.app_service.pages().current().unwrap().data["deep"],
            false
        );
        assert_eq!(
            session.app_service.storage().get("resize-count"),
            Some(&json!(2))
        );
        let observed = session.accepted_page_observation().unwrap();
        let snapshot = observed.snapshot.unwrap();
        assert_eq!((snapshot.width, snapshot.height), (3, 2));
        assert_eq!(session.config.host.window_width, 3);
        assert_eq!(session.config.host.window_height, 2);
        session.acknowledge_presentation(next_revision).unwrap();
        assert_eq!(session.presented_revision, Some(next_revision));
        assert!(session.pending_presentation.is_none());
        assert!(session.observer_frame_valid);
    }

    #[cfg(feature = "quickjs-native")]
    #[test]
    fn quickjs_c2_compositing_rejection_keeps_resize_effects_pixels_and_recovery() {
        native_c2_budget_failure_keeps_hooks_pixels_and_recovery(EngineKind::Quickjs);
    }

    #[cfg(feature = "v8-native")]
    #[test]
    fn v8_c2_compositing_rejection_keeps_resize_effects_pixels_and_recovery() {
        native_c2_budget_failure_keeps_hooks_pixels_and_recovery(EngineKind::V8);
    }

#[path = "tests/dev_raster_factory.rs"]
mod dev_raster_factory;
    use super::*;
    use container_core::{DataPatch, DataPatchBatch, PageId, TimerKind};
    use container_ir::{
        parse_wxml, parse_wxss, AppInfo, CapabilitySupport, CompilerInfo, Integrity, Module,
        ModuleFormat, ModuleScope, Route, RouteKind, Style, StyleScope, Template,
    };
    use container_render_skia::Renderer;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn simulator_view_policy_defaults_match_runtime() {
        let config = SimulatorConfig::default();
        assert_eq!(config.view_execution.batch_timeout_ms, 50);
        assert_eq!(
            default_session_config(&config).view_execution,
            container_runtime::ViewExecutionPolicy::default()
        );
    }

    static TEST_PACK_ID: AtomicU64 = AtomicU64::new(0);

    fn test_pack() -> (PathBuf, String) {
        let nonce = TEST_PACK_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "weapp-simulator-test-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("blobs/sha256")).unwrap();
        let mut manifest = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "sim-test".into(),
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
        let bytes = serde_json::to_vec(&manifest).unwrap();
        fs::write(root.join("manifest.json"), bytes).unwrap();
        manifest.refresh_integrity().unwrap();
        let path = root.join("manifest.json");
        fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        (root, manifest.integrity.root)
    }

    #[cfg(feature = "quickjs-native")]
    fn game_pack() -> PathBuf {
        let nonce = TEST_PACK_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "weapp-simulator-game-test-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("blobs/sha256")).unwrap();
        let game_json = r#"{"deviceOrientation":"portrait"}"#;
        let game_js = r#"
const canvas = wx.createCanvas();
const context = canvas.getContext('2d');
let touches = 0;
function paint(color) {
  context.clearRect(0, 0, 375, 667);
  context.fillStyle = color;
  context.fillRect(0, 0, 2, 2);
  context.fillText(0, 10, 30);
}
requestAnimationFrame(function() { paint('#ff0000'); });
wx.onTouchStart(function(event) {
  touches += event.touches.length;
  paint('#0000ff');
});
exports.state = function() { return {touches}; };
"#;
        let game_json_hash = hex_digest(game_json.as_bytes());
        let game_js_hash = hex_digest(game_js.as_bytes());
        fs::write(root.join("blobs/sha256").join(&game_json_hash), game_json).unwrap();
        fs::write(root.join("blobs/sha256").join(&game_js_hash), game_js).unwrap();
        let mut manifest = ContainerManifestV1 {
            schema_version: container_ir::GAME_MANIFEST_SCHEMA_VERSION,
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "sim-game-test".into(),
                platform: "weapp".into(),
            },
            app: AppInfo {
                app_json: "game.json".into(),
                entry_module: "game.js".into(),
            },
            modules: vec![
                Module {
                    id: "module:game.json".into(),
                    sha256: game_json_hash,
                    format: ModuleFormat::Json,
                    scope: ModuleScope::App,
                    dependencies: Vec::new(),
                },
                Module {
                    id: "module:game.js".into(),
                    sha256: game_js_hash,
                    format: ModuleFormat::Commonjs,
                    scope: ModuleScope::App,
                    dependencies: Vec::new(),
                },
            ],
            integrity: Integrity {
                algorithm: "sha256".into(),
                root: String::new(),
            },
            ..Default::default()
        };
        for name in [
            "wx.createCanvas",
            "wx.createCanvasContext",
            "wx.canvas.draw",
            "wx.getWindowInfo",
            "requestAnimationFrame",
            "cancelAnimationFrame",
            "wx.onTouchStart",
            "wx.offTouchStart",
        ] {
            manifest
                .capabilities
                .insert(name.into(), CapabilitySupport::Full);
        }
        manifest.refresh_integrity().unwrap();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        root
    }

    fn render_pack(path: &Path, route: &str, wxml_source: &str, wxss_source: &str) {
        fs::create_dir_all(path.join("blobs/sha256")).unwrap();
        let wxml = parse_wxml(wxml_source).unwrap().canonical_json().unwrap();
        let wxss = parse_wxss(wxss_source).unwrap().canonical_json().unwrap();
        let wxml_hash = hex_digest(&wxml);
        let wxss_hash = hex_digest(&wxss);
        fs::write(path.join("blobs/sha256").join(&wxml_hash), &wxml).unwrap();
        fs::write(path.join("blobs/sha256").join(&wxss_hash), &wxss).unwrap();
        let mut manifest = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "sim-test".into(),
                platform: "weapp".into(),
            },
            app: AppInfo {
                app_json: "app.json".into(),
                entry_module: "app.js".into(),
            },
            routes: vec![Route {
                id: format!("route:{route}"),
                path: route.into(),
                kind: RouteKind::Page,
                config: None,
                entry_module: "page.js".into(),
            }],
            templates: vec![Template {
                id: format!("template:{route}.wxml"),
                wxml_ast: format!("sha256:{wxml_hash}"),
                bindings: vec!["title".into()],
                wxs_modules: Default::default(),
            }],
            styles: vec![Style {
                id: format!("style:{route}.wxss"),
                wxss_ir: format!("sha256:{wxss_hash}"),
                scope: StyleScope::Page,
            }],
            integrity: Integrity {
                algorithm: "sha256".into(),
                root: String::new(),
            },
            ..Default::default()
        };
        manifest.refresh_integrity().unwrap();
        fs::write(
            path.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn install_app_modules(path: &Path, app_source: &str, page_source: &str) {
        let mut manifest: ContainerManifestV1 =
            serde_json::from_slice(&fs::read(path.join("manifest.json")).unwrap()).unwrap();
        manifest.app.entry_module = "module:app.js".into();
        manifest.routes[0].entry_module = "module:page.js".into();
        manifest
            .modules
            .retain(|module| module.id != "module:app.js" && module.id != "module:page.js");
        for (id, scope, source) in [
            ("module:app.js", container_ir::ModuleScope::App, app_source),
            (
                "module:page.js",
                container_ir::ModuleScope::Page,
                page_source,
            ),
        ] {
            let hash = hex_digest(source.as_bytes());
            fs::write(path.join("blobs/sha256").join(&hash), source).unwrap();
            manifest.modules.push(container_ir::Module {
                id: id.into(),
                sha256: hash,
                format: container_ir::ModuleFormat::Commonjs,
                scope,
                dependencies: Vec::new(),
            });
        }
        manifest.refresh_integrity().unwrap();
        fs::write(
            path.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn assert_coordinate_taps_invoke_wxml_handler_once_and_repaint(engine: EngineKind) {
        let (root, _) = test_pack();
        render_pack(
            &root,
            "pages/index/index",
            r#"<view id="increment" bindtap="onTap"><text id="counter">count{{count}}</text></view>"#,
            "view { width: 200px; height: 80px; background-color: #ffffff; } text { color: #123456; font-size: 24px; line-height: 32px; }",
        );
        install_app_modules(
            &root,
            "App({});",
            "Page({data:{count:0},onTap(){this.setData({count:this.data.count+1});}});",
        );
        let mut simulator = Simulator::from_pack_dir(
            &root,
            SimulatorConfig {
                engine,
                viewport: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 80.0,
                },
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        simulator.run().unwrap();

        let frame_text = |simulator: &Simulator| {
            serde_json::to_string(
                simulator
                    .host()
                    .session()
                    .unwrap()
                    .renderer()
                    .last_frame()
                    .unwrap(),
            )
            .unwrap()
        };
        assert!(frame_text(&simulator).contains("count0"));
        let initial_snapshot = simulator.host().render_snapshot().unwrap();
        #[cfg(feature = "skia-raster")]
        assert!(
            initial_snapshot.pixels.chunks(4).any(|pixel| {
                pixel[3] > 0 && pixel[0] < 200 && pixel[1] < 200 && pixel[2] < 200
            }),
            "Skia must rasterize the counter text, not only its white background"
        );
        let mut previous_snapshot = initial_snapshot;

        for expected_count in [1, 2] {
            // Read coordinates from the committed frame, exactly as a host
            // surface does. The bridge receives no target or handler hints:
            // WXML bindings alone must select and invoke Page.onTap.
            let bounds = simulator
                .host()
                .session()
                .unwrap()
                .renderer()
                .last_frame()
                .unwrap()
                .query("#increment", false)
                .unwrap()[0]
                .bounds;
            assert!(bounds.width > 0.0 && bounds.height > 0.0);
            let event = simulator
                .dispatch_request(
                    op::EVENT_BATCH,
                    json!({"events":[{
                        "type":"tap",
                        "x":bounds.x + bounds.width / 2.0,
                        "y":bounds.y + bounds.height / 2.0,
                        "bubbles":true
                    }]}),
                )
                .unwrap();
            assert_eq!(event.messages[0].payload["ok"], true);
            simulator.pump(u64::MAX).unwrap();
            assert_eq!(
                simulator
                    .host()
                    .session()
                    .unwrap()
                    .app_service()
                    .pages()
                    .current()
                    .unwrap()
                    .data["count"],
                expected_count,
                "a coordinate tap must invoke the WXML handler exactly once"
            );
            assert!(frame_text(&simulator).contains(&format!("count{expected_count}")));
            let snapshot = simulator.host().render_snapshot().unwrap();
            assert!(snapshot.frame_id > previous_snapshot.frame_id);
            #[cfg(feature = "skia-raster")]
            assert_ne!(
                snapshot.pixels, previous_snapshot.pixels,
                "changing only counter text must change rasterized pixels"
            );
            previous_snapshot = snapshot;
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(feature = "quickjs-native")]
    fn quickjs_coordinate_taps_invoke_wxml_handler_once_and_repaint() {
        assert_coordinate_taps_invoke_wxml_handler_once_and_repaint(EngineKind::Quickjs);
    }

    #[test]
    #[cfg(feature = "v8-native")]
    fn v8_coordinate_taps_invoke_wxml_handler_once_and_repaint() {
        assert_coordinate_taps_invoke_wxml_handler_once_and_repaint(EngineKind::V8);
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn assert_internal_startup_errors_are_drained_once_and_replaced_on_recovery(
        engine: EngineKind,
    ) {
        let (root, _) = test_pack();
        render_pack(
            &root,
            "pages/index/index",
            r#"<view id="tap" bindtap="onTap">{{count}}</view>"#,
            "view { width: 100px; height: 100px; }",
        );
        install_app_modules(
            &root,
            "App({});",
            "Page({data:{count:0},observers:{count(){throw new Error('observer failed')}},onLoad(){this.setData({count:1})},onTap(){this.setData({count:2})}});",
        );
        let mut simulator = Simulator::from_pack_dir(
            &root,
            SimulatorConfig {
                engine,
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        simulator.run().unwrap();
        let startup = simulator.take_dev_errors();
        assert!(!startup.messages.is_empty());
        assert!(startup
            .messages
            .iter()
            .all(|message| message.op == op::ERROR));
        assert!(serde_json::to_string(&startup)
            .unwrap()
            .contains("observer failed"));
        assert!(simulator.take_dev_errors().messages.is_empty());

        // Input failures already return to the surface through their batch;
        // collecting them again would duplicate the overlay/history entry.
        let input = simulator
            .dispatch_request(
                op::EVENT_BATCH,
                json!({"events":[{"type":"tap","x":10,"y":10,"bubbles":true}]}),
            )
            .unwrap();
        assert!(input.messages.iter().any(|message| message.op == op::ERROR));
        assert!(simulator.take_dev_errors().messages.is_empty());

        // Leave a new startup error pending, then verify a healthy restart
        // replaces it instead of publishing an error from an old session.
        install_app_modules(
            &root,
            "App({});",
            "Page({data:{count:0},observers:{count(){throw new Error('new startup failed')}},onLoad(){this.setData({count:3})}});",
        );
        assert_eq!(
            simulator.apply_dev_pack(&root).unwrap().0,
            DevReloadKind::Restart
        );
        assert!(!simulator.dev_errors.is_empty());
        install_app_modules(&root, "App({});", "Page({data:{count:4}});");
        assert_eq!(
            simulator.apply_dev_pack(&root).unwrap().0,
            DevReloadKind::Restart
        );
        assert!(simulator.take_dev_errors().messages.is_empty());
        let session = simulator.session_id().to_owned();

        // A failed candidate may itself have generated an error before the
        // fatal hook. None of its diagnostics belong to the accepted session.
        install_app_modules(
            &root,
            "App({onLaunch(){throw new Error('candidate rejected')}});",
            "Page({data:{count:5}});",
        );
        assert!(simulator.apply_dev_pack(&root).is_err());
        assert_eq!(simulator.session_id(), session);
        assert!(simulator.take_dev_errors().messages.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(feature = "quickjs-native")]
    fn quickjs_internal_startup_errors_are_drained_once_and_replaced_on_recovery() {
        assert_internal_startup_errors_are_drained_once_and_replaced_on_recovery(
            EngineKind::Quickjs,
        );
    }

    #[test]
    #[cfg(feature = "v8-native")]
    fn v8_internal_startup_errors_are_drained_once_and_replaced_on_recovery() {
        assert_internal_startup_errors_are_drained_once_and_replaced_on_recovery(EngineKind::V8);
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn assert_in_place_reload_uses_live_data_without_replaying_startup(engine: EngineKind) {
        let (old_root, _) = test_pack();
        let (new_root, _) = test_pack();
        render_pack(
            &old_root,
            "pages/index/index",
            "<text>{{title}}</text>",
            "text { color: #123456; }",
        );
        render_pack(
            &new_root,
            "pages/index/index",
            r#"<template name="live"><text>{{title}}</text></template><template is="{{which}}" data="{{ title: title }}"/>"#,
            "text { color: #abcdef; }",
        );
        for root in [&old_root, &new_root] {
            install_app_modules(
                root,
                "App({});",
                "Page({data:{which:'cold',title:'startup'},onLoad(){this.setData({title:'loaded'});}});",
            );
        }
        let mut simulator = Simulator::from_pack_dir(
            &old_root,
            SimulatorConfig {
                engine,
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        simulator.run().unwrap();
        assert_eq!(
            simulator
                .host()
                .session()
                .unwrap()
                .app_service()
                .pages()
                .current()
                .unwrap()
                .data["title"],
            "loaded"
        );
        simulator
            .dispatch_request(
                op::DATA_PATCH_BATCH,
                json!({"pageId":1,"patches":[
                    {"path":"which","op":"set","value":"live"},
                    {"path":"title","op":"set","value":"edited"}
                ]}),
            )
            .unwrap();
        simulator
            .host_mut()
            .session_mut()
            .unwrap()
            .app_service_mut()
            .schedule_timer(TimerKind::Timeout, 1000, 0, Some("retained".into()));
        let session_id = simulator.session_id().to_owned();
        let trace_len = simulator.trace.len();
        let lifecycle_sequence = simulator.host().lifecycle_sequence().unwrap();

        // A full candidate startup would select the absent "cold" template
        // and incorrectly reject this valid update. Only the live data can
        // resolve the newly introduced template invocation.
        let (kind, _) = simulator.apply_dev_pack(&new_root).unwrap();
        assert_eq!(kind, DevReloadKind::InPlace);
        assert_eq!(simulator.session_id(), session_id);
        assert_eq!(
            simulator.host().lifecycle_sequence().unwrap(),
            lifecycle_sequence
        );
        assert_eq!(
            simulator
                .host()
                .session()
                .unwrap()
                .app_service()
                .timers()
                .pending(),
            1
        );
        let trace = simulator.trace();
        let appended = &trace[trace_len..];
        assert_eq!(appended.len(), 2);
        assert_eq!(appended[0]["request"]["op"], "view.reload");
        assert_eq!(appended[0]["response"]["messages"], json!([]));
        assert_eq!(appended[1]["request"]["op"], op::RENDER_COMMIT);
        assert_eq!(
            appended[1]["request"]["payload"]["templateId"],
            "template:pages/index/index.wxml"
        );
        assert_eq!(
            appended[1]["response"]["messages"][0]["requestId"],
            appended[1]["request"]["requestId"]
        );
        assert_eq!(
            appended[1]["response"]["messages"][0]["op"],
            op::RENDER_COMMIT
        );
        assert_eq!(
            appended[1]["response"]["messages"][0]["payload"]["committed"],
            true
        );
        let frame = simulator
            .host()
            .session()
            .unwrap()
            .renderer()
            .last_frame()
            .unwrap();
        assert!(serde_json::to_string(frame).unwrap().contains("edited"));

        // Invalid render IR must fail in the isolated preview, before the
        // active manifest, pixels, or bridge history can change.
        let before_integrity = simulator.manifest.integrity.root.clone();
        let before_snapshot = simulator.host().render_snapshot().unwrap();
        let before_trace_len = simulator.trace.len();
        let mut invalid_manifest: ContainerManifestV1 =
            serde_json::from_slice(&fs::read(new_root.join("manifest.json")).unwrap()).unwrap();
        let invalid_template = parse_wxml(r#"<template is="missing"/>"#)
            .unwrap()
            .canonical_json()
            .unwrap();
        let invalid_hash = hex_digest(&invalid_template);
        fs::write(
            new_root.join("blobs/sha256").join(&invalid_hash),
            invalid_template,
        )
        .unwrap();
        invalid_manifest.templates[0].wxml_ast = format!("sha256:{invalid_hash}");
        invalid_manifest.refresh_integrity().unwrap();
        fs::write(
            new_root.join("manifest.json"),
            serde_json::to_vec(&invalid_manifest).unwrap(),
        )
        .unwrap();
        let error = simulator.apply_dev_pack(&new_root).unwrap_err();
        assert!(
            error.to_string().contains("template target not found"),
            "unexpected candidate error: {error}"
        );
        assert_eq!(simulator.manifest.integrity.root, before_integrity);
        assert_eq!(simulator.host().render_snapshot().unwrap(), before_snapshot);
        assert_eq!(simulator.trace.len(), before_trace_len);
        let _ = fs::remove_dir_all(old_root);
        let _ = fs::remove_dir_all(new_root);
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn assert_dev_render_preview_does_not_execute_modules_or_lifecycle(engine: EngineKind) {
        let (root, _) = test_pack();
        render_pack(
            &root,
            "pages/index/index",
            "<text>{{title}}</text>",
            "text { color: #123456; }",
        );
        install_app_modules(
            &root,
            "throw new Error('app module must not execute during render preview');",
            "throw new Error('page module must not execute during render preview');",
        );
        let mut candidate = Simulator::from_pack_dir(
            &root,
            SimulatorConfig {
                engine,
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        let live = Simulator::from_pack_dir(&root, candidate.config.clone()).unwrap();
        let payload = json!({
            "templateId": candidate.manifest.templates[0].id,
            "blobs": candidate.render_blobs_value(),
            "data": {"title": "live preview"},
            "viewport": candidate.config.viewport,
            "frameId": 1,
        });
        candidate
            .host_mut()
            .session_mut()
            .unwrap()
            .preview_dev_render(live.host().session().unwrap(), &payload)
            .unwrap();
        let session = candidate.host().session().unwrap();
        assert!(session.app_service().pages().is_empty());
        assert_eq!(session.app_service().timers().pending(), 0);
        assert_eq!(session.app_service().lifecycle().sequence(), 0);
        assert_eq!(candidate.trace.len(), 0);
        assert_eq!(live.trace.len(), 0);
        assert!(!session.initialized());
        assert!(
            serde_json::to_string(session.renderer().last_frame().unwrap())
                .unwrap()
                .contains("live preview")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(feature = "quickjs-native")]
    fn quickjs_in_place_reload_uses_live_data_without_replaying_startup() {
        assert_in_place_reload_uses_live_data_without_replaying_startup(EngineKind::Quickjs);
    }

    #[test]
    #[cfg(feature = "v8-native")]
    fn v8_in_place_reload_uses_live_data_without_replaying_startup() {
        assert_in_place_reload_uses_live_data_without_replaying_startup(EngineKind::V8);
    }

    #[test]
    #[cfg(feature = "quickjs-native")]
    fn quickjs_dev_render_preview_does_not_execute_modules_or_lifecycle() {
        assert_dev_render_preview_does_not_execute_modules_or_lifecycle(EngineKind::Quickjs);
    }

    #[test]
    #[cfg(feature = "v8-native")]
    fn v8_dev_render_preview_does_not_execute_modules_or_lifecycle() {
        assert_dev_render_preview_does_not_execute_modules_or_lifecycle(EngineKind::V8);
    }

    #[test]
    fn loads_pack_and_dispatches_app_init() {
        let (root, _) = test_pack();
        let mut simulator = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap();
        let output = simulator
            .dispatch(BridgeEnvelope::request(
                "simulator-1",
                "init",
                op::APP_INIT,
                json!({}),
            ))
            .unwrap();
        assert!(output
            .messages
            .iter()
            .any(|message| message.payload["ok"] == true));
        assert_eq!(simulator.trace().len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(feature = "quickjs-native")]
    fn game_pack_runs_without_page_route_and_paints_touch_frame() {
        let root = game_pack();
        let mut simulator = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap();
        let report = simulator.run().unwrap();
        assert_eq!(report.status, "passed");
        assert_eq!(report.route, None);
        assert_eq!(
            report.snapshot.as_ref().map(|snapshot| snapshot.width),
            Some(375)
        );
        assert_eq!(
            &simulator.host().canvas_snapshot("game").unwrap().pixels[..4],
            &[255, 0, 0, 255]
        );
        assert_eq!(
            simulator
                .host()
                .session()
                .unwrap()
                .pending_host_call_count(),
            0,
            "runtime-owned Canvas draw must not leave an asynchronous host call"
        );

        let touch = simulator
            .dispatch_request(
                op::GAME_TOUCH,
                json!({
                    "type": "touchstart",
                    "touches": [{"identifier": 1, "pageX": 1, "pageY": 1}],
                    "changedTouches": [{"identifier": 1, "pageX": 1, "pageY": 1}]
                }),
            )
            .unwrap();
        assert_eq!(touch.messages[0].payload["ok"], true);
        assert_eq!(touch.messages[0].payload["listeners"], 1);
        assert_eq!(
            &simulator.host().canvas_snapshot("game").unwrap().pixels[..4],
            &[0, 0, 255, 255]
        );
        assert_eq!(simulator.report("passed").route, None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn presentation_configuration_stays_lazy_until_the_normal_first_draw() {
        let (root, _) = test_pack();
        render_pack(
            &root,
            "pages/index/index",
            "<text>{{title}}</text>",
            "text { color: #123456; }",
        );
        let mut simulator = Simulator::from_pack_dir(
            &root,
            SimulatorConfig {
                page_render_mode: container_render_skia::PageRenderMode::ExternalFrame,
                render_scale: 2.0,
                initial_data: json!({"title":"initial"}),
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        let viewport = simulator.viewport();
        assert!(!simulator.has_current_skia_scene());
        assert!(simulator
            .host()
            .session()
            .unwrap()
            .renderer_if_initialized()
            .is_none());
        simulator.apply_presentation(viewport, 3.0).unwrap();
        assert_eq!(simulator.render_scale(), 3.0);
        assert!(simulator.apply_presentation(viewport, f64::NAN).is_err());
        assert_eq!(simulator.render_scale(), 3.0);
        assert!(simulator
            .host()
            .session()
            .unwrap()
            .renderer_if_initialized()
            .is_none());
        assert!(simulator.trace().is_empty());

        simulator.run().unwrap();
        assert!(simulator.has_current_skia_scene());
        let observation = simulator
            .host()
            .session()
            .unwrap()
            .accepted_page_observation()
            .unwrap();
        let frame = observation.frame.clone();
        assert_eq!(
            observation.target,
            RenderTargetSize::for_viewport(viewport, 3.0).unwrap()
        );
        let revision = observation.render_revision;
        // Simulator renders explicit page data, so a scene must not require a
        // consumed-input proof to support a density-only repaint.
        assert!(simulator
            .host()
            .session()
            .unwrap()
            .last_frame_input(revision)
            .is_none());
        let trace_len = simulator.trace().len();
        simulator.apply_presentation(viewport, 2.0).unwrap();
        let observation = simulator
            .host()
            .session()
            .unwrap()
            .accepted_page_observation()
            .unwrap();
        assert_eq!(observation.frame, &frame);
        assert_eq!(observation.render_revision, revision + 1);
        assert_eq!(
            observation.target,
            RenderTargetSize::for_viewport(viewport, 2.0).unwrap()
        );
        assert_eq!(simulator.trace().len(), trace_len);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn bounded_trace_limits_encoded_payloads_and_preserves_explicit_loss() {
        let mut history = TraceHistory::default();
        history.set_retention(TraceRetention::Bounded {
            max_records: 16,
            max_bytes: 8 * 1024,
        });
        let request = BridgeEnvelope::request(
            "bounded",
            "request",
            op::RENDER_COMMIT,
            json!({"blobs":{"sha256:fixture": vec![255_u8; 1000]}}),
        );
        let response = BridgeBatch::new(Vec::new());
        for _ in 0..2048 {
            history.push(&request, &response);
            let summary = history.summary();
            assert!(summary.retained_bytes <= 8 * 1024);
            assert!(summary.retained_records <= 16);
            assert_eq!(
                summary.total_records,
                summary.retained_records as u64 + summary.dropped_records
            );
        }
        let summary = history.summary();
        assert!(!summary.complete);
        assert_eq!(summary.total_records, 2048);
        assert_eq!(summary.last_sequence, Some(2048));
        assert_eq!(summary.diagnostic_code, Some("TRACE_HISTORY_TRUNCATED"));
        assert!(summary.dropped_bytes > 0);

        // An individual payload larger than the entire byte budget is counted
        // and omitted, without allocating its complete encoded representation
        // or erasing the previous usable history.
        let old_records = history.len();
        let old_bytes = history.bytes;
        let oversized = BridgeEnvelope::request(
            "bounded",
            "oversized",
            op::RENDER_COMMIT,
            json!({"pixels": vec![255_u8; 64 * 1024]}),
        );
        history.push(&oversized, &response);
        assert_eq!(history.len(), old_records);
        assert_eq!(history.bytes, old_bytes);
        assert_eq!(history.summary().total_records, 2049);
        assert!(history.summary().dropped_bytes > summary.dropped_bytes + 64 * 1024);

        // Raising retention cannot turn a partial capture into full evidence.
        history.set_retention(TraceRetention::Full);
        history.push(&request, &response);
        assert!(!history.summary().complete);
        assert_eq!(history.summary().last_sequence, Some(2050));
    }

    #[test]
    fn full_trace_serialization_is_exact_and_repeatable() {
        let request = BridgeEnvelope::request(
            "full",
            "input",
            op::RENDER_COMMIT,
            json!({"data":{"text":"中文","items":[1,2,3]},"blobs":{"fixture":[0,128,255]}}),
        );
        let response = BridgeBatch::new(vec![BridgeEnvelope::request(
            "full",
            "output",
            op::API_RESULT,
            json!({"ok":false,"error":{"code":"ERR_ENGINE","requestId":"input"}}),
        )]);
        let mut first = TraceHistory::default();
        let mut second = TraceHistory::default();
        for sequence in 1..=64 {
            first.push(&request, &response);
            second.push(&request, &response);
            let expected = serde_json::to_value(TraceRecord {
                sequence,
                request: request.clone(),
                response: response.clone(),
            })
            .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&first.records.back().unwrap().bytes).unwrap(),
                expected
            );
        }
        assert!(first.summary().complete);
        assert_eq!(first.len(), 64);
        assert_eq!(first.summary().dropped_records, 0);
        for (first, second) in first.records.iter().zip(second.records.iter()) {
            assert_eq!(first.bytes, second.bytes);
        }
    }

    #[test]
    fn trace_export_reports_truncation_without_changing_dispatch_results() {
        let (root, _) = test_pack();
        let mut simulator = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap();
        simulator.set_trace_retention(TraceRetention::Bounded {
            max_records: 2,
            max_bytes: 1,
        });
        let response = simulator.dispatch_request(op::APP_INIT, json!({})).unwrap();
        assert_eq!(response.messages[0].payload["ok"], true);
        assert!(simulator.trace().is_empty());
        let report = simulator.report("passed");
        assert!(!report.trace_summary.complete);
        assert!(report
            .notes
            .iter()
            .any(|note| note.contains("TRACE_HISTORY_TRUNCATED")));
        let path = root.join("trace.json");
        simulator.write_trace(&path).unwrap();
        let exported: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(exported["schemaVersion"], 1);
        assert_eq!(exported["records"], json!([]));
        assert_eq!(exported["traceSummary"]["complete"], false);
        assert_eq!(exported["traceSummary"]["totalRecords"], 1);
        assert_eq!(exported["traceSummary"]["droppedRecords"], 1);
        assert_eq!(
            exported["traceSummary"]["diagnosticCode"],
            "TRACE_HISTORY_TRUNCATED"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(feature = "quickjs-native")]
    fn development_history_stays_bounded_during_interaction_pump_and_restart() {
        let (root, _) = test_pack();
        render_pack(
            &root,
            "pages/index/index",
            "<view bindtap=\"increment\" />",
            "view { width: 8px; height: 8px; background-color: #123456; }",
        );
        install_app_modules(
            &root,
            "App({});",
            "Page({data:{count:0},increment(){this.setData({count:this.data.count+1});}});",
        );
        let mut simulator = Simulator::from_pack_dir(
            &root,
            SimulatorConfig {
                viewport: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 8.0,
                    height: 8.0,
                },
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        simulator.set_trace_retention(TraceRetention::Bounded {
            max_records: 12,
            max_bytes: 16 * 1024,
        });
        simulator.run().unwrap();
        for expected_count in 1..=256 {
            let response = simulator
                .dispatch_request(
                    op::EVENT_BATCH,
                    json!({"events":[{"type":"tap","x":4,"y":4,"bubbles":true}]}),
                )
                .unwrap();
            assert_eq!(response.messages[0].payload["ok"], true);
            simulator.pump(u64::MAX).unwrap();
            let summary = simulator.trace_summary();
            assert!(summary.retained_records <= 12);
            assert!(summary.retained_bytes <= 16 * 1024);
            assert_eq!(
                simulator
                    .host()
                    .session()
                    .unwrap()
                    .app_service()
                    .pages()
                    .current()
                    .unwrap()
                    .data["count"],
                expected_count
            );
        }
        let before_idle = simulator.trace_summary().total_records;
        for _ in 0..4096 {
            assert!(simulator.pump(u64::MAX).unwrap().messages.is_empty());
        }
        assert_eq!(simulator.trace_summary().total_records, before_idle);
        assert!(simulator.trace_summary().dropped_records > 0);

        // Restart history uses total sequence/request counters, never the
        // shrinking retained length. A candidate's own eviction remains
        // visible in the combined report.
        simulator.set_trace_retention(TraceRetention::Bounded {
            max_records: 3,
            max_bytes: 16 * 1024,
        });
        for generation in 1..=4 {
            install_app_modules(
                &root,
                "App({});",
                &format!("Page({{data:{{count:{generation}}}}});"),
            );
            let before = simulator.trace_summary().total_records;
            let (kind, report) = simulator.apply_dev_pack(&root).unwrap();
            assert_eq!(kind, DevReloadKind::Restart);
            assert_eq!(report.trace_summary.total_records, before + 4);
            assert_eq!(report.trace_summary.retained_records, 3);
            assert_eq!(report.trace_summary.last_sequence, Some(before + 4));
            assert!(!report.trace_summary.complete);
            let records = simulator.trace();
            let mut previous = 0;
            for record in records {
                let sequence = record["sequence"].as_u64().unwrap();
                assert!(sequence > previous);
                previous = sequence;
                assert_eq!(record["request"]["requestId"], format!("sim-{sequence}"));
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn assert_pump_runs_timer_callbacks_and_renders_only_changed_state(engine: EngineKind) {
        let (root, _) = test_pack();
        render_pack(
            &root,
            "pages/index/index",
            "<text>{{title}}</text>",
            "text { color: #123456; }",
        );
        let mut manifest: ContainerManifestV1 =
            serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap();
        manifest.app.entry_module = "module:app.js".into();
        manifest.routes[0].entry_module = "module:page.js".into();
        for (id, scope, source) in [
            ("module:app.js", container_ir::ModuleScope::App, "App({});"),
            ("module:page.js", container_ir::ModuleScope::Page,
                "Page({data:{title:'initial'},onLoad(){this.setData({title:'loaded'});setInterval(()=>this.setData({title:'timer-fired'}),50);}});"),
        ] {
            let hash = hex_digest(source.as_bytes());
            fs::write(root.join("blobs/sha256").join(&hash), source).unwrap();
            manifest.modules.push(container_ir::Module {
                id: id.into(), sha256: hash, format: container_ir::ModuleFormat::Commonjs,
                scope, dependencies: Vec::new(),
            });
        }
        manifest.refresh_integrity().unwrap();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let mut simulator = Simulator::from_pack_dir(
            &root,
            SimulatorConfig {
                engine,
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        simulator.run().unwrap();
        let frame_text = |simulator: &Simulator| {
            serde_json::to_string(
                simulator
                    .host()
                    .session()
                    .unwrap()
                    .renderer()
                    .last_frame()
                    .unwrap(),
            )
            .unwrap()
        };
        assert!(
            frame_text(&simulator).contains("loaded"),
            "first frame must include onLoad setData"
        );
        let previous_session = simulator.session_id().to_owned();
        let updated_style = parse_wxss("text { color: #abcdef; }")
            .unwrap()
            .canonical_json()
            .unwrap();
        let updated_style_hash = hex_digest(&updated_style);
        fs::write(
            root.join("blobs/sha256").join(&updated_style_hash),
            updated_style,
        )
        .unwrap();
        manifest.styles[0].wxss_ir = format!("sha256:{updated_style_hash}");
        manifest.refresh_integrity().unwrap();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert_eq!(
            simulator.apply_dev_pack(&root).unwrap().0,
            DevReloadKind::InPlace
        );
        assert_eq!(simulator.session_id(), previous_session);
        assert!(frame_text(&simulator).contains("loaded"));
        let initial_frame = simulator.host().render_snapshot().unwrap().frame_id;
        let fired = simulator.pump(u64::MAX).unwrap();
        assert!(!fired.messages.is_empty());
        assert!(frame_text(&simulator).contains("timer-fired"));
        assert!(simulator.host().render_snapshot().unwrap().frame_id > initial_frame);
        let settled_frame = simulator.host().render_snapshot().unwrap().frame_id;
        let settled_trace = simulator.trace().len();
        assert!(
            simulator.pump(u64::MAX).unwrap().messages.is_empty(),
            "idle pump must not publish empty timer wrappers"
        );
        assert_eq!(
            simulator.host().render_snapshot().unwrap().frame_id,
            settled_frame
        );
        assert_eq!(simulator.trace().len(), settled_trace);

        simulator.dispatch_request(op::DATA_PATCH_BATCH,
            json!({"pageId":1,"patches":[{"path":"title","op":"set","value":"bridge-updated"}]})).unwrap();
        let changed = simulator.pump(u64::MAX).unwrap();
        assert!(!changed.messages.is_empty());
        assert!(frame_text(&simulator).contains("bridge-updated"));

        let restarted_source = "Page({data:{title:'restarted'}});";
        let restarted_hash = hex_digest(restarted_source.as_bytes());
        fs::write(
            root.join("blobs/sha256").join(&restarted_hash),
            restarted_source,
        )
        .unwrap();
        manifest.modules[1].sha256 = restarted_hash;
        manifest.refresh_integrity().unwrap();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert_eq!(
            simulator.apply_dev_pack(&root).unwrap().0,
            DevReloadKind::Restart
        );
        assert_ne!(simulator.session_id(), previous_session);
        assert!(frame_text(&simulator).contains("restarted"));
        assert!(
            simulator.pump(u64::MAX).unwrap().messages.is_empty(),
            "restart must drop the previous engine's repeating timer"
        );

        simulator
            .host_mut()
            .session_mut()
            .unwrap()
            .app_service_mut()
            .schedule_timer(TimerKind::Timeout, 0, 0, None);
        simulator
            .dispatch_request(op::APP_LIFECYCLE, json!({"event":"unload"}))
            .unwrap();
        let trace_after_unload = simulator.trace().len();
        assert!(simulator.pump(u64::MAX).unwrap().messages.is_empty());
        assert_eq!(simulator.trace().len(), trace_after_unload);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(feature = "quickjs-native")]
    fn quickjs_pump_runs_timer_callbacks_and_renders_only_changed_state() {
        assert_pump_runs_timer_callbacks_and_renders_only_changed_state(EngineKind::Quickjs);
    }

    #[test]
    #[cfg(feature = "v8-native")]
    fn v8_pump_runs_timer_callbacks_and_renders_only_changed_state() {
        assert_pump_runs_timer_callbacks_and_renders_only_changed_state(EngineKind::V8);
    }

    #[test]
    fn rejects_bad_blob_digest() {
        let (root, _) = test_pack();
        let digest = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        fs::write(root.join("blobs/sha256").join(digest), b"wrong").unwrap();
        let error = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap_err();
        assert!(matches!(error, SimulatorError::BlobDigest { .. }));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn explicit_engines_match_the_compiled_native_provider() {
        let (root, _) = test_pack();
        for engine in [EngineKind::Quickjs, EngineKind::V8] {
            let result = Simulator::from_pack_dir(
                &root,
                SimulatorConfig {
                    engine,
                    ..SimulatorConfig::default()
                },
            );
            // Cargo can unify the runtime's native feature through another
            // workspace package even when the simulator feature is not selected.
            // Verify the actual provider boundary in both configurations.
            if engine_provider_compiled(engine) {
                let simulator =
                    result.expect("a compiled engine provider must construct a native session");
                assert!(simulator
                    .host()
                    .session()
                    .unwrap()
                    .engine_provider_available());
            } else {
                let error = result.unwrap_err();
                assert!(matches!(
                    &error,
                    SimulatorError::EngineUnavailable { engine: requested } if *requested == engine
                ));
                assert!(error.to_string().starts_with("ERR_ENGINE:"));
            }
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_manifest_integrity_mismatch() {
        let (root, _) = test_pack();
        let manifest_path = root.join("manifest.json");
        let mut manifest: ContainerManifestV1 =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest.compiler.commit = "tampered".into();
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let error = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap_err();
        assert!(matches!(
            error,
            SimulatorError::Manifest(ManifestError::InvalidIntegrity(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn classifies_template_style_and_asset_changes_as_in_place() {
        let previous = ContainerManifestV1 {
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: "sim-test".into(),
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
        let mut template_change = previous.clone();
        template_change.templates.push(Template {
            id: "template:pages/index/index.wxml".into(),
            wxml_ast: "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                .into(),
            bindings: Vec::new(),
            wxs_modules: Default::default(),
        });
        assert_eq!(
            classify_manifest_reload(&previous, &template_change),
            DevReloadKind::InPlace
        );

        let mut module_change = previous;
        module_change.modules.push(container_ir::Module {
            id: "module:pages/index/index.js".into(),
            sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            format: container_ir::ModuleFormat::Commonjs,
            scope: container_ir::ModuleScope::Page,
            dependencies: Vec::new(),
        });
        assert_eq!(
            classify_manifest_reload(&template_change, &module_change),
            DevReloadKind::Restart
        );
    }

    #[test]
    fn view_script_source_graph_and_document_bindings_require_restart() {
        let previous = ContainerManifestV1 {
            view_scripts: vec![container_ir::ViewScriptModule {
                id: "wxs:shared/format.wxs".into(),
                sha256: "a".repeat(64),
                dependencies: vec![],
            }],
            templates: vec![Template {
                id: "template:pages/index/index.wxml".into(),
                wxml_ast: format!("sha256:{}", "b".repeat(64)),
                bindings: vec![],
                wxs_modules: BTreeMap::from([("format".into(), "wxs:shared/format.wxs".into())]),
            }],
            ..Default::default()
        };
        let mut next = previous.clone();
        next.templates[0].wxml_ast = format!("sha256:{}", "c".repeat(64));
        assert_eq!(
            classify_manifest_reload(&previous, &next),
            DevReloadKind::Restart
        );
        next.view_scripts[0].sha256 = "d".repeat(64);
        assert_eq!(
            classify_manifest_reload(&previous, &next),
            DevReloadKind::Restart
        );
        next = previous.clone();
        next.view_scripts[0]
            .dependencies
            .push("wxs:shared/util.wxs".into());
        assert_eq!(
            classify_manifest_reload(&previous, &next),
            DevReloadKind::Restart
        );
        next = previous.clone();
        next.templates[0].wxs_modules.clear();
        assert_eq!(
            classify_manifest_reload(&previous, &next),
            DevReloadKind::Restart
        );
        next = previous.clone();
        next.templates[0].id = "template:shared/card.wxml".into();
        assert_eq!(
            classify_manifest_reload(&previous, &next),
            DevReloadKind::Restart
        );
        next = previous.clone();
        next.view_scripts.clear();
        next.templates[0].wxs_modules.clear();
        assert_eq!(
            classify_manifest_reload(&previous, &next),
            DevReloadKind::Restart
        );
    }

    #[test]
    fn legacy_wxs_assets_are_executable_reload_inputs() {
        let previous = ContainerManifestV1::default();
        let mut next = previous.clone();
        next.assets.push(container_ir::Asset {
            path: "shared/format.wxs".into(),
            sha256: "a".repeat(64),
            mime: "application/octet-stream".into(),
            size: 1,
        });
        assert_eq!(
            classify_manifest_reload(&previous, &next),
            DevReloadKind::Restart
        );
        let mut changed = next.clone();
        changed.assets[0].sha256 = "b".repeat(64);
        assert_eq!(
            classify_manifest_reload(&next, &changed),
            DevReloadKind::Restart
        );
    }

    #[test]
    fn view_script_blobs_must_exist_and_match_their_digest() {
        let (root, _) = test_pack();
        let source = b"module.exports.value = 1;";
        let sha256 = hex_digest(source);
        let mut manifest: ContainerManifestV1 =
            serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap();
        manifest.view_scripts.push(container_ir::ViewScriptModule {
            id: "wxs:shared/format.wxs".into(),
            sha256: sha256.clone(),
            dependencies: vec![],
        });
        manifest.refresh_integrity().unwrap();
        fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap_err(),
            SimulatorError::MissingBlob { pointer } if pointer == format!("sha256:{sha256}")
        ));
        fs::write(root.join("blobs/sha256").join(&sha256), b"tampered").unwrap();
        assert!(matches!(
            Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap_err(),
            SimulatorError::BlobDigest { expected, .. } if expected == sha256
        ));
        fs::write(root.join("blobs/sha256").join(&sha256), source).unwrap();
        assert_eq!(
            load_blobs(&root, &manifest).unwrap()[&format!("sha256:{sha256}")],
            source
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_view_script_pack_keeps_the_previous_live_generation() {
        let (root, _) = test_pack();
        let (candidate_root, _) = test_pack();
        render_pack(&root, "pages/index/index", "<text>{{title}}</text>", "");
        render_pack(
            &candidate_root,
            "pages/index/index",
            "<text>{{format.fail(title)}}</text>",
            "",
        );
        let mut simulator = Simulator::from_pack_dir(
            &root,
            SimulatorConfig {
                initial_data: json!({"title": "retained"}),
                // This test asserts candidate-pack rejection and retention of
                // the live generation, so allow headroom for native View
                // startup under the workspace's parallel test load.
                view_execution: container_runtime::ViewExecutionPolicy {
                    batch_timeout_ms: 2_000,
                },
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        simulator.run().unwrap();
        let previous_id = simulator.session_id().to_owned();
        let previous_root = simulator.manifest().integrity.root.clone();
        let previous_pixels = simulator.host().render_snapshot().unwrap();
        let previous_trace = simulator.trace.len();
        let mut manifest: ContainerManifestV1 =
            serde_json::from_slice(&fs::read(candidate_root.join("manifest.json")).unwrap())
                .unwrap();
        let source = b"throw new Error('WXS must not execute as AppService');";
        let hash = hex_digest(source);
        fs::write(candidate_root.join("blobs/sha256").join(&hash), source).unwrap();
        manifest.view_scripts.push(container_ir::ViewScriptModule {
            id: "wxs:shared/format.wxs".into(),
            sha256: hash,
            dependencies: vec![],
        });
        manifest.templates[0]
            .wxs_modules
            .insert("format".into(), "wxs:shared/format.wxs".into());
        manifest.refresh_integrity().unwrap();
        fs::write(
            candidate_root.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let error = simulator.apply_dev_pack(&candidate_root).unwrap_err();
        let expected = if cfg!(feature = "quickjs-native") {
            "WXS must not execute as AppService"
        } else {
            "ERR_ENGINE"
        };
        assert!(error.to_string().contains(expected), "{error}");
        assert_eq!(simulator.session_id(), previous_id);
        assert_eq!(simulator.manifest().integrity.root, previous_root);
        assert_eq!(simulator.host().render_snapshot().unwrap(), previous_pixels);
        assert_eq!(simulator.trace.len(), previous_trace);
        let batch = simulator
            .dispatch_request(
                op::DATA_PATCH_BATCH,
                json!({
                    "pageId": 1,
                    "patches": [{"path":"title", "op":"set", "value":"still responsive"}]
                }),
            )
            .unwrap();
        assert!(!batch
            .messages
            .iter()
            .any(|message| message.payload["ok"] == false));
        assert_eq!(
            simulator
                .host()
                .session()
                .unwrap()
                .app_service()
                .pages()
                .current()
                .unwrap()
                .data["title"],
            "still responsive"
        );
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(candidate_root).unwrap();
    }

    #[test]
    fn public_leading_slash_route_is_resolved_to_manifest_path() {
        let nonce = TEST_PACK_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "weapp-simulator-route-normalization-{}-{nonce}",
            std::process::id()
        ));
        render_pack(
            &root,
            "pages/index/index",
            r#"<view><text>route</text></view>"#,
            "view { width: 100px; }",
        );
        let mut simulator = Simulator::from_pack_dir(
            &root,
            SimulatorConfig {
                route: Some(" /pages/index/index ".into()),
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        let report = simulator.run().unwrap();
        assert_eq!(report.route.as_deref(), Some("pages/index/index"));
        assert_eq!(
            simulator
                .host()
                .session()
                .unwrap()
                .app_service()
                .pages()
                .current()
                .unwrap()
                .path,
            "pages/index/index"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn in_place_reload_preserves_page_data_storage_and_timers() {
        let nonce = TEST_PACK_ID.fetch_add(1, Ordering::Relaxed);
        let old_root = std::env::temp_dir().join(format!(
            "weapp-simulator-reload-old-{}-{nonce}",
            std::process::id()
        ));
        let new_root = std::env::temp_dir().join(format!(
            "weapp-simulator-reload-new-{}-{nonce}",
            std::process::id()
        ));
        render_pack(
            &old_root,
            "pages/index/index",
            r#"<view id="root"><text>{{title}}</text></view>"#,
            "view { width: 100px; }",
        );
        render_pack(
            &new_root,
            "pages/index/index",
            r#"<view id="root"><text class="updated">{{title}}</text></view>"#,
            "view { width: 200px; }",
        );
        let mut simulator = Simulator::from_pack_dir(
            &old_root,
            SimulatorConfig {
                initial_data: json!({"title": "initial"}),
                ..SimulatorConfig::default()
            },
        )
        .unwrap();
        simulator.run().unwrap();
        let page_id = simulator
            .host()
            .session()
            .unwrap()
            .app_service()
            .pages()
            .current()
            .unwrap()
            .id;
        simulator
            .host_mut()
            .session_mut()
            .unwrap()
            .app_service_mut()
            .apply_data_patch_batch(&DataPatchBatch {
                page_id,
                patches: vec![DataPatch::set("title", json!("edited"))],
            })
            .unwrap();
        simulator
            .host_mut()
            .session_mut()
            .unwrap()
            .app_service_mut()
            .set_storage("token", json!("persisted"))
            .unwrap();
        simulator
            .host_mut()
            .session_mut()
            .unwrap()
            .app_service_mut()
            .schedule_timer(TimerKind::Timeout, 500, 0, Some("tick".into()));
        let lifecycle_sequence = simulator.host().lifecycle_sequence().unwrap();
        let (kind, _) = simulator.apply_dev_pack(&new_root).unwrap();
        assert_eq!(kind, DevReloadKind::InPlace);
        let session = simulator.host().session().unwrap();
        assert_eq!(
            session.app_service().lifecycle().sequence(),
            lifecycle_sequence
        );
        assert_eq!(session.app_service().pages().current().unwrap().id, page_id);
        assert_eq!(
            session.app_service().pages().current().unwrap().data["title"],
            "edited"
        );
        assert_eq!(
            session.app_service().storage().get("token"),
            Some(&json!("persisted"))
        );
        assert_eq!(session.app_service().timers().pending(), 1);
        assert_eq!(
            session
                .renderer()
                .last_frame()
                .unwrap()
                .query(".updated", false)
                .unwrap()
                .len(),
            1
        );
        let _ = fs::remove_dir_all(old_root);
        let _ = fs::remove_dir_all(new_root);
    }

    #[test]
    fn restart_reload_discards_page_data_storage_and_timers() {
        let nonce = TEST_PACK_ID.fetch_add(1, Ordering::Relaxed);
        let old_root = std::env::temp_dir().join(format!(
            "weapp-simulator-restart-old-{}-{nonce}",
            std::process::id()
        ));
        let new_root = std::env::temp_dir().join(format!(
            "weapp-simulator-restart-new-{}-{nonce}",
            std::process::id()
        ));
        render_pack(
            &old_root,
            "pages/index/index",
            r#"<view id="root"><text>{{title}}</text></view>"#,
            "view { width: 100px; }",
        );
        render_pack(
            &new_root,
            "pages/other/index",
            r#"<view id="root"><text>restarted</text></view>"#,
            "view { width: 200px; }",
        );
        let mut simulator =
            Simulator::from_pack_dir(&old_root, SimulatorConfig::default()).unwrap();
        simulator.run().unwrap();
        let previous_session_id = simulator.session_id().to_owned();
        let previous_trace = simulator.trace();
        let page_id = simulator
            .host()
            .session()
            .unwrap()
            .app_service()
            .pages()
            .current()
            .unwrap()
            .id;
        simulator
            .host_mut()
            .session_mut()
            .unwrap()
            .app_service_mut()
            .apply_data_patch_batch(&DataPatchBatch {
                page_id,
                patches: vec![DataPatch::set("title", json!("edited"))],
            })
            .unwrap();
        simulator
            .host_mut()
            .session_mut()
            .unwrap()
            .app_service_mut()
            .set_storage("token", json!("discard"))
            .unwrap();
        simulator
            .host_mut()
            .session_mut()
            .unwrap()
            .app_service_mut()
            .schedule_timer(TimerKind::Timeout, 500, 0, None);
        let (kind, _) = simulator.apply_dev_pack(&new_root).unwrap();
        assert_eq!(kind, DevReloadKind::Restart);
        assert_ne!(simulator.session_id(), previous_session_id);
        assert_eq!(simulator.session_id(), "simulator-1-reload-1");
        let stale_response = simulator
            .dispatch(BridgeEnvelope::request(
                previous_session_id,
                "stale-input",
                op::DIAGNOSTIC,
                json!({}),
            ))
            .unwrap();
        assert_eq!(stale_response.messages[0].op, op::ERROR);
        assert_eq!(stale_response.messages[0].payload["ok"], false);
        let session = simulator.host().session().unwrap();
        assert_eq!(
            session.app_service().pages().current().unwrap().path,
            "pages/other/index"
        );
        assert_eq!(
            session.app_service().pages().current().unwrap().id,
            PageId(1)
        );
        assert!(session.app_service().storage().get("token").is_none());
        assert_eq!(session.app_service().timers().pending(), 0);
        let trace = simulator.trace();
        assert!(
            trace.len() > previous_trace.len(),
            "restart startup must append to the existing normalized trace"
        );
        assert_eq!(&trace[..previous_trace.len()], &previous_trace[..]);
        for (index, record) in trace.iter().enumerate() {
            assert_eq!(record["sequence"], json!(index as u64 + 1));
        }
        let _ = fs::remove_dir_all(old_root);
        let _ = fs::remove_dir_all(new_root);
    }

    #[test]
    fn invalid_reload_keeps_previous_session_running() {
        let nonce = TEST_PACK_ID.fetch_add(1, Ordering::Relaxed);
        let old_root = std::env::temp_dir().join(format!(
            "weapp-simulator-invalid-old-{}-{nonce}",
            std::process::id()
        ));
        let new_root = std::env::temp_dir().join(format!(
            "weapp-simulator-invalid-new-{}-{nonce}",
            std::process::id()
        ));
        render_pack(
            &old_root,
            "pages/index/index",
            r#"<view><text>old</text></view>"#,
            "view { width: 100px; }",
        );
        render_pack(
            &new_root,
            "pages/index/index",
            r#"<view><text>new</text></view>"#,
            "view { width: 200px; }",
        );
        let mut simulator =
            Simulator::from_pack_dir(&old_root, SimulatorConfig::default()).unwrap();
        simulator.run().unwrap();
        let before = simulator.report("ready");
        let next_manifest: ContainerManifestV1 =
            serde_json::from_slice(&fs::read(new_root.join("manifest.json")).unwrap()).unwrap();
        let missing = next_manifest.templates[0]
            .wxml_ast
            .strip_prefix("sha256:")
            .unwrap();
        fs::remove_file(new_root.join("blobs/sha256").join(missing)).unwrap();

        let error = simulator.apply_dev_pack(&new_root).unwrap_err();
        assert!(matches!(error, SimulatorError::MissingBlob { .. }));
        assert_eq!(simulator.report("ready").route, before.route);
        assert!(simulator.host().initialized());

        let _ = fs::remove_dir_all(old_root);
        let _ = fs::remove_dir_all(new_root);
    }

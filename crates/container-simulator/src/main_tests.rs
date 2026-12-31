use super::dispatch_web_bridge;
use super::next_cli_option;
use super::parse_engine;
#[cfg(feature = "desktop-window")]
use super::publish_desktop_shutdown;
use super::runtime_error_diagnostics;
use container_bridge::{op, BridgeBatch, BridgeEnvelope, EnvelopeKind};
use container_core::EngineKind;
#[cfg(feature = "desktop-window")]
use container_simulator::web::WebSurface;
use serde_json::json;

#[test]
fn browser_startup_pins_explicit_cli_inputs_without_remote_raster_settings() {
    let mut config = container_simulator::SimulatorConfig {
        route: Some("/pages/secondary/index".into()),
        initial_data: json!({"count": 41, "title": "Worker data"}),
        render_scale: 4.0,
        ..container_simulator::SimulatorConfig::default()
    };
    config.viewport.width = 412.0;
    config.viewport.height = 732.0;
    for profile in [
        container_ir::RendererProfile::WebView,
        container_ir::RendererProfile::Skia,
    ] {
        let bytes =
            super::browser_startup_intent(&config, profile, None).expect("valid Worker intent");
        let intent: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            intent,
            json!({
                "schemaVersion":1, "execution":"worker", "engine":"quickjs",
                "viewport":{"width":412,"height":732},
                "rendererPolicy":{"mode":"force","profile":profile},
                "route":"pages/secondary/index",
                "data":{"count":41,"title":"Worker data"},
            })
        );
    }
    config.route = None;
    let intent: serde_json::Value = serde_json::from_slice(
        &super::browser_startup_intent(&config, container_ir::RendererProfile::Skia, None).unwrap(),
    )
    .unwrap();
    assert!(
        intent.get("route").is_none(),
        "default route stays pack-authoritative"
    );
}

#[test]
fn browser_startup_refuses_invalid_logical_sizes_before_float_conversion() {
    for size in [f32::NAN, f32::INFINITY, -1.0, 0.0, 1.5, 4097.0] {
        let mut config = container_simulator::SimulatorConfig::default();
        config.viewport.width = size;
        assert!(
            super::browser_startup_intent(&config, container_ir::RendererProfile::Skia, None)
                .is_err(),
            "{size}"
        );
        config.viewport.width = 375.0;
        config.viewport.height = size;
        assert!(
            super::browser_startup_intent(&config, container_ir::RendererProfile::Skia, None)
                .is_err(),
            "{size}"
        );
    }
}

#[test]
fn browser_skia_startup_binds_scale_without_changing_simulated_metrics() {
    let config = container_simulator::SimulatorConfig::default();
    for scale in [
        super::RenderScale::default(),
        super::RenderScale::Fixed(2.0),
    ] {
        let bytes = super::browser_startup_intent(
            &config,
            container_ir::RendererProfile::Skia,
            Some(scale),
        )
        .unwrap();
        let intent: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(intent["renderScale"], json!(scale));
        assert_eq!(intent["viewport"], json!({"width":375,"height":667}));
        assert!(intent.get("metrics").is_none());
    }
    assert!(super::browser_startup_intent(
        &config,
        container_ir::RendererProfile::WebView,
        Some(super::RenderScale::Fixed(2.0)),
    )
    .is_err());
    let mut large = config;
    large.viewport.width = 1000.0;
    large.viewport.height = 1000.0;
    assert!(super::browser_startup_intent(
        &large,
        container_ir::RendererProfile::Skia,
        Some(super::RenderScale::Fixed(3.0)),
    )
    .is_err());
}

#[test]
fn browser_startup_refuses_an_unattached_compatibility_profile() {
    assert!(super::browser_startup_intent(
        &container_simulator::SimulatorConfig::default(),
        container_ir::RendererProfile::SkylineCompat,
        None,
    )
    .is_err());
}

#[test]
fn web_stale_input_rejection_preserves_flat_response_correlation() {
    let mut request = BridgeEnvelope::request(
        "web-session",
        "pointer-1",
        op::EVENT_BATCH,
        json!({"logicalViewport":{"width":375,"height":667},"events":[{"type":"tap"}]}),
    );
    request.protocol_version = "1.1".into();
    request.cancel_token = Some("pointer-cancel".into());
    request.deadline_ns = Some(100);
    request.trace_id = Some("pointer-trace".into());
    let batch = dispatch_web_bridge(
        &serde_json::to_vec(&request).unwrap(),
        &json!({"logicalWidth":667,"logicalHeight":375}),
        |_| panic!("stale input must not enter the runtime"),
    )
    .unwrap();
    let response = &batch.messages[0];
    assert_eq!(batch.messages.len(), 1);
    assert_eq!(response.kind, EnvelopeKind::Response);
    assert_eq!(response.protocol_version, request.protocol_version);
    assert_eq!(response.session_id, request.session_id);
    assert_eq!(response.request_id, request.request_id);
    assert_eq!(response.op, request.op);
    assert_eq!(response.cancel_token, request.cancel_token);
    assert_eq!(response.deadline_ns, request.deadline_ns);
    assert_eq!(response.trace_id, request.trace_id);
    assert_eq!(response.payload["ok"], false);
    assert_eq!(response.payload["error"]["code"], "ERR_CANCELLED");
}

#[test]
fn web_batch_guards_every_input_and_preserves_dispatch_and_response_order() {
    let operations = [
        ("patch", op::DATA_PATCH_BATCH, json!({"patches":[]})),
        (
            "stale-a",
            op::EVENT_BATCH,
            json!({"logicalViewport":{"width":375,"height":667}}),
        ),
        (
            "current",
            op::EVENT_BATCH,
            json!({"logicalViewport":{"width":667,"height":375}}),
        ),
        (
            "stale-b",
            op::EVENT_BATCH,
            json!({"logicalViewport":{"width":500,"height":500}}),
        ),
        ("render", op::RENDER_COMMIT, json!({})),
    ];
    let requests = BridgeBatch::new(
        operations
            .into_iter()
            .map(|(id, op, payload)| BridgeEnvelope::request("session", id, op, payload))
            .collect(),
    );
    let mut dispatched = Vec::new();
    let batch = dispatch_web_bridge(
        &serde_json::to_vec(&requests).unwrap(),
        &json!({"logicalWidth":667,"logicalHeight":375}),
        |mut request| {
            dispatched.push(request.request_id.clone());
            request.kind = EnvelopeKind::Response;
            request.payload = json!({"ok":true});
            let event = BridgeEnvelope::event(
                "session",
                op::DIAGNOSTIC,
                json!({"after":request.request_id}),
            );
            Ok(BridgeBatch::new(vec![request, event]))
        },
    )
    .unwrap();
    assert_eq!(dispatched, ["patch", "current", "render"]);
    let responses = batch
        .messages
        .iter()
        .map(|message| {
            if message.kind == EnvelopeKind::Event {
                format!("after:{}", message.payload["after"].as_str().unwrap())
            } else {
                message.request_id.clone()
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        responses,
        [
            "patch",
            "after:patch",
            "stale-a",
            "current",
            "after:current",
            "stale-b",
            "render",
            "after:render"
        ]
    );
    for index in [2, 5] {
        assert_eq!(batch.messages[index].payload["ok"], false);
        assert_eq!(
            batch.messages[index].payload["error"]["code"],
            "ERR_CANCELLED"
        );
    }
}

#[test]
fn web_inputs_without_viewport_remain_backward_compatible() {
    let request = BridgeEnvelope::request(
        "session",
        "legacy-input",
        op::EVENT_BATCH,
        json!({"events":[{"type":"tap","x":10,"y":20}]}),
    );
    let result = dispatch_web_bridge(
        &serde_json::to_vec(&request).unwrap(),
        &json!({"logicalWidth":667,"logicalHeight":375}),
        |received| {
            assert_eq!(received, request);
            Ok(BridgeBatch::new(vec![received]))
        },
    )
    .unwrap();
    assert_eq!(result.messages, vec![request]);
}

#[test]
fn malformed_web_batch_is_rejected_before_any_operation_is_dispatched() {
    let request = BridgeEnvelope::request("session", "patch", op::DATA_PATCH_BATCH, json!({}));
    let malformed = json!({"messages":[request,{"op":"event.batch"}]});
    assert!(dispatch_web_bridge(
        &serde_json::to_vec(&malformed).unwrap(),
        &json!({"logicalWidth":375,"logicalHeight":667}),
        |_| panic!("malformed batch must be decoded before dispatch"),
    )
    .is_err());
}

#[cfg(feature = "quickjs-native")]
#[test]
fn permitted_dom_candidate_survives_new_request_until_runtime_ack_or_abort() {
    use container_ir::*;
    use container_runtime::BrowserViewSubmission;
    use container_simulator::web::WebSurface;
    use container_simulator::{Simulator, SimulatorConfig};
    use serde_json::Value;
    use std::{fs, path::PathBuf};
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).expect("remove owned DOM ACK fixture");
        }
    }
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "weapp-dom-ack-race-{}-{}",
        std::process::id(),
        super::now_ns()
    )));
    fs::create_dir_all(fixture.0.join("blobs/sha256")).unwrap();
    let blob = |bytes: &[u8]| {
        let hash = hex_digest(bytes);
        fs::write(fixture.0.join("blobs/sha256").join(&hash), bytes).unwrap();
        hash
    };
    let route = "pages/index/index";
    let mut manifest = ContainerManifestV1 {
        schema_version: RENDERING_MANIFEST_SCHEMA_VERSION,
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "dom-ack-race-test".into(),
            platform: "weapp".into(),
        },
        app: AppInfo {
            app_json: "app.json".into(),
            entry_module: "module:app.js".into(),
        },
        routes: vec![Route {
            id: format!("route:{route}"),
            path: route.into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: format!("module:{route}.js"),
        }],
        rendering: Some(RendererProfiles {
            default: RendererProfile::WebView,
            ..Default::default()
        }),
        ..Default::default()
    };
    for (id,source,scope) in [
            ("module:app.js","App({readies:0});",ModuleScope::App),
            ("module:pages/index/index.js","Page({data:{value:0},onReady(){getApp().readies++}});exports.inspect=()=>getApp().readies;",ModuleScope::Page)
        ] {manifest.modules.push(Module{id:id.into(),sha256:blob(source.as_bytes()),format:ModuleFormat::Commonjs,scope,dependencies:vec![]});}
    let ast = parse_wxml("<view>retained candidate</view>").unwrap();
    manifest.templates.push(Template {
        id: format!("template:{route}.wxml"),
        wxml_ast: format!("sha256:{}", blob(&ast.canonical_json().unwrap())),
        bindings: vec![],
        wxs_modules: Default::default(),
    });
    let resource = b"encoded image retained across a new input request";
    manifest.assets.push(Asset {
        path: "retained.png".into(),
        sha256: blob(resource),
        mime: "image/png".into(),
        size: resource.len() as u64,
    });
    manifest.refresh_integrity().unwrap();
    fs::write(
        fixture.0.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let mut simulator = Simulator::from_pack_dir(
        &fixture.0,
        SimulatorConfig {
            browser_view_enabled: true,
            ..Default::default()
        },
    )
    .unwrap();
    simulator.run().unwrap();
    let surface = WebSurface::localhost(0).unwrap();
    let handle = surface.handle();
    handle.configure_browser_view();
    handle
        .set_renderer_profile(RendererProfile::WebView)
        .unwrap();
    handle
        .set_browser_view_request(
            simulator.session_id(),
            simulator.browser_render_request().unwrap(),
        )
        .unwrap();
    fn synced(
        simulator: &mut Simulator,
        handle: &container_simulator::web::WebSurfaceHandle,
        id: &str,
        operation: &str,
        payload: Value,
    ) -> BridgeBatch {
        let abort = (operation == op::VIEW_ABORT)
            .then(|| serde_json::from_value::<PresentationKey>(payload.clone()).unwrap());
        let mut batch = simulator
            .dispatch(BridgeEnvelope::request(
                simulator.session_id(),
                id,
                operation,
                payload,
            ))
            .unwrap();
        super::synchronize_browser_publication(handle, simulator, &mut batch, abort.as_ref());
        batch
    }
    fn response(batch: &BridgeBatch) -> &Value {
        &batch
            .messages
            .iter()
            .find(|message| message.kind == EnvelopeKind::Response)
            .expect("correlated response")
            .payload
    }
    let request = simulator.browser_render_request().unwrap().clone();
    let generation = handle.state()["viewAuthority"]["surfaceGeneration"].clone();
    let prepared = synced(
        &mut simulator,
        &handle,
        "prepare-a",
        op::VIEW_PREPARE,
        json!({"version":"1.0","surfaceGeneration":generation,"render":request.render}),
    );
    assert_eq!(response(&prepared)["ok"], true);
    let submission: BrowserViewSubmission =
        serde_json::from_value(response(&prepared)["submission"].clone()).unwrap();
    assert!(simulator
        .host()
        .is_browser_view_pending(&submission.key)
        .unwrap());
    let mut work: Vec<_> = submission.document.nodes.iter().collect();
    let mut nodes = Vec::new();
    while let Some(node) = work.pop() {
        nodes.push(BrowserNodeGeometry {
            occurrence_id: node.occurrence_id().into(),
            border_box: ViewRect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 30.0,
            },
            scroll_offset: ViewPoint { x: 0.0, y: 0.0 },
            scroll_extent: ViewSize {
                width: 100.0,
                height: 30.0,
            },
            client_size: ViewSize {
                width: 100.0,
                height: 30.0,
            },
        });
        if let ViewNode::Element { children, .. } = node {
            work.extend(children);
        }
    }
    let geometry = BrowserGeometryBatch {
        version: "1.0".into(),
        key: submission.key.clone(),
        epoch: 0,
        viewport: submission.viewport,
        nodes,
    };
    let permission = synced(
        &mut simulator,
        &handle,
        "permit-a",
        op::VIEW_PREPARE_COMMIT,
        serde_json::to_value(geometry).unwrap(),
    );
    let permit = response(&permission)["permit"].clone();
    assert_eq!(response(&permission)["ok"], true);
    let inspected = synced(
        &mut simulator,
        &handle,
        "inspect-before",
        op::MODULE_CALL,
        json!({"moduleId":"module:pages/index/index.js","export":"inspect","args":[]}),
    );
    assert_eq!(response(&inspected)["result"][0], 0);

    // A timer/setData turn publishes a newer desired input after the
    // browser received its permit but before its visible-frame ACK arrives.
    let patched = synced(
        &mut simulator,
        &handle,
        "patch-between",
        op::DATA_PATCH_BATCH,
        json!({"pageId":submission.key.page_id,"patches":[{"path":"value","op":"set","value":1}]}),
    );
    assert_eq!(response(&patched)["ok"], true);
    simulator.pump(0).unwrap();
    assert_ne!(
        simulator.browser_render_request().unwrap().revision,
        request.revision
    );
    handle
        .set_browser_view_request(
            simulator.session_id(),
            simulator.browser_render_request().unwrap(),
        )
        .unwrap();
    super::synchronize_browser_retained_state(&handle, &simulator);
    let acknowledged = synced(
        &mut simulator,
        &handle,
        "ack-a",
        op::VIEW_PRESENTED,
        permit.clone(),
    );
    assert_eq!(
        response(&acknowledged)["ok"],
        true,
        "runtime accepted ACK must not be rewritten as a cache error: {acknowledged:?}"
    );
    assert_eq!(
        handle.state()["viewPresented"]["key"],
        serde_json::to_value(&submission.key).unwrap()
    );
    let repeated = synced(
        &mut simulator,
        &handle,
        "ack-a-again",
        op::VIEW_PRESENTED,
        permit,
    );
    assert_eq!(response(&repeated)["ok"], true);
    let inspected = synced(
        &mut simulator,
        &handle,
        "inspect-after",
        op::MODULE_CALL,
        json!({"moduleId":"module:pages/index/index.js","export":"inspect","args":[]}),
    );
    assert_eq!(
        response(&inspected)["result"][0],
        1,
        "onReady occurs once across late and repeated ACKs"
    );

    // A genuine runtime abort revokes the cache, unlike a newer desired
    // request. Reconciliation also applies when retirement is host-driven.
    let request = simulator.browser_render_request().unwrap().clone();
    let next = synced(
        &mut simulator,
        &handle,
        "prepare-b",
        op::VIEW_PREPARE,
        json!({"version":"1.0","surfaceGeneration":generation,"render":request.render}),
    );
    let next_key: PresentationKey =
        serde_json::from_value(response(&next)["submission"]["key"].clone()).unwrap();
    assert!(simulator.host().is_browser_view_pending(&next_key).unwrap());
    let mut retained = false;
    handle.retain_browser_pending(|key| {
        retained = key == &next_key;
        true
    });
    assert!(retained);
    simulator
        .dispatch(BridgeEnvelope::request(
            simulator.session_id(),
            "abort-b",
            op::VIEW_ABORT,
            serde_json::to_value(&next_key).unwrap(),
        ))
        .unwrap();
    super::synchronize_browser_retained_state(&handle, &simulator);
    assert!(!simulator.host().is_browser_view_pending(&next_key).unwrap());
    handle.retain_browser_pending(|_| panic!("runtime-aborted cache must already be removed"));
    assert_eq!(
        handle.state()["viewPresented"]["key"],
        serde_json::to_value(&submission.key).unwrap()
    );
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[test]
fn external_presentation_stages_pending_page_without_publishing_the_previous_scene() {
    presentation_stages_pending_page_without_publishing_the_previous_scene(
        container_render_skia::PageRenderMode::ExternalFrame,
    );
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[test]
fn software_presentation_stages_pending_page_without_relabeling_retained_pixels() {
    presentation_stages_pending_page_without_publishing_the_previous_scene(
        container_render_skia::PageRenderMode::Raster,
    );
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn presentation_stages_pending_page_without_publishing_the_previous_scene(
    mode: container_render_skia::PageRenderMode,
) {
    use super::{
        apply_web_presentation_candidate, publish_simulator_report_with_runtime,
        reserve_web_presentation,
    };
    use container_ir::*;
    use container_render_skia::{PageRenderMode, Renderer};
    use container_simulator::presentation::{PresentationSettings, RenderScale};
    use container_simulator::web::WebSurface;
    use container_simulator::{Simulator, SimulatorConfig};
    use serde_json::Value;
    use std::{
        fs,
        io::{Read, Write},
        net::TcpStream,
        path::PathBuf,
        time::{Duration, Instant},
    };

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).expect("remove owned pending-scene fixture");
        }
    }
    #[derive(Debug, PartialEq)]
    struct PublishedFrame {
        metadata: Value,
        response_hash: String,
        response_bytes: usize,
    }
    fn response(surface: &mut WebSurface, mode: PageRenderMode) -> Vec<u8> {
        let address = surface.local_addr();
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let request: &[u8] = if mode == PageRenderMode::Raster {
                b"GET /api/frame HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            } else {
                b"GET /api/render-frame HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            };
            stream.write_all(request).unwrap();
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).unwrap();
            bytes
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !client.is_finished() && Instant::now() < deadline {
            surface.poll().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        client.join().unwrap()
    }
    fn frame(surface: &mut WebSurface, mode: PageRenderMode) -> PublishedFrame {
        let bytes = response(surface, mode);
        assert!(bytes.starts_with(b"HTTP/1.1 200"));
        let body = bytes
            .windows(4)
            .position(|value| value == b"\r\n\r\n")
            .unwrap()
            + 4;
        let metadata = if mode == PageRenderMode::Raster {
            let header_bytes =
                u32::from_le_bytes(bytes[body..body + 4].try_into().unwrap()) as usize;
            let metadata: Value =
                serde_json::from_slice(&bytes[body + 4..body + 4 + header_bytes]).unwrap();
            assert_eq!(
                bytes.len() - body - 4 - header_bytes,
                metadata["byteLength"].as_u64().unwrap() as usize
            );
            metadata
        } else {
            serde_json::from_slice(&bytes[body..]).unwrap()
        };
        PublishedFrame {
            metadata,
            response_hash: hex_digest(&bytes),
            response_bytes: bytes.len(),
        }
    }
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "weapp-pending-scene-{}-{}",
        std::process::id(),
        super::now_ns()
    )));
    fs::create_dir_all(fixture.0.join("blobs/sha256")).unwrap();
    let blob = |bytes: &[u8]| {
        let hash = hex_digest(bytes);
        fs::write(fixture.0.join("blobs/sha256").join(&hash), bytes).unwrap();
        hash
    };
    let route = "pages/index/index";
    let ast = parse_wxml("<view id=\"retained\">current scene</view>").unwrap();
    let mut manifest = ContainerManifestV1 {
        schema_version: RENDERING_MANIFEST_SCHEMA_VERSION,
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "pending-scene-test".into(),
            platform: "weapp".into(),
        },
        app: AppInfo {
            app_json: "app.json".into(),
            entry_module: "module:app.js".into(),
        },
        routes: vec![Route {
            id: format!("route:{route}"),
            path: route.into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: format!("module:{route}.js"),
        }],
        templates: vec![Template {
            id: format!("template:{route}.wxml"),
            wxml_ast: format!("sha256:{}", blob(&ast.canonical_json().unwrap())),
            bindings: vec![],
            wxs_modules: Default::default(),
        }],
        ..Default::default()
    };
    for (id, source, scope) in [
        ("module:app.js", "App({});", ModuleScope::App),
        (
            "module:pages/index/index.js",
            "Page({});",
            ModuleScope::Page,
        ),
    ] {
        manifest.modules.push(Module {
            id: id.into(),
            sha256: blob(source.as_bytes()),
            format: ModuleFormat::Commonjs,
            scope,
            dependencies: vec![],
        });
    }
    for engine in [EngineKind::Quickjs, EngineKind::V8]
        .into_iter()
        .filter(|engine| container_runtime::engine_provider_compiled(*engine))
    {
        for profile in [RendererProfile::Skia, RendererProfile::SkylineCompat] {
            manifest.rendering = Some(RendererProfiles {
                default: profile,
                ..Default::default()
            });
            manifest.refresh_integrity().unwrap();
            fs::write(
                fixture.0.join("manifest.json"),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
            let mut simulator = Simulator::from_pack_dir(
                &fixture.0,
                SimulatorConfig {
                    engine,
                    page_render_mode: mode,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut surface = WebSurface::localhost(0).unwrap();
            let handle = surface.handle();
            let before_startup_trace = simulator.trace_summary().total_records;
            assert!(simulator
                .host()
                .session()
                .unwrap()
                .renderer_if_initialized()
                .is_none());
            publish_simulator_report_with_runtime(
                &handle,
                Some(&simulator),
                0,
                &simulator.report("starting"),
                "starting",
            );
            assert_eq!(handle.state().get("currentPageId"), Some(&Value::Null));
            assert_eq!(
                simulator.trace_summary().total_records,
                before_startup_trace
            );
            assert!(simulator
                .host()
                .session()
                .unwrap()
                .renderer_if_initialized()
                .is_none());
            assert!(response(&mut surface, mode).starts_with(b"HTTP/1.1 404"));
            simulator.run().unwrap();
            assert!(simulator.has_current_skia_scene());
            let first_page = simulator.host().view_document().unwrap().unwrap().page_id;
            let settings = PresentationSettings::default();
            handle.set_presentation(serde_json::to_value(&settings).unwrap());
            publish_simulator_report_with_runtime(
                &handle,
                Some(&simulator),
                1,
                &simulator.report("passed"),
                "ready",
            );
            assert_eq!(handle.state()["currentPageId"], first_page.to_string());
            let initial = frame(&mut surface, mode);
            let patched = simulator
                    .dispatch(BridgeEnvelope::request(
                        simulator.session_id(),
                        "ordinary-page-update",
                        op::DATA_PATCH_BATCH,
                        json!({"pageId":first_page,"patches":[{"path":"updated","op":"set","value":true}]}),
                    ))
                    .unwrap();
            assert!(!patched
                .messages
                .iter()
                .any(|message| message.payload["ok"] == false));
            // Pending data on the same page does not retire its accepted
            // scene. Publication must not depend on pump's input-dedup key.
            assert!(simulator.has_current_skia_scene());
            let pending_data_trace = simulator.trace_summary().total_records;
            publish_simulator_report_with_runtime(
                &handle,
                Some(&simulator),
                1,
                &simulator.report("passed"),
                "ready",
            );
            assert_eq!(simulator.trace_summary().total_records, pending_data_trace);
            assert_eq!(frame(&mut surface, mode), initial);
            // A fresh transport has no cached frame to hide an incorrect
            // rejection of the same page's still-accepted scene.
            {
                let mut pending_surface = WebSurface::localhost(0).unwrap();
                let pending_handle = pending_surface.handle();
                pending_handle.set_presentation(serde_json::to_value(&settings).unwrap());
                publish_simulator_report_with_runtime(
                    &pending_handle,
                    Some(&simulator),
                    1,
                    &simulator.report("passed"),
                    "ready",
                );
                assert_eq!(
                    frame(&mut pending_surface, mode).metadata["sourceFrameId"],
                    initial.metadata["sourceFrameId"]
                );
                assert_eq!(simulator.trace_summary().total_records, pending_data_trace);
            }
            simulator.pump(0).unwrap();
            publish_simulator_report_with_runtime(
                &handle,
                Some(&simulator),
                1,
                &simulator.report("passed"),
                "ready",
            );
            assert_eq!(handle.state()["currentPageId"], first_page.to_string());
            let previous = frame(&mut surface, mode);
            let pushed = simulator
                .dispatch(BridgeEnvelope::request(
                    simulator.session_id(),
                    "push-new-instance",
                    op::PAGE_PUSH,
                    json!({"path":route}),
                ))
                .unwrap();
            assert!(!pushed
                .messages
                .iter()
                .any(|message| message.payload["ok"] == false));
            assert!(!simulator.has_current_skia_scene());
            let next_page = simulator
                .host()
                .session()
                .unwrap()
                .app_service()
                .pages()
                .current()
                .unwrap()
                .id
                .0;
            assert_ne!(next_page, first_page);
            let retained_snapshot = simulator.host().render_snapshot_ref().ok().map(|snapshot| {
                (
                    snapshot.frame_id,
                    snapshot.pixels.as_ptr(),
                    snapshot.pixels.len(),
                )
            });
            assert_eq!(retained_snapshot.is_some(), mode == PageRenderMode::Raster);
            let pending_page_trace = simulator.trace_summary().total_records;
            publish_simulator_report_with_runtime(
                &handle,
                Some(&simulator),
                1,
                &simulator.report("passed"),
                "ready",
            );
            assert_eq!(handle.state()["currentPageId"], next_page.to_string());
            assert_eq!(simulator.trace_summary().total_records, pending_page_trace);
            assert_eq!(frame(&mut surface, mode), previous);
            let mut candidate = settings.clone();
            candidate.effective_scale = 2.0;
            candidate.generation += 1;
            candidate.revision += 1;
            let before_trace = simulator.trace_summary().total_records;
            let applied = apply_web_presentation_candidate(
                &handle,
                &mut simulator,
                &candidate,
                true,
                |_, _, _| panic!("a pending page must not reserve CPU pixels"),
            )
            .unwrap();
            assert!(applied.messages.is_empty());
            assert_eq!(simulator.render_scale(), 2.0);
            assert_eq!(simulator.trace_summary().total_records, before_trace);
            assert_eq!(frame(&mut surface, mode), previous);
            // This is the immediate state publication after a successful
            // candidate. It must not export old geometry under the newly
            // accepted config generation before the normal render pump.
            handle.set_presentation(serde_json::to_value(&candidate).unwrap());
            publish_simulator_report_with_runtime(
                &handle,
                Some(&simulator),
                1,
                &simulator.report("passed"),
                "ready",
            );
            assert_eq!(handle.state()["currentPageId"], next_page.to_string());
            assert_eq!(handle.state()["route"], route);
            assert_eq!(frame(&mut surface, mode), previous);
            assert_eq!(simulator.trace_summary().total_records, before_trace);
            assert_eq!(
                simulator.host().render_snapshot_ref().ok().map(|snapshot| {
                    (
                        snapshot.frame_id,
                        snapshot.pixels.as_ptr(),
                        snapshot.pixels.len(),
                    )
                }),
                retained_snapshot
            );
            let mut over_budget = candidate.clone();
            over_budget.logical_width = 4096;
            over_budget.effective_scale = 4.0;
            over_budget.render_scale = RenderScale::Fixed(4.0);
            assert!(apply_web_presentation_candidate(
                &handle,
                &mut simulator,
                &over_budget,
                true,
                reserve_web_presentation,
            )
            .unwrap_err()
            .contains("ERR_PRESENTATION_BUDGET"));
            assert_eq!(simulator.render_scale(), 2.0);
            assert_eq!(simulator.viewport().width, 375.0);
            assert_eq!(simulator.trace_summary().total_records, before_trace);
            assert_eq!(frame(&mut surface, mode), previous);

            simulator.pump(0).unwrap();
            assert!(simulator.has_current_skia_scene());
            let document = simulator.host().view_document().unwrap().unwrap();
            assert_ne!(document.page_id, first_page);
            assert_eq!(document.page_id, next_page);
            assert_eq!(document.profile, profile);
            publish_simulator_report_with_runtime(
                &handle,
                Some(&simulator),
                1,
                &simulator.report("passed"),
                "ready",
            );
            let current = frame(&mut surface, mode);
            assert_eq!(current.metadata["configGeneration"], candidate.generation);
            assert_eq!(current.metadata["width"], 750);
            assert_eq!(current.metadata["height"], 1334);
            assert_ne!(current.metadata["frameId"], previous.metadata["frameId"]);
            assert_eq!(
                current.metadata["sourceFrameId"],
                simulator
                    .host()
                    .session()
                    .unwrap()
                    .renderer()
                    .last_frame()
                    .unwrap()
                    .frame_id
            );

            candidate.generation += 1;
            candidate.revision += 1;
            candidate.effective_scale = 1.5;
            candidate.render_scale = RenderScale::Fixed(1.5);
            let before_trace = simulator.trace_summary().total_records;
            apply_web_presentation_candidate(
                &handle,
                &mut simulator,
                &candidate,
                true,
                reserve_web_presentation,
            )
            .unwrap();
            assert_eq!(simulator.trace_summary().total_records, before_trace);
            let repainted = frame(&mut surface, mode);
            assert_eq!(repainted.metadata["configGeneration"], candidate.generation);
            assert_eq!(repainted.metadata["width"], 563);
            assert_eq!(repainted.metadata["height"], 1001);
            assert_eq!(handle.state()["currentPageId"], next_page.to_string());
            publish_simulator_report_with_runtime(
                &handle,
                None,
                2,
                &simulator.report("stopped"),
                "stopped",
            );
            assert_eq!(handle.state().get("currentPageId"), Some(&Value::Null));
        }
    }
}

#[cfg(all(feature = "skia-raster", feature = "quickjs-native"))]
#[test]
fn web_reservation_rejection_precedes_runtime_mutation_and_the_next_request_succeeds() {
    use super::{apply_web_presentation_candidate, now_ns, reserve_web_presentation};
    use container_ir::{
        parse_wxml, AppInfo, CompilerInfo, ContainerManifestV1, Integrity, Route, RouteKind,
        Template,
    };
    use container_render_skia::Renderer;
    use container_simulator::presentation::PresentationSettings;
    use container_simulator::web::WebSurface;
    use container_simulator::{Simulator, SimulatorConfig};
    use std::{env, fs, path::PathBuf};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).expect("remove owned presentation fixture");
        }
    }
    let fixture = Fixture(env::temp_dir().join(format!(
        "weapp-presentation-reservation-{}-{}",
        std::process::id(),
        now_ns()
    )));
    fs::create_dir_all(fixture.0.join("blobs/sha256")).unwrap();
    let template = parse_wxml("<view id=\"retained\">unchanged</view>")
        .unwrap()
        .canonical_json()
        .unwrap();
    let digest = container_ir::hex_digest(&template);
    fs::write(fixture.0.join("blobs/sha256").join(&digest), template).unwrap();
    let route = "pages/index/index";
    let mut manifest = ContainerManifestV1 {
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "reservation-test".into(),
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
            wxml_ast: format!("sha256:{digest}"),
            bindings: vec![],
            wxs_modules: Default::default(),
        }],
        integrity: Integrity {
            algorithm: "sha256".into(),
            root: String::new(),
        },
        ..Default::default()
    };
    manifest.refresh_integrity().unwrap();
    fs::write(
        fixture.0.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let mut simulator = Simulator::from_pack_dir(&fixture.0, SimulatorConfig::default()).unwrap();
    simulator.run().unwrap();
    let surface = WebSurface::localhost(0).unwrap();
    let handle = surface.handle();
    let settings = PresentationSettings::default();
    handle.set_presentation(serde_json::to_value(&settings).unwrap());
    let before_snapshot = simulator.host().render_snapshot().unwrap();
    handle
        .publish_frame_with_revision(
            simulator.session_id(),
            settings.generation,
            settings.logical_width as f32,
            settings.logical_height as f32,
            &before_snapshot,
            simulator.host().render_revision(),
        )
        .unwrap();
    let before_trace = simulator.trace();
    let before_session = simulator.session_id().to_owned();
    let before_viewport = simulator.viewport();
    let before_tree = simulator
        .host()
        .session()
        .unwrap()
        .renderer()
        .last_frame()
        .unwrap()
        .clone();
    let before_settings = handle.presentation();
    let before_state = handle.state();
    let mut candidate = settings.clone();
    candidate.logical_width = 667;
    candidate.logical_height = 375;
    candidate.effective_scale = 2.0;
    candidate.generation += 1;
    candidate.revision += 1;

    // This is the coordinator used by apply_web_presentation, with the
    // fallible reservation boundary replaced rather than the runtime.
    for failure in [
        "response allocation",
        "source allocation",
        "cache ledger allocation",
        "cache budget",
        "sequence exhausted",
    ] {
        let error = apply_web_presentation_candidate(
            &handle,
            &mut simulator,
            &candidate,
            true,
            |_, _, _| Err(format!("injected {failure}")),
        )
        .unwrap_err();
        assert!(error.contains(failure));
        assert_eq!(simulator.trace(), before_trace);
        assert_eq!(simulator.session_id(), before_session);
        assert_eq!(simulator.viewport(), before_viewport);
        assert_eq!(simulator.render_scale(), 1.0);
        assert_eq!(simulator.host().render_snapshot().unwrap(), before_snapshot);
        assert_eq!(
            simulator.host().session().unwrap().renderer().last_frame(),
            Some(&before_tree)
        );
        assert_eq!(handle.presentation(), before_settings);
        assert_eq!(handle.state(), before_state);
    }

    // A renderer-contract violation rejects before either visual owner
    // accepts. Geometry restores without replaying the resize hook.
    let mismatch = apply_web_presentation_candidate(
        &handle,
        &mut simulator,
        &candidate,
        true,
        |handle, session, candidate| {
            handle.reserve_frame(session, candidate.generation, 1.0, 1.0, 1, 1)
        },
    );
    assert!(mismatch.unwrap_err().contains("reserved frame contract"));
    assert_eq!(simulator.viewport(), before_viewport);
    assert_eq!(simulator.render_scale(), 1.0);
    assert_eq!(simulator.host().render_snapshot().unwrap(), before_snapshot);
    assert_eq!(
        simulator.host().session().unwrap().renderer().last_frame(),
        Some(&before_tree)
    );
    assert_eq!(handle.presentation(), before_settings);

    apply_web_presentation_candidate(
        &handle,
        &mut simulator,
        &candidate,
        true,
        reserve_web_presentation,
    )
    .unwrap();
    assert_eq!(simulator.session_id(), before_session);
    assert_eq!(simulator.viewport().width, 667.0);
    assert_eq!(simulator.render_scale(), 2.0);
    assert_eq!(simulator.host().render_snapshot_ref().unwrap().width, 1334);
    // Settings and pixels are installed by the same prepared publication.
    assert_eq!(
        handle.presentation(),
        serde_json::to_value(&candidate).unwrap()
    );
}

#[test]
fn forwarded_separators_do_not_rewrite_option_values() {
    let mut args = ["--", "--route", "--", "--", "--help"]
        .map(str::to_owned)
        .into_iter();
    assert_eq!(next_cli_option(&mut args).as_deref(), Some("--route"));
    assert_eq!(args.next().as_deref(), Some("--"));
    assert_eq!(next_cli_option(&mut args).as_deref(), Some("--help"));
    assert_eq!(next_cli_option(&mut args), None);
}

#[test]
fn browser_opening_only_accepts_generated_listener_urls() {
    for url in [
        "http://127.0.0.1:5179/",
        "http://[::1]:5179/",
        "http://0.0.0.0:5179/",
    ] {
        let command = super::browser_open_command("windows", url).expect("listener URL");
        let arguments = command.get_args().collect::<Vec<_>>();
        assert_eq!(arguments, ["/D", "/C", "start", "", url]);
    }
    for url in [
        "https://127.0.0.1:5179/",
        "http://localhost:5179/",
        "http://127.0.0.1:5179/?x=&start calc",
        "http://127.0.0.1:5179/\" & start calc & \"",
        "http://127.0.0.1:5179/\n",
    ] {
        assert_eq!(
            super::browser_open_command("windows", url)
                .expect_err("only the numeric listener URL is permitted")
                .kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
    assert_eq!(
        super::browser_open_command("unsupported", "http://127.0.0.1:5179/")
            .expect_err("unsupported platform")
            .kind(),
        std::io::ErrorKind::Unsupported
    );
}

#[test]
fn missing_browser_launcher_is_reported_without_failing_the_caller() {
    let command = std::process::Command::new(
        std::env::temp_dir().join(format!("weapp-no-browser-launcher-{}", super::now_ns())),
    );
    let worker = super::spawn_browser_opener(command, "http://127.0.0.1:5179/".into())
        .expect("worker starts independently of the launcher");
    let error = worker
        .join()
        .expect("worker handles the launch failure")
        .expect_err("missing launcher must remain an observable error");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

#[cfg(unix)]
#[test]
fn browser_launcher_runs_off_thread_and_is_reaped_after_failure() {
    use nix::errno::Errno;
    use nix::sys::wait::{waitpid, WaitPidFlag};
    use nix::unistd::Pid;

    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).expect("remove owned opener fixture");
        }
    }
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "weapp-browser-opener-{}-{}",
        std::process::id(),
        super::now_ns()
    )));
    std::fs::create_dir(&fixture.0).expect("create owned opener fixture");
    let pid_file = fixture.0.join("pid");
    let release_file = fixture.0.join("release");
    let mut command = std::process::Command::new("sh");
    command
            .args([
                "-c",
                "printf '%s' \"$$\" > \"$1\"; n=0; while [ ! -f \"$2\" ]; do n=$((n + 1)); if [ \"$n\" -ge 100 ]; then exit 9; fi; sleep 0.01; done; exit 7",
                "weapp-browser-opener-fixture",
            ])
            .arg(&pid_file)
            .arg(&release_file);
    let worker = super::spawn_browser_opener(command, "http://127.0.0.1:5179/".into())
        .expect("start background opener");
    // A synchronous opener would expire its bounded gate and exit 9
    // before this caller could release it. No actual browser is opened.
    std::fs::write(&release_file, b"release").expect("release fake launcher");
    let status = worker
        .join()
        .expect("worker returns")
        .expect("launcher ran");
    assert_eq!(status.code(), Some(7), "preserve the launcher's failure");
    let pid: i32 = std::fs::read_to_string(pid_file)
        .expect("fake launcher pid")
        .parse()
        .expect("numeric pid");
    assert_eq!(
        waitpid(Pid::from_raw(pid), Some(WaitPidFlag::WNOHANG)),
        Err(Errno::ECHILD),
        "the reaper must already have waited for the child"
    );
}

#[test]
fn runtime_errors_are_projected_into_dev_diagnostics() {
    let batch = BridgeBatch::new(vec![
        BridgeEnvelope::request(
            "session-1",
            "api-1",
            op::API_RESULT,
            json!({
                "ok": false,
                "error": {
                    "code": "ERR_PERMISSION_DENIED",
                    "message": "location permission denied"
                }
            }),
        ),
        BridgeEnvelope::request(
            "session-1",
            "api-2",
            op::API_RESULT,
            json!({"ok": true, "result": {"errMsg": "ok"}}),
        ),
    ]);

    assert_eq!(
        runtime_error_diagnostics(&batch),
        vec![(
            "ERR_PERMISSION_DENIED".to_owned(),
            "location permission denied".to_owned()
        )]
    );
}

#[test]
fn failed_network_transfer_completions_stay_out_of_player_diagnostics() {
    let batch = BridgeBatch::new(vec![BridgeEnvelope::event(
        "session-1",
        op::API_RESULT,
        json!({
            "callId": "call-1",
            "name": "wx.connectSocket",
            "ok": false,
            "error": {
                "code": "ERR_INVALID_REQUEST",
                "message": "request failed: connection refused"
            }
        }),
    )]);

    assert!(runtime_error_diagnostics(&batch).is_empty());
}

#[test]
fn development_console_entries_are_read_from_runtime_batches() {
    let batch = BridgeBatch::new(vec![BridgeEnvelope::event(
        "session-1",
        op::EVENT_BATCH,
        json!({"effects":[{"console":{"entries":[{"level":"warn","message":"slow setData"}]}}]}),
    )]);
    let entries = container_simulator::console_entries_from_batch(&batch);
    assert_eq!(
        entries,
        vec![json!({"level":"warn","message":"slow setData"})]
    );
}

#[test]
fn runtime_diagnostic_falls_back_to_error_code_when_message_is_missing() {
    let batch = BridgeBatch::new(vec![BridgeEnvelope::request(
        "session-1",
        "api-1",
        op::API_RESULT,
        json!({"ok": false, "error": {"code": "ERR_ENGINE"}}),
    )]);

    assert_eq!(
        runtime_error_diagnostics(&batch),
        vec![("ERR_ENGINE".to_owned(), "ERR_ENGINE".to_owned())]
    );
}

#[test]
fn asynchronous_engine_errors_share_the_dev_diagnostic_stream() {
    let batch = BridgeBatch::new(vec![BridgeEnvelope::event(
        "session-1",
        op::ERROR,
        json!({"source":"quickjs","errors":[
            {"name":"Error","message":"timer callback failed","stack":"at timer"},
            {"code":"ERR_UNSUPPORTED_CAPABILITY","errMsg":"wx.camera:fail unsupported"}
        ]}),
    )]);
    assert_eq!(
        runtime_error_diagnostics(&batch),
        vec![
            ("ERR_RUNTIME".to_owned(), "timer callback failed".to_owned()),
            (
                "ERR_UNSUPPORTED_CAPABILITY".to_owned(),
                "wx.camera:fail unsupported".to_owned()
            )
        ]
    );
}

#[cfg(feature = "desktop-window")]
#[test]
fn desktop_runtime_error_remains_visible_until_successful_generation() {
    let batch = BridgeBatch::new(vec![BridgeEnvelope::event(
        "desktop-session",
        op::ERROR,
        json!({"errors":[{"message":"timer callback failed"}]}),
    )]);
    let timer_failed = !runtime_error_diagnostics(&batch).is_empty();
    let after_timer = super::desktop_error_status(false, false, timer_failed);
    assert!(after_timer, "timer errors must mark the native title");
    assert!(
        super::desktop_error_status(after_timer, false, false),
        "an ordinary frame or build-start event cannot hide the error"
    );
    assert!(
        !super::desktop_error_status(after_timer, true, false),
        "a successful generation clears the old error"
    );
    assert!(
        super::desktop_error_status(after_timer, true, timer_failed),
        "an accepted generation with startup errors still displays error"
    );
}

#[cfg(feature = "desktop-window")]
#[test]
fn desktop_input_errors_reach_shared_web_diagnostics_and_window_status() {
    let surface = WebSurface::localhost(0).expect("bind shared surface");
    let handle = surface.handle();
    let batch = BridgeBatch::new(vec![
        BridgeEnvelope::request(
            "desktop-session",
            "pointer-1",
            op::EVENT_BATCH,
            json!({"ok":false,"error":{
                "code":"ERR_ENGINE", "message":"pointer handler failed"
            }}),
        ),
        BridgeEnvelope::event(
            "desktop-session",
            op::ERROR,
            json!({"errors":[{"message":"component handler failed"}]}),
        ),
    ]);
    assert!(super::publish_desktop_batch(
        &Some(handle.clone()),
        7,
        batch
    ));
    let state = handle.state();
    let diagnostics = state["diagnostics"].as_array().expect("diagnostics");
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0]["revision"], 7);
    assert_eq!(diagnostics[0]["phase"], "runtime");
    assert_eq!(diagnostics[0]["code"], "ERR_ENGINE");
    assert_eq!(diagnostics[1]["message"], "component handler failed");
    assert!(!super::publish_desktop_batch(
        &Some(handle),
        7,
        BridgeBatch::new(Vec::new())
    ));
    assert!(super::publish_desktop_batch(
        &None,
        7,
        BridgeBatch::new(vec![BridgeEnvelope::event(
            "desktop-session",
            op::ERROR,
            json!({"errors":[{"message":"standalone desktop failed"}]}),
        )])
    ));
}

#[test]
fn desktop_physical_input_uses_current_density_without_changing_wheel_units() {
    let physical = json!({"type":"tap","x":180,"y":240,"detail":{"x":180,"y":240},"button":0});
    for scale in [1.0, 1.5, 2.0, 3.0, 4.0] {
        let mut event = physical.clone();
        super::desktop_event_to_logical(&mut event, (scale, scale)).unwrap();
        assert_eq!(event["x"], 180.0 / scale);
        assert_eq!(event["y"], 240.0 / scale);
        assert_eq!(event["detail"]["x"], 180.0 / scale);
        assert_eq!(event["detail"]["y"], 240.0 / scale);
        assert_eq!(event["button"], 0);
    }
    // Both events use the same saved physical cursor after changing density.
    let mut before = physical.clone();
    let mut after = physical.clone();
    super::desktop_event_to_logical(&mut before, (1.0, 1.0)).unwrap();
    super::desktop_event_to_logical(&mut after, (2.0, 2.0)).unwrap();
    assert_eq!(before["x"], 180.0);
    assert_eq!(after["x"], 90.0);
    for mode in [0, 1, 2] {
        let mut wheel =
            json!({"type":"wheel","x":180,"y":240,"deltaX":-8,"deltaY":20,"deltaMode":mode});
        super::desktop_event_to_logical(&mut wheel, (2.0, 2.0)).unwrap();
        assert_eq!(wheel["x"], 90.0);
        assert_eq!(wheel["y"], 120.0);
        assert_eq!(wheel["deltaX"], if mode == 0 { -4.0 } else { -8.0 });
        assert_eq!(wheel["deltaY"], if mode == 0 { 10.0 } else { 20.0 });
        assert_eq!(wheel["deltaMode"], mode);
    }
    let mut keyboard = json!({"type":"keydown","key":"a","target":"root"});
    let original = keyboard.clone();
    super::desktop_event_to_logical(&mut keyboard, (2.0, 2.0)).unwrap();
    assert_eq!(keyboard, original);
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut event = physical.clone();
        assert!(super::desktop_event_to_logical(&mut event, (scale, scale)).is_err());
        assert_eq!(event, physical);
    }
}

#[test]
fn cli_engine_experiment_is_limited_to_local_native_sessions() {
    use super::dev_project_engine;
    use std::net::{IpAddr, Ipv4Addr};

    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let expected = if cfg!(all(
        feature = "experiment-v8-default",
        any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows"
        )
    )) {
        EngineKind::V8
    } else {
        EngineKind::Quickjs
    };
    assert_eq!(super::LOCAL_CLI_ENGINE, expected);
    for (surface, renderer, software) in [
        ("desktop", "auto", false),
        ("both", "skia", false),
        ("web", "skia", false),
        ("web", "auto", true),
    ] {
        let select = |engine, host, installed| {
            dev_project_engine(engine, host, installed, surface, renderer, software)
        };
        assert_eq!(select(None, loopback, false), expected);
        assert_eq!(select(None, loopback, true), EngineKind::Quickjs);
        assert_eq!(
            select(None, IpAddr::V4(Ipv4Addr::UNSPECIFIED), false),
            EngineKind::Quickjs
        );
        assert_eq!(
            select(Some(EngineKind::Quickjs), loopback, false),
            EngineKind::Quickjs
        );
        assert_eq!(select(Some(EngineKind::V8), loopback, true), EngineKind::V8);
    }
    for (surface, renderer) in [("web", "auto"), ("web", "webview"), ("devices", "skia")] {
        assert_eq!(
            dev_project_engine(None, loopback, false, surface, renderer, false),
            EngineKind::Quickjs
        );
    }
}

#[test]
fn cli_engine_rejects_explicit_v8_before_starting_quickjs_only_modes() {
    for (args, reason) in [
        (
            &["--pack", "."][..],
            "dev --pack currently requires the QuickJS",
        ),
        (
            &["--project", ".", "--surface", "devices"],
            "native Dev Player requires quickjs",
        ),
        (
            &[
                "--project",
                ".",
                "--web-runtime",
                "browser",
                "--renderer",
                "skia",
            ],
            "pinned quickjs-wasm Worker",
        ),
        (
            &["--project", ".", "--metal-window", "--renderer", "webview"],
            "--metal-window requires",
        ),
    ] {
        let arguments = ["--engine", "v8"]
            .into_iter()
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        let error = super::run_dev_cli(arguments).unwrap_err().to_string();
        assert!(error.contains(reason), "{args:?}: {error}");
    }
}

#[test]
fn engine_flag_is_explicit_and_does_not_fallback() {
    assert_eq!(parse_engine("quickjs").unwrap(), EngineKind::Quickjs);
    assert_eq!(parse_engine("quick-js").unwrap(), EngineKind::Quickjs);
    assert_eq!(parse_engine("v8").unwrap(), EngineKind::V8);
    let error = parse_engine("javascript").unwrap_err().to_string();
    assert!(error.contains("unknown engine javascript"));
}

#[cfg(feature = "desktop-window")]
#[test]
fn desktop_shutdown_is_flushed_to_shared_web_surface() {
    use std::io::{ErrorKind, Read, Write};
    use std::net::TcpStream;
    use std::thread;
    use std::time::{Duration, Instant};

    let mut web = Some(WebSurface::localhost(0).expect("bind web surface"));
    let address = web.as_ref().expect("web surface").local_addr();
    let mut client = TcpStream::connect(address).expect("connect SSE client");
    client
        .write_all(b"GET /api/events HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .expect("write SSE request");
    client
        .set_nonblocking(true)
        .expect("set SSE client nonblocking");

    // Accept the request before publishing the terminal event. A newly
    // accepted SSE client starts at the current event tail by design.
    let mut wire = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline && !wire.windows(4).any(|part| part == b"\r\n\r\n") {
        web.as_mut().expect("web surface").poll().expect("poll SSE");
        let mut chunk = [0_u8; 1024];
        match client.read(&mut chunk) {
            Ok(read) => wire.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("SSE header read failed: {error}"),
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(wire.windows(4).any(|part| part == b"\r\n\r\n"));

    publish_desktop_shutdown(&mut web, "signal");
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline
        && !wire
            .windows(b"event: shutdown\n".len())
            .any(|part| part == b"event: shutdown\n")
    {
        web.as_mut()
            .expect("web surface")
            .poll()
            .expect("poll shutdown");
        let mut chunk = [0_u8; 1024];
        match client.read(&mut chunk) {
            Ok(read) => wire.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("SSE shutdown read failed: {error}"),
        }
        thread::sleep(Duration::from_millis(2));
    }
    let text = String::from_utf8_lossy(&wire);
    assert!(
        text.contains("event: shutdown\n"),
        "missing shutdown event: {text}"
    );
    assert!(
        text.contains("\"reason\":\"signal\""),
        "missing shutdown reason: {text}"
    );
}

use super::*;
use container_ir::resolve_wxss_style;
use container_ir::{
    parse_wxml, parse_wxss, AppInfo, CompilerInfo, Component, Integrity, Module, ModuleFormat,
    ModuleScope, Style, StyleScope, Template, ViewScriptModule,
};

include!("async_host_tests.rs");
include!("host_services_tests.rs");
include!("offscreen_text_tests.rs");
include!("tab_bar_tests.rs");

#[test]
fn view_activity_and_template_input_revisions_are_independent() {
    let mut view: ViewState = serde_json::from_value(json!({"revision":7})).unwrap();
    assert_eq!(
        view.template_revision, 0,
        "older serialized View state is accepted"
    );
    view.record_event_batch(2);
    assert_eq!(view.revision, 8);
    assert_eq!(view.event_count, 2);
    assert_eq!(view.template_revision, 0);
    view.invalidate_template();
    assert_eq!(view.revision, 9);
    assert_eq!(view.template_revision, 1);
    view.record_patches(&[DataPatch::set("value", json!(1))]);
    assert_eq!(view.revision, 10);
    assert_eq!(view.template_revision, 2);
    assert_eq!(view.pending_patches.len(), 1);
    view.record_event_batch(0);
    assert_eq!((view.revision, view.template_revision), (10, 2));
}

fn manifest() -> ContainerManifestV1 {
    let mut manifest = ContainerManifestV1 {
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "test-commit".into(),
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
    manifest
        .capabilities
        .insert("wx.setStorage".into(), CapabilitySupport::Full);
    manifest
        .capabilities
        .insert("wx.setStorageSync".into(), CapabilitySupport::Full);
    manifest
        .capabilities
        .insert("wx.getStorage".into(), CapabilitySupport::Full);
    manifest
        .capabilities
        .insert("wx.getStorageSync".into(), CapabilitySupport::Full);
    manifest
        .capabilities
        .insert("wx.removeStorage".into(), CapabilitySupport::Full);
    manifest
        .capabilities
        .insert("wx.removeStorageSync".into(), CapabilitySupport::Full);
    manifest
        .capabilities
        .insert("wx.clearStorage".into(), CapabilitySupport::Full);
    manifest
        .capabilities
        .insert("wx.clearStorageSync".into(), CapabilitySupport::Full);
    manifest
        .capabilities
        .insert("wx.timer".into(), CapabilitySupport::Full);
    manifest.capabilities.insert(
        "wx.onNetworkStatusChange".into(),
        CapabilitySupport::Partial,
    );
    manifest
        .capabilities
        .insert("wx.createSelectorQuery".into(), CapabilitySupport::Partial);
    manifest.capabilities.insert(
        "wx.getMenuButtonBoundingClientRect".into(),
        CapabilitySupport::Partial,
    );
    manifest.capabilities.insert(
        "wx.getAppAuthorizeSetting".into(),
        CapabilitySupport::Partial,
    );
    manifest.capabilities.insert(
        "wx.createIntersectionObserver".into(),
        CapabilitySupport::Partial,
    );
    manifest.capabilities.insert(
        "wx.createMediaQueryObserver".into(),
        CapabilitySupport::Partial,
    );
    manifest
        .capabilities
        .insert("wx.createCanvasContext".into(), CapabilitySupport::Partial);
    manifest.capabilities.insert(
        "wx.createInnerAudioContext".into(),
        CapabilitySupport::Partial,
    );
    manifest
        .capabilities
        .insert("wx.createAudioContext".into(), CapabilitySupport::Partial);
    manifest
        .capabilities
        .insert("wx.createCameraContext".into(), CapabilitySupport::Partial);
    manifest
        .capabilities
        .insert("wx.cameraContext".into(), CapabilitySupport::Partial);
    manifest
        .capabilities
        .insert("wx.canvas.draw".into(), CapabilitySupport::Partial);
    manifest.capabilities.insert(
        "wx.createOffscreenCanvas".into(),
        CapabilitySupport::Partial,
    );
    manifest
        .capabilities
        .insert("wx.navigateTo".into(), CapabilitySupport::Partial);
    manifest
        .capabilities
        .insert("wx.request".into(), CapabilitySupport::Partial);
    manifest.refresh_integrity().unwrap();
    manifest
}

fn session() -> Session {
    Session::new(manifest(), SessionConfig::default()).unwrap()
}

fn observation_frame(frame_id: u64) -> RenderFrame {
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 2.0,
        height: 3.0,
    };
    RenderFrame {
        images: BTreeMap::new(),
        frame_id,
        viewport,
        root: RenderNode::new("observed-root", viewport),
    }
}

#[test]
fn passive_page_observation_does_not_allocate_or_manufacture_a_frame() {
    let runtime = session();
    assert!(runtime.accepted_page_observation().is_none());
    assert!(runtime.render_snapshot().is_none());
    let status = runtime.page_render_status();
    assert_eq!(status.mode, PageRenderMode::Raster);
    assert_eq!(status.backend, runtime.renderer_backend());
    assert!(!status.page_object_initialized);
    assert_eq!(status.last_render_ms, 0.0);
    assert!(!status.native_surface);
    assert!(!status.gpu_surface);
    for revision in [0, 1, u64::MAX] {
        assert_eq!(
            runtime
                .render_target_for_revision(revision)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
    }
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    assert!(!runtime.has_metal_context());
    assert!(runtime.renderer_if_initialized().is_none());
}

#[test]
fn accepted_page_observation_borrows_pixels_and_follows_renderer_replacement() {
    let mut runtime = session();
    let mut replacement = SkiaRenderer::new();
    replacement.commit(observation_frame(9001)).unwrap();
    let pixels_ptr = replacement.snapshot_ref().unwrap().pixels.as_ptr();
    let target = replacement.accepted_render_target().unwrap();
    *runtime.renderer_mut() = replacement;
    let frame_ptr = std::ptr::from_ref(runtime.renderer().last_frame().unwrap());
    let observed = runtime.accepted_page_observation().unwrap();
    assert_eq!(std::ptr::from_ref(observed.frame), frame_ptr);
    assert_eq!(observed.snapshot.unwrap().pixels.as_ptr(), pixels_ptr);
    assert_eq!(observed.target, target);
    assert_eq!(observed.render_revision, 1);
    assert_eq!(runtime.render_target_for_revision(1).unwrap(), target);
    assert!(runtime.page_render_status().page_object_initialized);
    // Raster preserves its synchronous legacy presentation contract;
    // passive observations do not change that contract or imply GPU ACK.
    assert!(runtime.is_current_frame_presented());

    // The replacement's accepted state is authoritative, including a
    // different mode and namespace. A fresh replacement alone is empty.
    let mut replacement = SkiaRenderer::new_frame_export_only();
    replacement
        .configure_render_target(observation_frame(7).viewport, 2.0)
        .unwrap();
    replacement.commit(observation_frame(7)).unwrap();
    *runtime.renderer_mut() = replacement;
    let observed = runtime.accepted_page_observation().unwrap();
    assert_eq!(observed.frame.frame_id, 7);
    assert_eq!(
        observed.target,
        RenderTargetSize {
            width: 4,
            height: 6
        }
    );
    assert!(observed.snapshot.is_none());
    assert_eq!(
        runtime.page_render_status().mode,
        PageRenderMode::ExternalFrame
    );
    assert!(!runtime.is_current_frame_presented());
    *runtime.renderer_mut() = SkiaRenderer::new();
    assert!(runtime.accepted_page_observation().is_none());
    assert_eq!(runtime.render_revision(), 0);
    assert!(runtime.page_render_status().page_object_initialized);
    assert!(!runtime.page_render_status().native_surface);
}

#[test]
fn legacy_renderer_borrow_keeps_raster_manual_frame_semantics() {
    let mut runtime = session();
    runtime
        .renderer_mut()
        .commit(observation_frame(9001))
        .unwrap();
    assert!(runtime.is_current_frame_presented());
    assert!(runtime.accepted_page_observation().is_some());
    assert!(runtime.view_document().is_none());
    assert!(!runtime.has_current_skia_scene());
}

#[test]
fn no_page_explicit_commits_keep_external_ack_compatibility_after_legacy_borrow() {
    let mut runtime = Session::new(
        manifest(),
        SessionConfig {
            page_render_mode: PageRenderMode::ExternalFrame,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    runtime.dispatch(request("manual-init", op::APP_INIT, json!({})));
    for frame_id in [9001, 9002] {
        let _ = runtime.renderer_mut();
        assert!(!runtime.is_current_frame_presented());
        let committed = runtime.dispatch(request(
            "manual-commit",
            op::RENDER_COMMIT,
            json!({"frame":observation_frame(frame_id)}),
        ));
        assert_eq!(committed.messages[0].payload["ok"], true);
        assert_eq!(runtime.pending_presentation, Some((None, frame_id, false)));
        let revision = runtime.render_revision();
        assert!(!runtime.is_current_frame_presented());
        runtime.acknowledge_presentation(revision).unwrap();
        assert!(runtime.is_current_frame_presented());
        assert!(runtime
            .acknowledge_presentation(revision)
            .unwrap()
            .messages
            .is_empty());
        assert!(runtime.app_service().pages().current().is_none());
    }
}

#[test]
fn accepted_target_query_keeps_publication_separate_from_staged_density() {
    let mut runtime = Session::new(
        manifest(),
        SessionConfig {
            page_render_mode: PageRenderMode::ExternalFrame,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let frame = observation_frame(9001);
    runtime.renderer_mut().commit(frame.clone()).unwrap();
    let revision = runtime.render_revision();
    let accepted = runtime.render_target_for_revision(revision).unwrap();
    assert_eq!(
        accepted,
        RenderTargetSize {
            width: 2,
            height: 3
        }
    );
    assert_eq!(
        runtime
            .render_target_for_revision(frame.frame_id)
            .unwrap_err()
            .code,
        BridgeErrorCode::Cancelled
    );
    let staged = runtime
        .renderer_mut()
        .configure_render_target(frame.viewport, 2.0)
        .unwrap();
    assert_eq!(
        staged,
        RenderTargetSize {
            width: 4,
            height: 6
        }
    );
    assert_eq!(
        runtime.render_target_for_revision(revision).unwrap(),
        accepted
    );
    let mut invalid = frame.clone();
    invalid.root.opacity = f32::NAN;
    assert!(runtime.renderer_mut().commit(invalid).is_err());
    assert_eq!(
        runtime.render_target_for_revision(revision).unwrap(),
        accepted
    );
    assert!(runtime.render_snapshot().is_some());
    assert!(runtime.capture_render_snapshot().unwrap().is_some());
    assert_eq!(
        runtime.render_target_for_revision(revision).unwrap(),
        accepted
    );
    assert!(runtime
        .accepted_page_observation()
        .unwrap()
        .snapshot
        .is_none());

    runtime.renderer_mut().commit(frame.clone()).unwrap();
    let next = runtime.accepted_page_observation().unwrap();
    assert_eq!(next.frame.frame_id, frame.frame_id);
    assert_eq!(next.render_revision, revision + 1);
    assert_eq!(next.target, staged);
    assert_eq!(
        runtime
            .render_target_for_revision(revision)
            .unwrap_err()
            .code,
        BridgeErrorCode::Cancelled
    );
}

#[test]
fn unverified_render_resources_cannot_be_reused_or_cloned_across_sessions() {
    let bytes = b"unverified".to_vec();
    let mut first = session();
    first.render_blobs = Arc::new(BTreeMap::from([(
        format!("sha256:{}", container_ir::hex_digest(&bytes)),
        bytes,
    )]));
    let payload = json!({"useSessionResources":true});
    let payload = payload.as_object().unwrap();
    assert!(!first.can_reuse_render_resources());
    assert_eq!(
        first.render_resources(payload).unwrap_err().code,
        BridgeErrorCode::Render
    );

    first.render_resources_verified = true;
    assert!(first.can_reuse_render_resources());
    let resources = first.render_resources(payload).unwrap();
    assert!(Arc::ptr_eq(&first.render_blobs, &resources));
    let second = session();
    assert!(!second.can_reuse_render_resources());
    assert_eq!(
        second.render_resources(payload).unwrap_err().code,
        BridgeErrorCode::Render
    );
    assert!(!Arc::ptr_eq(&first.render_blobs, &second.render_blobs));
}

#[test]
fn host_viewport_resize_validates_and_deduplicates_actual_geometry() {
    let mut session = session();
    assert!(session.notify_viewport_resize(320, 640).is_err());
    session.dispatch(request("init", op::APP_INIT, json!({})));
    let changed = session.notify_viewport_resize(320, 640).unwrap();
    assert_eq!(changed.messages[0].payload["type"], "host.resize");
    assert_eq!(session.config().host.window_width, 320);
    assert!(session
        .notify_viewport_resize(320, 640)
        .unwrap()
        .messages
        .is_empty());
    assert!(session.notify_viewport_resize(0, 640).is_err());
    assert_eq!(session.config().host.window_width, 320);
    assert_eq!(session.config().host.window_height, 640);
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn assert_host_viewport_resize_updates_sync_provider_before_page_hook(engine: EngineKind) {
    let source = br#"
            App({});
            Page({data:{calls:0}, onResize: function(event) {
                var window = wx.getWindowInfo();
                this.setData({calls:this.data.calls+1,width:window.windowWidth,height:window.windowHeight,
                    size:event.size,orientation:event.deviceOrientation});
            }});
        "#;
    let mut manifest = manifest();
    manifest
        .capabilities
        .insert("wx.getWindowInfo".into(), CapabilitySupport::Partial);
    manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    manifest.routes.push(container_ir::Route {
        id: "route:home".into(),
        path: "pages/home/index".into(),
        kind: container_ir::RouteKind::Page,
        config: None,
        entry_module: "app.js".into(),
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        manifest,
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app.js", "source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let push = session.dispatch(request(
        "push",
        op::PAGE_PUSH,
        json!({"path":"pages/home/index"}),
    ));
    assert_eq!(push.messages[0].payload["ok"], true);
    let resized = session.notify_viewport_resize(800, 400).unwrap();
    assert!(
        !resized
            .messages
            .iter()
            .any(|message| message.op == op::ERROR),
        "{resized:?}"
    );
    let page = session.app_service().pages().current().unwrap();
    assert_eq!(page.data["calls"], 1);
    assert_eq!(page.data["width"], 800);
    assert_eq!(page.data["height"], 400);
    assert_eq!(
        page.data["size"],
        json!({"windowWidth":800,"windowHeight":400})
    );
    assert_eq!(page.data["orientation"], "landscape");
    assert!(session
        .notify_viewport_resize(800, 400)
        .unwrap()
        .messages
        .is_empty());
    assert_eq!(
        session.app_service().pages().current().unwrap().data["calls"],
        1
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_host_viewport_resize_updates_sync_provider_before_page_hook() {
    assert_host_viewport_resize_updates_sync_provider_before_page_hook(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_host_viewport_resize_updates_sync_provider_before_page_hook() {
    assert_host_viewport_resize_updates_sync_provider_before_page_hook(EngineKind::V8);
}

fn module_manifest(source: &[u8], format: ModuleFormat) -> ContainerManifestV1 {
    let mut manifest = manifest();
    manifest.modules.push(Module {
        id: "module:app".into(),
        sha256: container_ir::hex_digest(source),
        format,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    manifest.refresh_integrity().unwrap();
    manifest
}

fn view_script_manifest(source: &[u8]) -> ContainerManifestV1 {
    let mut manifest = manifest();
    manifest.view_scripts.push(ViewScriptModule {
        id: "wxs:shared/format.wxs".into(),
        sha256: container_ir::hex_digest(source),
        dependencies: Vec::new(),
    });
    manifest.refresh_integrity().unwrap();
    manifest
}

fn assert_view_scripts_never_enter_app_service(engine: EngineKind) {
    let wxs = b"wx.setStorageSync('wxs-executed', true); module.exports = {};";
    let app = b"wx.setStorageSync('app-executed', true); App({});";
    let mut manifest = view_script_manifest(wxs);
    manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(app),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    manifest.refresh_integrity().unwrap();
    let mut runtime = Session::new(
        manifest,
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();

    // A mixed module batch must fail before registering or evaluating
    // even the valid AppService entry that precedes the View script.
    let mixed = runtime
        .load_modules_value(&json!([
            {"id":"module:app.js", "bytes":app.as_slice()},
            {"id":"wxs:shared/format.wxs", "bytes":wxs.as_slice()}
        ]))
        .unwrap_err();
    assert_eq!(mixed.code, BridgeErrorCode::ModuleLoad);
    assert!(runtime.loaded_modules.is_empty());

    let pointer = format!("sha256:{}", container_ir::hex_digest(wxs));
    let response = runtime.dispatch(request(
        "wxs-init",
        op::APP_INIT,
        json!({
            "blobs": {&pointer:wxs.as_slice()},
            "modules":[{"id":"module:app.js", "bytes":app.as_slice()}]
        }),
    ));
    if runtime.engine_provider_available() {
        // Preparing the isolated View registry must not evaluate WXS or
        // expose its source as an AppService module. App initialization
        // remains available until a View document actually calls WXS.
        assert_eq!(response.messages[0].payload["ok"], true);
        assert!(runtime.initialized());
        assert!(runtime.app_launch_invoked);
        assert_eq!(runtime.loaded_modules.len(), 1);
        assert_eq!(
            runtime.app_service.storage().get("app-executed"),
            Some(&json!(true))
        );
        assert_eq!(runtime.app_service.storage().get("wxs-executed"), None);
    } else {
        assert_eq!(response.messages[0].payload["error"]["code"], "ERR_ENGINE");
        assert!(!runtime.initialized());
        assert!(runtime.loaded_modules.is_empty());
        assert!(runtime.app_service.storage().is_empty());
    }
    assert_eq!(runtime.render_blobs.get(&pointer).unwrap().as_slice(), wxs);
    assert!(runtime.skia_backend.renderer.last_frame().is_none());
}

#[test]
fn quickjs_view_scripts_are_verified_without_app_service_execution() {
    assert_view_scripts_never_enter_app_service(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_view_scripts_are_verified_without_app_service_execution() {
    assert_view_scripts_never_enter_app_service(EngineKind::V8);
}

#[test]
fn view_script_sources_require_present_correct_hash_and_utf8_bytes() {
    for (source, supplied) in [
        (b"module.exports = {};".as_slice(), None),
        (
            b"module.exports = {};".as_slice(),
            Some(b"different content".as_slice()),
        ),
        ([255_u8, 254].as_slice(), Some([255_u8, 254].as_slice())),
    ] {
        let mut runtime =
            Session::new(view_script_manifest(source), SessionConfig::default()).unwrap();
        let pointer = format!("sha256:{}", container_ir::hex_digest(source));
        let blobs = supplied
            .map(|bytes| json!({pointer:bytes}))
            .unwrap_or_else(|| json!({}));
        let response = runtime.dispatch(request(
            "invalid-view-source",
            op::APP_INIT,
            json!({"blobs":blobs}),
        ));
        assert_eq!(response.messages[0].payload["error"]["code"], "ERR_RENDER");
        assert!(!runtime.initialized());
        assert!(runtime.render_blobs.is_empty());
        assert!(runtime.loaded_modules.is_empty());
    }
}

#[test]
fn legacy_external_wxs_assets_require_verified_content_before_unsupported() {
    let source = b"wx.setStorageSync('legacy-wxs-executed', true);";
    let pointer = format!("sha256:{}", container_ir::hex_digest(source));
    let mut manifest = manifest();
    manifest.assets.push(container_ir::Asset {
        path: "shared/legacy.wxs".into(),
        sha256: container_ir::hex_digest(source),
        mime: "application/javascript".into(),
        size: source.len() as u64,
    });
    manifest.refresh_integrity().unwrap();
    for (blobs, expected_code) in [
        (json!({}), "ERR_RENDER"),
        (
            json!({&pointer:source.as_slice()}),
            "ERR_UNSUPPORTED_CAPABILITY",
        ),
    ] {
        let mut runtime = Session::new(manifest.clone(), SessionConfig::default()).unwrap();
        let response = runtime.dispatch(request(
            "legacy-external-wxs",
            op::APP_INIT,
            json!({"blobs":blobs}),
        ));
        assert_eq!(response.messages[0].payload["error"]["code"], expected_code);
        assert!(!runtime.initialized());
        assert!(runtime.loaded_modules.is_empty());
        assert!(runtime.app_service.storage().is_empty());
    }
}

fn legacy_wxs_manifest() -> (ContainerManifestV1, String, Vec<u8>) {
    // Keep the declaration under a false branch and inside an unused
    // named template: evaluated output must not hide unsupported source.
    let wxml = parse_wxml(
            "<view wx:if=\"{{false}}\"><template name=\"hidden\"><wxs module=\"format\">module.exports = {};</wxs></template></view><view>safe</view>",
        )
        .unwrap()
        .canonical_json()
        .unwrap();
    let pointer = format!("sha256:{}", container_ir::hex_digest(&wxml));
    let mut manifest = manifest();
    manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: pointer.clone(),
        bindings: Vec::new(),
        wxs_modules: BTreeMap::new(),
    });
    manifest.refresh_integrity().unwrap();
    (manifest, pointer, wxml)
}

#[test]
fn legacy_wxs_is_rejected_before_app_init_and_component_evaluation() {
    let (manifest, pointer, wxml) = legacy_wxs_manifest();
    let mut runtime = Session::new(manifest, SessionConfig::default()).unwrap();
    let response = runtime.dispatch(request(
        "legacy-wxs-init",
        op::APP_INIT,
        json!({"blobs": {&pointer:&wxml}}),
    ));
    assert_eq!(
        response.messages[0].payload["error"]["code"],
        "ERR_UNSUPPORTED_CAPABILITY"
    );
    assert!(!runtime.initialized());
    let blobs = BTreeMap::from([(pointer, wxml)]);
    assert_eq!(
        runtime.component_templates(&blobs).unwrap_err().code,
        BridgeErrorCode::UnsupportedCapability
    );
    runtime.render_blobs = Arc::new(blobs);
    assert_eq!(
        runtime.prepare_page_components(PageId(1)).unwrap_err().code,
        BridgeErrorCode::UnsupportedCapability
    );
    assert!(runtime.component_pages.is_empty());
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[test]
fn compiled_view_registry_is_validated_before_appservice_startup() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../conformance/fixtures/isolated-view-render/golden-program.json"
    ))
    .unwrap();
    let original: ContainerManifestV1 =
        serde_json::from_value(fixture["manifest"].clone()).unwrap();
    let original_blobs: BTreeMap<String, Vec<u8>> = fixture["blobs"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(hash, source)| {
            (
                format!("sha256:{hash}"),
                source.as_str().unwrap().as_bytes().to_vec(),
            )
        })
        .collect();
    for engine in [
        #[cfg(feature = "quickjs-native")]
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native")]
        EngineKind::V8,
    ] {
        for invalid in [
            "missing-expression",
            "invalid-executable",
            "missing-ast",
            "tampered-ast",
        ] {
            let mut manifest = original.clone();
            let mut blobs = original_blobs.clone();
            let document = &mut manifest.view_compilation.as_mut().unwrap().documents[0];
            match invalid {
                "missing-expression" => document.expressions.clear(),
                "invalid-executable" => {
                    let bytes = b"(".to_vec();
                    let hash = container_ir::hex_digest(&bytes);
                    document.expressions[0].executable_sha256 = hash.clone();
                    blobs.insert(format!("sha256:{hash}"), bytes);
                }
                "missing-ast" => {
                    blobs.remove(&document.wxml_ast);
                }
                "tampered-ast" => {
                    blobs.insert(document.wxml_ast.clone(), b"{}".to_vec());
                }
                _ => unreachable!(),
            }
            manifest.refresh_integrity().unwrap();
            let modules = manifest
                .modules
                .iter()
                .map(|module| {
                    json!({
                        "id": module.id,
                        "bytes": original_blobs[&format!("sha256:{}", module.sha256)],
                    })
                })
                .collect::<Vec<_>>();
            let mut runtime = Session::new(
                manifest,
                SessionConfig {
                    engine,
                    ..SessionConfig::default()
                },
            )
            .unwrap();
            let response = runtime.dispatch(request(
                invalid,
                op::APP_INIT,
                json!({
                    "blobs": blobs, "modules": modules,
                }),
            ));
            assert_eq!(
                response.messages[0].payload["ok"], false,
                "{engine:?}/{invalid}"
            );
            assert!(!runtime.initialized(), "{engine:?}/{invalid}");
            assert!(
                runtime.loaded_modules.is_empty(),
                "AppService evaluated for {engine:?}/{invalid}"
            );
            assert!(!runtime.app_launch_invoked);
            assert!(runtime.app_service.storage().is_empty());
        }
    }
}

#[test]
fn legacy_wxs_render_rejection_retains_the_previous_frame() {
    let (manifest, pointer, wxml) = legacy_wxs_manifest();
    let mut runtime = Session::new(manifest, SessionConfig::default()).unwrap();
    let initialized = runtime.dispatch(request("init", op::APP_INIT, json!({})));
    assert_eq!(initialized.messages[0].payload["ok"], true);
    commit_pointer_input_test_frame(&mut runtime);
    let previous = runtime.skia_backend.renderer.last_frame().unwrap().clone();
    let response = runtime.dispatch(request(
        "legacy-wxs-render",
        op::RENDER_COMMIT,
        json!({
            "templateId":"template:pages/index/index.wxml", "frameId":2,
            "blobs": {pointer:wxml}
        }),
    ));
    assert_eq!(
        response.messages[0].payload["error"]["code"],
        "ERR_UNSUPPORTED_CAPABILITY"
    );
    assert_eq!(
        runtime.skia_backend.renderer.last_frame().unwrap(),
        &previous
    );
    assert_eq!(runtime.view.last_frame_id, Some(1));
    assert!(runtime.component_pages.is_empty());
}

#[test]
fn v8_selection_requires_the_native_provider_feature() {
    let config = SessionConfig {
        engine: EngineKind::V8,
        ..SessionConfig::default()
    };
    let result = Session::new(manifest(), config);
    #[cfg(feature = "v8-native")]
    {
        let session = result.expect("v8-native must construct a V8 session");
        assert!(session.engine_provider_available());
    }
    #[cfg(not(feature = "v8-native"))]
    {
        assert!(matches!(
            result,
            Err(SessionError::EngineUnavailable {
                engine: EngineKind::V8
            })
        ));
    }
}

#[test]
fn init_reports_provider_availability_without_fallback() {
    let mut session = session();
    let batch = session.dispatch(request("provider", op::APP_INIT, json!({})));
    assert_eq!(
        batch.messages[0].payload["engineProviderAvailable"],
        cfg!(feature = "quickjs-native")
    );
}

#[test]
fn provider_capabilities_negotiate_with_manifest_and_can_i_use() {
    let mut app_manifest = manifest();
    app_manifest
        .capabilities
        .insert("wx.getSystemInfoSync".into(), CapabilitySupport::Full);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request("provider-capabilities", op::APP_INIT, json!({})));
    assert_eq!(
        init.messages[0].payload["capabilities"]["wx.getSystemInfoSync"],
        "partial"
    );
    let query = session.dispatch(request(
        "capability-query",
        op::API_CALL,
        json!({"name": "wx.canIUse", "capability": "wx.getSystemInfoSync"}),
    ));
    assert_eq!(query.messages[0].payload["result"], true);
    assert_eq!(query.messages[0].payload["support"], "partial");
}

#[test]
fn launch_options_are_session_state_and_sync_api_uses_app_init_value() {
    let mut app_manifest = manifest();
    app_manifest
        .capabilities
        .insert("wx.getLaunchOptionsSync".into(), CapabilitySupport::Partial);
    app_manifest
        .capabilities
        .insert("wx.getEnterOptionsSync".into(), CapabilitySupport::Partial);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
            "launch-options-init",
            op::APP_INIT,
            json!({"launchOptions": {"path": "pages/home/index", "query": {"ref": "share"}, "scene": 1044}}),
        ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let call = session.dispatch(request(
        "launch-options-call",
        op::API_CALL,
        json!({"name": "wx.getLaunchOptionsSync"}),
    ));
    assert_eq!(
        call.messages[0].payload["result"],
        json!({"path": "pages/home/index", "query": {"ref": "share"}, "scene": 1044})
    );
    let enter_call = session.dispatch(request(
        "enter-options-call",
        op::API_CALL,
        json!({"name": "wx.getEnterOptionsSync"}),
    ));
    assert_eq!(
        enter_call.messages[0].payload["result"],
        json!({"path": "pages/home/index", "query": {"ref": "share"}, "scene": 1044})
    );
    let invalid = session.dispatch(request(
        "launch-options-invalid",
        op::APP_INIT,
        json!({"launchOptions": "invalid"}),
    ));
    assert_eq!(invalid.messages[0].payload["ok"], false);
    let after_invalid = session.dispatch(request(
        "launch-options-after-invalid",
        op::API_CALL,
        json!({"name": "wx.getLaunchOptionsSync"}),
    ));
    assert_eq!(
        after_invalid.messages[0].payload["result"],
        json!({"path": "pages/home/index", "query": {"ref": "share"}, "scene": 1044})
    );
}

#[test]
fn module_load_rejects_missing_provider_instead_of_falling_back() {
    let source = b"exports.add = (left, right) => left + right";
    let mut session = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig::default(),
    )
    .unwrap();
    let batch = session.dispatch(request(
            "provider-module",
            op::APP_INIT,
            json!({"modules":[{"id":"module:app","source":"exports.add = (left, right) => left + right"}]}),
        ));
    #[cfg(not(feature = "quickjs-native"))]
    {
        assert_eq!(batch.messages.len(), 1);
        assert_eq!(batch.messages[0].payload["error"]["code"], "ERR_ENGINE");
        assert!(!session.initialized());
        assert!(session.loaded_modules.is_empty());
    }
    #[cfg(feature = "quickjs-native")]
    {
        assert_eq!(batch.messages[0].payload["ok"], true);
        let call = session.dispatch(request(
            "provider-call",
            op::MODULE_CALL,
            json!({"moduleId":"module:app","export":"add","args":[2,3]}),
        ));
        assert_eq!(call.messages[0].payload["result"], json!([5]));
    }
}

#[cfg(not(feature = "quickjs-native"))]
#[test]
fn lazy_module_load_without_provider_preserves_validation_error_precedence() {
    let source = b"exports.answer = 42;";
    let mut session = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig::default(),
    )
    .unwrap();
    let init = session.dispatch(request("headless-init", op::APP_INIT, json!({})));
    assert_eq!(init.messages[0].payload["ok"], true);

    for module in [
        json!({"id":"module:unknown", "source":String::from_utf8_lossy(source)}),
        json!({"id":"module:app", "source":"exports.answer = 43;"}),
    ] {
        let invalid = session.dispatch(request(
            "invalid-lazy-module",
            op::MODULE_LOAD,
            json!({"modules":[module]}),
        ));
        assert_eq!(
            invalid.messages[0].payload["error"]["code"],
            "ERR_MODULE_LOAD"
        );
    }
    let unavailable = session.dispatch(request(
        "valid-lazy-module",
        op::MODULE_LOAD,
        json!({"modules":[{"id":"module:app", "source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(
        unavailable.messages[0].payload["error"]["code"],
        "ERR_ENGINE"
    );
    assert!(session.initialized());
    assert!(session.loaded_modules.is_empty());
    assert_eq!(
        session
            .evaluate_engine_module("module:app")
            .unwrap_err()
            .code,
        BridgeErrorCode::Engine
    );
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn assert_native_module_failures_keep_module_load_code(engine: EngineKind) {
    for (source, format) in [
        (&b"exports.broken = (;"[..], ModuleFormat::Commonjs),
        (&b"{\"broken\":}"[..], ModuleFormat::Json),
    ] {
        let earlier = b"wx.setStorageSync('preflight-side-effect', true);";
        let mut manifest = module_manifest(source, format);
        manifest.modules.push(Module {
            id: "module:aaa".into(),
            sha256: container_ir::hex_digest(earlier),
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::App,
            dependencies: Vec::new(),
        });
        manifest.refresh_integrity().unwrap();
        let mut session = Session::new(
            manifest,
            SessionConfig {
                engine,
                ..SessionConfig::default()
            },
        )
        .unwrap();
        let rejected = session.dispatch(request(
            "invalid-native-module-batch",
            op::APP_INIT,
            json!({"modules":[
                {"id":"module:aaa", "source":String::from_utf8_lossy(earlier)},
                {"id":"module:app", "source":String::from_utf8_lossy(source)}
            ]}),
        ));
        assert_eq!(
            rejected.messages[0].payload["error"]["code"],
            "ERR_MODULE_LOAD"
        );
        assert!(!session.initialized());
        assert!(session.loaded_modules.is_empty());
        assert!(!session
            .app_service()
            .storage()
            .contains_key("preflight-side-effect"));
    }

    // Syntax-valid code can still throw while its root is evaluated.
    let source = b"throw new Error('module-evaluation-failed');";
    let mut session = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let rejected = session.dispatch(request(
        "throwing-native-module",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app", "source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(
        rejected.messages[0].payload["error"]["code"],
        "ERR_MODULE_LOAD"
    );
    assert!(!session.initialized());
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_module_syntax_and_evaluation_errors_keep_module_load_code() {
    assert_native_module_failures_keep_module_load_code(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_module_syntax_and_evaluation_errors_keep_module_load_code() {
    assert_native_module_failures_keep_module_load_code(EngineKind::V8);
}

#[test]
fn canvas_provider_draw_commits_a_real_surface_snapshot() {
    let mut session = session();
    assert!(session.renderer_if_initialized().is_none());
    let init = session.dispatch(request("canvas-init", op::APP_INIT, json!({})));
    assert_eq!(init.messages[0].payload["ok"], true);
    let draw = session.dispatch(request(
        "canvas-draw",
        op::API_CALL,
        json!({
            "name": "wx.canvas.draw",
            "canvasId": "main",
            "width": 2,
            "height": 1,
            "commands": [
                {"op": "setFillStyle", "args": ["#ff0000"]},
                {"op": "fillRect", "args": [0, 0, 1, 1]}
            ]
        }),
    ));
    assert_eq!(draw.messages[0].payload["ok"], true);
    assert_eq!(draw.messages[0].payload["result"]["surface"]["width"], 2);
    let snapshot = session
        .canvas_snapshot("main")
        .expect("canvas surface committed");
    assert_eq!(
        (snapshot.frame_id, snapshot.width, snapshot.height),
        (1, 2, 1)
    );
    assert_eq!(&snapshot.pixels, &[255, 0, 0, 255, 0, 0, 0, 0]);
    assert!(session.renderer_if_initialized().is_none());
    assert_eq!(session.render_revision(), 0);
    assert!(session.accepted_page_observation().is_none());
    assert!(!session.page_render_status().page_object_initialized);
    assert!(session.render_target_for_revision(1).is_err());
}

#[test]
fn esm_multiline_named_import_parser_accepts_portable_game_style() {
    let parsed = parse_esm_import_statement(
            "import {\n  computeTalentsStatus,\n  computeUseableProp,\n  randomProp\n} from '../../utils/liferestart/data/dataUtils.js';",
            "module:test.js",
        )
        .expect("parser should not reject multiline import")
        .expect("import declaration");
    assert_eq!(parsed.named.len(), 3);
    assert_eq!(
        parsed.specifier,
        "../../utils/liferestart/data/dataUtils.js"
    );
}

#[test]
fn esm_multiline_import_is_not_flushed_on_ok_none_continuation_lines() {
    let source = br#"import {
  computeTalentsStatus,
  computeUseableProp,
  randomProp
} from './data.js';
export const answer = () => randomProp(computeUseableProp(computeTalentsStatus()));"#;
    let output = transpile_esm_to_commonjs(source, "module:property.js", |specifier| {
        assert_eq!(specifier, "./data.js");
        Ok("module:data.js".into())
    })
    .expect("multiline import should transpile");
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("const computeTalentsStatus ="));
    assert!(output.contains("const computeUseableProp ="));
    assert!(output.contains("const randomProp ="));
    assert!(!output.contains("import {"));
}

#[test]
fn esm_default_export_accepts_compact_array_expression() {
    let output =
        transpile_esm_to_commonjs(b"export default[{\"value\":1}]", "module:data.js", |_| {
            Err(BridgeError::invalid("unexpected dependency"))
        })
        .expect("compact default export should transpile");
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("module.exports.default = [{\"value\":1}]"));
}

#[test]
fn canvas_lifetime_survives_presentation_reload_and_resets_with_a_new_session(
) -> Result<(), Box<dyn std::error::Error>> {
    let config = SessionConfig {
        browser_view_enabled: true,
        renderer_override: Some(container_ir::RendererProfile::WebView),
        page_render_mode: container_render_skia::PageRenderMode::ExternalFrame,
        ..SessionConfig::default()
    };
    let mut runtime = Session::new(manifest(), config.clone())?;
    let init = runtime.dispatch(request("canvas-lifetime-init", op::APP_INIT, json!({})));
    assert_eq!(init.messages[0].payload["ok"], true);
    let response = runtime.dispatch(request(
        "canvas-lifetime-draw",
        op::API_CALL,
        json!({
            "name":"wx.canvas.draw", "canvasId":"retained", "width":1, "height":1,
            "commands":[{"op":"setFillStyle","args":["red"]},{"op":"fillRect","args":[0,0,1,1]}],
        }),
    ));
    assert_eq!(response.messages[0].payload["ok"], true);
    let before = runtime.canvas_snapshot("retained");
    assert!(before.is_some());
    assert!(runtime.renderer_if_initialized().is_none());
    let sequence = runtime.canvas_frame_sequence;
    let mut replacement = runtime.manifest().clone();
    replacement.assets.push(container_ir::Asset {
        path: "development.txt".into(),
        sha256: container_ir::hex_digest(b""),
        mime: "text/plain".into(),
        size: 0,
    });
    replacement.refresh_integrity()?;
    runtime.replace_manifest(replacement.clone())?;
    assert_eq!(runtime.canvas_snapshot("retained"), before);
    assert_eq!(runtime.canvas_frame_sequence, sequence);
    assert!(runtime.renderer_if_initialized().is_none());
    let restarted = Session::new(replacement, config)?;
    assert!(restarted.canvas_snapshot("retained").is_none());
    assert_eq!(restarted.canvas_frame_sequence, 0);
    assert!(restarted.renderer_if_initialized().is_none());
    Ok(())
}

#[cfg(feature = "quickjs-native")]
#[test]
fn esm_module_load_supports_static_exports_without_silent_commonjs_fallback() {
    let source = b"export const add = (left, right) => left + right;";
    let mut session = Session::new(
        module_manifest(source, ModuleFormat::Esm),
        SessionConfig::default(),
    )
    .unwrap();
    let init = session.dispatch(request(
        "esm-init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let call = session.dispatch(request(
        "esm-call",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"add","args":[4,9]}),
    ));
    assert_eq!(call.messages[0].payload["result"], json!([13]));
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn esm_dependency_manifest(app_source: &[u8], dep_source: &[u8]) -> ContainerManifestV1 {
    let mut manifest = manifest();
    manifest.app.entry_module = "app.js".into();
    manifest.modules.extend([
        Module {
            id: "module:app.js".into(),
            sha256: container_ir::hex_digest(app_source),
            format: ModuleFormat::Esm,
            scope: ModuleScope::App,
            dependencies: vec!["module:dep.js".into()],
        },
        Module {
            id: "module:dep.js".into(),
            sha256: container_ir::hex_digest(dep_source),
            format: ModuleFormat::Esm,
            scope: ModuleScope::App,
            dependencies: Vec::new(),
        },
    ]);
    manifest.refresh_integrity().unwrap();
    manifest
}

#[cfg(feature = "quickjs-native")]
#[test]
fn esm_imports_and_re_exports_are_loaded_in_dependency_order() {
    let dep = br#"
            export const answer = 41;
            export function plus(value) { return value + 1; }
            export default plus;
        "#;
    let app = br#"
            import plus, { answer as value } from "./dep.js";
            export { plus as increment } from "./dep.js";
            export const evaluate = (input) => plus(input) + value;
        "#;
    let mut session =
        Session::new(esm_dependency_manifest(app, dep), SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "esm-dependency-init",
        op::APP_INIT,
        json!({
            "modules": [
                {"id": "module:app.js", "source": String::from_utf8_lossy(app)},
                {"id": "module:dep.js", "source": String::from_utf8_lossy(dep)}
            ]
        }),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    assert_eq!(init.messages[0].payload["loadedModules"], 2);
    let evaluate = session.dispatch(request(
        "esm-import-call",
        op::MODULE_CALL,
        json!({"moduleId":"module:app.js","export":"evaluate","args":[1]}),
    ));
    assert_eq!(evaluate.messages[0].payload["result"], json!([43]));
    let increment = session.dispatch(request(
        "esm-re-export-call",
        op::MODULE_CALL,
        json!({"moduleId":"module:app.js","export":"increment","args":[4]}),
    ));
    assert_eq!(increment.messages[0].payload["result"], json!([5]));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn esm_default_import_without_named_clause_is_supported() {
    let dep = br#"export default 41;"#;
    let app = br#"import value from './dep.js'; export const answer = () => value + 1;"#;
    let mut session =
        Session::new(esm_dependency_manifest(app, dep), SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "esm-default-init",
        op::APP_INIT,
        json!({
            "modules": [
                {"id": "module:app.js", "source": String::from_utf8_lossy(app)},
                {"id": "module:dep.js", "source": String::from_utf8_lossy(dep)}
            ]
        }),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let call = session.dispatch(request(
        "esm-default-call",
        op::MODULE_CALL,
        json!({"moduleId":"module:app.js","export":"answer","args":[]}),
    ));
    assert_eq!(call.messages[0].payload["result"], json!([42]));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn esm_multiline_default_class_export_is_evaluated_outside_declaration() {
    let dep = br#"export default class Ready {
  value() { return 42; }
}"#;
    let app = br#"import Ready from './dep.js';
export const answer = () => new Ready().value();"#;
    let mut session =
        Session::new(esm_dependency_manifest(app, dep), SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "esm-default-class-init",
        op::APP_INIT,
        json!({
            "modules": [
                {"id":"module:app.js", "source":String::from_utf8_lossy(app)},
                {"id":"module:dep.js", "source":String::from_utf8_lossy(dep)}
            ]
        }),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let call = session.dispatch(request(
        "esm-default-class-call",
        op::MODULE_CALL,
        json!({"moduleId":"module:app.js","export":"answer","args":[]}),
    ));
    assert_eq!(call.messages[0].payload["result"], json!([42]));
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_uses_the_same_static_esm_dependency_contract() {
    let dep = br#"export const answer = 41; export function plus(value) { return value + 1; }"#;
    let app = br#"import { answer, plus } from './dep.js'; export const evaluate = (input) => plus(input) + answer;"#;
    let mut session = Session::new(
        esm_dependency_manifest(app, dep),
        SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "v8-esm-init",
        op::APP_INIT,
        json!({
            "modules": [
                {"id": "module:app.js", "source": String::from_utf8_lossy(app)},
                {"id": "module:dep.js", "source": String::from_utf8_lossy(dep)}
            ]
        }),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let call = session.dispatch(request(
        "v8-esm-call",
        op::MODULE_CALL,
        json!({"moduleId":"module:app.js","export":"evaluate","args":[1]}),
    ));
    assert_eq!(call.messages[0].payload["result"], json!([43]));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn esm_export_star_is_rejected_with_module_load_error() {
    let dep = br#"export const answer = 41;"#;
    let app = br#"export * from './dep.js';"#;
    let mut session =
        Session::new(esm_dependency_manifest(app, dep), SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "esm-unsupported-init",
        op::APP_INIT,
        json!({
            "modules": [
                {"id": "module:app.js", "source": String::from_utf8_lossy(app)},
                {"id": "module:dep.js", "source": String::from_utf8_lossy(dep)}
            ]
        }),
    ));
    assert_eq!(init.messages[0].payload["ok"], false);
    assert_eq!(init.messages[0].payload["error"]["code"], "ERR_MODULE_LOAD");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn app_init_executes_registered_app_on_launch_once() {
    let source = br#"App({ onLaunch(options) { return options.scene; } });
            Page({ onLoad(query) { return query.id; }, onShow() { return "shown"; }, onReady() { return "ready"; }, onUnload() { return "gone"; } });"#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "app-init",
        op::APP_INIT,
        json!({
            "launchOptions": {"scene": 1001},
            "modules": [{"id":"module:app.js", "source": String::from_utf8_lossy(source)}]
        }),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    assert_eq!(init.messages[0].payload["appLaunchInvoked"], true);
    assert_eq!(init.messages[0].payload["appLaunchResult"], 1001);
    assert_eq!(init.messages[0].payload["registration"]["app"], true);
    assert_eq!(init.messages[0].payload["registration"]["pages"], 1);

    let pushed = session.dispatch(request(
        "page-push",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index", "query":{"id":7}}),
    ));
    assert_eq!(pushed.messages[0].payload["hooks"]["onLoad"], "7");
    assert_eq!(pushed.messages[0].payload["hooks"]["onShow"], "shown");
    assert_eq!(pushed.messages[0].payload["hooks"]["onReady"], "ready");
    let popped = session.dispatch(request("page-pop", op::PAGE_POP, json!({})));
    assert_eq!(popped.messages[0].payload["hooks"]["onUnload"], "gone");

    let second = session.dispatch(request(
        "app-init-again",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(second.messages[0].payload["appLaunchInvoked"], true);
    assert_eq!(second.messages[0].payload["appLaunchResult"], Value::Null);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_lifecycle_hooks_and_event_batch_call_registered_page_methods() {
    let source = br#"
            App({
                onHide() { return "app-hidden"; },
                onShow() { return "app-shown"; }
            });
            Page({
                data: { tapped: 0 },
                onHide() { return "page-hidden"; },
                onShow() { return "page-shown"; },
                onTap(event) {
                    this.setData({ tapped: event.currentTarget.dataset.id });
                    return event.currentTarget.dataset.id;
                }
            });
        "#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    session.dispatch(request(
        "push",
        op::PAGE_PUSH,
        json!({"path": "pages/index/index"}),
    ));

    let hide = session.dispatch(request(
        "hide",
        op::APP_LIFECYCLE,
        json!({"event": "launch"}),
    ));
    assert_eq!(hide.messages[0].payload["hooks"]["onLaunch"], Value::Null);
    let hide = session.dispatch(request(
        "hide-2",
        op::APP_LIFECYCLE,
        json!({"event": "hide"}),
    ));
    assert_eq!(hide.messages[0].payload["hooks"]["onHide"], "app-hidden");
    let show = session.dispatch(request("show", op::APP_LIFECYCLE, json!({"event": "show"})));
    assert_eq!(show.messages[0].payload["hooks"]["onShow"], "app-shown");

    let event = session.dispatch(request(
        "tap",
        op::EVENT_BATCH,
        json!({
            "events": [{
                "type": "tap",
                "target": "button",
                "path": ["root", "button"],
                "handler": "onTap",
                "pageIndex": 0,
                "dataset": {"id": 7},
                "detail": {"x": 1}
            }]
        }),
    ));
    assert_eq!(event.messages[0].payload["hooks"][0][0]["result"], 7);
    assert_eq!(
        session.app_service().pages().current().unwrap().data["tapped"],
        7
    );
    assert!(event
        .messages
        .iter()
        .any(|message| message.op == op::EVENT_BATCH));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_event_batch_applies_stop_propagation_and_prevent_default() {
    let source = br#"
            Page({
                onRoot(event) { return event.defaultPrevented; },
                onPanel(event) { return event.defaultPrevented; },
                onButton(event) {
                    event.preventDefault();
                    event.stopPropagation();
                    return { defaultPrevented: event.defaultPrevented, cancelBubble: event.cancelBubble };
                }
            });
        "#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "event-control-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    session.dispatch(request(
        "event-control-page",
        op::PAGE_PUSH,
        json!({"path": "pages/index/index"}),
    ));
    let event = session.dispatch(request(
        "event-control-dispatch",
        op::EVENT_BATCH,
        json!({"events": [{
            "type": "tap",
            "target": "button",
            "path": ["root", "panel", "button"],
            "capture": true,
            "bubbles": true,
            "handlers": {"root": "onRoot", "panel": "onPanel", "button": "onButton"},
            "pageIndex": 0
        }]}),
    ));
    assert_eq!(
        event.messages[0].payload["dispatches"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        event.messages[0].payload["hooks"][0][2]["propagationStopped"],
        true
    );
    assert_eq!(event.messages[0].payload["hooks"][0][2]["dispatchIndex"], 2);
    assert_eq!(
        event.messages[0].payload["hooks"][0][2]["result"]["defaultPrevented"],
        true
    );
    assert_eq!(
        event.messages[0].payload["hooks"][0][2]["result"]["cancelBubble"],
        true
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_app_show_listener_receives_lifecycle_options() {
    let source = br#"
            wx.onAppShow(function(options) { globalThis.__scene = options.scene; });
            App({ onShow(options) { return options.scene; } });
        "#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest
        .capabilities
        .insert("wx.onAppShow".into(), CapabilitySupport::Full);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "listener-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let launch = session.dispatch(request(
        "listener-launch",
        op::APP_LIFECYCLE,
        json!({"event": "launch"}),
    ));
    assert_eq!(launch.messages[0].payload["ok"], true);
    assert_eq!(launch.messages[0].payload["hooks"]["onShow"], 1001);
    let hide = session.dispatch(request(
        "listener-hide",
        op::APP_LIFECYCLE,
        json!({"event": "hide"}),
    ));
    assert_eq!(hide.messages[0].payload["ok"], true);
    let show = session.dispatch(request(
        "listener-show",
        op::APP_LIFECYCLE,
        json!({"event": "show", "options": {"scene": 1007}}),
    ));
    assert_eq!(show.messages[0].payload["hooks"]["onShow"], 1007);
    assert!(show.messages.iter().any(|message| {
        message.op == op::EVENT_BATCH
            && message.payload["effects"]
                .as_array()
                .is_some_and(|effects| {
                    effects.iter().any(|effect| {
                        effect["events"].as_array().is_some_and(|events| {
                            events.iter().any(|event| event["type"] == "app.listener")
                        })
                    })
                })
    }));
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_component_bridge_mount_update_unmount_preserves_lifecycle_and_properties() {
    let source = br#"
            Component({
                data: { count: 0 },
                properties: { title: { type: String, value: 'default' } },
                observers: { 'title, count': function(title, count) { this.observed = [title, count]; } },
                lifetimes: {
                    created() { this.createdMarker = true; },
                    attached() { this.attachedMarker = true; },
                    ready() { this.readyMarker = true; },
                    detached() { this.detachedMarker = true; }
                }
            });
        "#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        app_manifest,
        SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "component-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let mount = session.dispatch(request(
        "component-mount",
        op::COMPONENT_MOUNT,
        json!({"componentIndex": 0, "properties": {"title": "first", "count": 1}}),
    ));
    assert_eq!(mount.messages[0].payload["ok"], true);
    assert_eq!(
        mount.messages[0].payload["instance"]["snapshot"]["lifecycle"],
        json!(["created", "attached", "ready"])
    );
    assert_eq!(
        mount.messages[0].payload["instance"]["snapshot"]["properties"]["title"],
        "first"
    );
    let update = session.dispatch(request(
        "component-update",
        op::COMPONENT_UPDATE,
        json!({"componentIndex": 0, "properties": {"title": "second", "count": 2}}),
    ));
    assert_eq!(
        update.messages[0].payload["instance"]["changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(update.messages.iter().any(|message| {
        message.op == op::EVENT_BATCH
            && message.payload["effects"]
                .as_array()
                .is_some_and(|effects| {
                    effects.iter().any(|effect| {
                        effect["events"].as_array().is_some_and(|events| {
                            events
                                .iter()
                                .any(|event| event["type"] == "component.property.patch")
                        })
                    })
                })
    }));
    let unmount = session.dispatch(request(
        "component-unmount",
        op::COMPONENT_UNMOUNT,
        json!({"componentIndex": 0}),
    ));
    assert_eq!(
        unmount.messages[0].payload["instance"]["snapshot"]["lifecycle"],
        json!(["created", "attached", "ready", "detached"])
    );
    assert_eq!(
        unmount.messages[0].payload["instance"]["snapshot"]["mounted"],
        false
    );
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_lifecycle_hooks_and_event_batch_call_registered_page_methods() {
    let source = br#"
            Page({
                data: { tapped: 0 },
                onReady() { return "ready"; },
                onTap(event) {
                    this.setData({ tapped: event.currentTarget.dataset.id });
                    return event.currentTarget.dataset.id;
                }
            });
        "#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        app_manifest,
        SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "v8-event-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let page = session.dispatch(request(
        "v8-event-page",
        op::PAGE_PUSH,
        json!({"path": "pages/index/index"}),
    ));
    assert_eq!(page.messages[0].payload["hooks"]["onReady"], "ready");
    let event = session.dispatch(request(
        "v8-event-tap",
        op::EVENT_BATCH,
        json!({"events": [{
            "type": "tap",
            "target": "button",
            "handler": "onTap",
            "pageIndex": 0,
            "dataset": {"id": 7},
            "detail": {"x": 1}
        }]}),
    ));
    assert_eq!(event.messages[0].payload["hooks"][0][0]["result"], 7);
    assert_eq!(event.messages[0].payload["hooks"][0][0]["phase"], "target");
    assert_eq!(session.view().pending_patches[0].path, "tapped");
    assert_eq!(session.view().pending_patches[0].value, Some(json!(7)));
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_event_batch_applies_stop_propagation_and_prevent_default() {
    let source = br#"
            Page({
                onRoot(event) { return event.defaultPrevented; },
                onPanel(event) { return event.defaultPrevented; },
                onButton(event) {
                    event.preventDefault();
                    event.stopPropagation();
                    return { defaultPrevented: event.defaultPrevented, cancelBubble: event.cancelBubble };
                }
            });
        "#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        app_manifest,
        SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "v8-event-control-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    session.dispatch(request(
        "v8-event-control-page",
        op::PAGE_PUSH,
        json!({"path": "pages/index/index"}),
    ));
    let event = session.dispatch(request(
        "v8-event-control-dispatch",
        op::EVENT_BATCH,
        json!({"events": [{
            "type": "tap",
            "target": "button",
            "path": ["root", "panel", "button"],
            "capture": true,
            "bubbles": true,
            "handlers": {"root": "onRoot", "panel": "onPanel", "button": "onButton"},
            "pageIndex": 0
        }]}),
    ));
    assert_eq!(
        event.messages[0].payload["dispatches"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        event.messages[0].payload["hooks"][0][2]["propagationStopped"],
        true
    );
    assert_eq!(event.messages[0].payload["hooks"][0][2]["dispatchIndex"], 2);
    assert_eq!(
        event.messages[0].payload["hooks"][0][2]["result"]["defaultPrevented"],
        true
    );
    assert_eq!(
        event.messages[0].payload["hooks"][0][2]["result"]["cancelBubble"],
        true
    );
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_app_show_listener_receives_lifecycle_options() {
    let source = br#"
            wx.onAppShow(function(options) { globalThis.__scene = options.scene; });
            App({ onShow(options) { return options.scene; } });
        "#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest
        .capabilities
        .insert("wx.onAppShow".into(), CapabilitySupport::Full);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        app_manifest,
        SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "v8-listener-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let launch = session.dispatch(request(
        "v8-listener-launch",
        op::APP_LIFECYCLE,
        json!({"event": "launch"}),
    ));
    assert_eq!(launch.messages[0].payload["ok"], true);
    assert_eq!(launch.messages[0].payload["hooks"]["onShow"], 1001);
    let hide = session.dispatch(request(
        "v8-listener-hide",
        op::APP_LIFECYCLE,
        json!({"event": "hide"}),
    ));
    assert_eq!(hide.messages[0].payload["ok"], true);
    let show = session.dispatch(request(
        "v8-listener-show",
        op::APP_LIFECYCLE,
        json!({"event": "show", "options": {"scene": 1007}}),
    ));
    assert_eq!(show.messages[0].payload["hooks"]["onShow"], 1007);
    assert!(show.messages.iter().any(|message| {
        message.op == op::EVENT_BATCH
            && message.payload["effects"]
                .as_array()
                .is_some_and(|effects| {
                    effects.iter().any(|effect| {
                        effect["events"].as_array().is_some_and(|events| {
                            events.iter().any(|event| event["type"] == "app.listener")
                        })
                    })
                })
    }));
}

#[cfg(feature = "v8-native")]
#[test]
fn module_load_and_call_use_v8_when_selected() {
    let source = b"exports.add = (left, right) => left + right";
    let mut session = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
            "v8-init",
            op::APP_INIT,
            json!({"modules":[{"id":"module:app","source":"exports.add = (left, right) => left + right"}]}),
        ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let call = session.dispatch(request(
        "v8-call",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"add","args":[7,8]}),
    ));
    assert_eq!(call.messages[0].payload["result"], json!([15]));
}

fn request(id: &str, operation: &str, payload: Value) -> BridgeEnvelope {
    BridgeEnvelope::request("session-1", id, operation, payload)
}

#[test]
fn init_loads_manifest_and_emits_diagnostic() {
    let mut session = session();
    let batch = session.dispatch(request("r1", op::APP_INIT, json!({})));
    assert_eq!(batch.messages.len(), 2);
    assert!(session.initialized());
    assert_eq!(batch.messages[0].kind, EnvelopeKind::Response);
    assert_eq!(batch.messages[1].op, op::DIAGNOSTIC);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_component_bridge_mount_update_unmount_preserves_lifecycle_and_properties() {
    let source = br#"
            Component({
                data: { count: 0 },
                properties: { title: { type: String, value: 'default' } },
                observers: { 'title, count': function(title, count) { this.observed = [title, count]; } },
                lifetimes: {
                    created() { this.createdMarker = true; },
                    attached() { this.attachedMarker = true; },
                    ready() { this.readyMarker = true; },
                    detached() { this.detachedMarker = true; }
                }
            });
        "#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "component-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let mount = session.dispatch(request(
        "component-mount",
        op::COMPONENT_MOUNT,
        json!({"componentIndex": 0, "properties": {"title": "first", "count": 1}}),
    ));
    assert_eq!(mount.messages[0].payload["ok"], true);
    assert_eq!(
        mount.messages[0].payload["instance"]["snapshot"]["lifecycle"],
        json!(["created", "attached", "ready"])
    );
    assert_eq!(
        mount.messages[0].payload["instance"]["snapshot"]["properties"]["title"],
        "first"
    );
    let update = session.dispatch(request(
        "component-update",
        op::COMPONENT_UPDATE,
        json!({"componentIndex": 0, "properties": {"title": "second", "count": 2}}),
    ));
    assert_eq!(
        update.messages[0].payload["instance"]["changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(update.messages.iter().any(|message| {
        message.op == op::EVENT_BATCH
            && message.payload["effects"]
                .as_array()
                .is_some_and(|effects| {
                    effects.iter().any(|effect| {
                        effect["events"].as_array().is_some_and(|events| {
                            events
                                .iter()
                                .any(|event| event["type"] == "component.property.patch")
                        })
                    })
                })
    }));
    let unmount = session.dispatch(request(
        "component-unmount",
        op::COMPONENT_UNMOUNT,
        json!({"componentIndex": 0}),
    ));
    assert_eq!(
        unmount.messages[0].payload["instance"]["snapshot"]["lifecycle"],
        json!(["created", "attached", "ready", "detached"])
    );
    assert_eq!(
        unmount.messages[0].payload["instance"]["snapshot"]["mounted"],
        false
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_set_data_effect_updates_bound_page_state() {
    let source =
        br#"App({}); Page({ data: { count: 0 }, onLoad() { this.setData({ count: 2 }); } });"#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.routes.push(container_ir::Route {
        id: "route:pages/index/index".into(),
        path: "pages/index/index".into(),
        kind: container_ir::RouteKind::Page,
        config: None,
        entry_module: "pages/index/index.js".into(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    let result = session.dispatch(request(
        "push",
        op::PAGE_PUSH,
        json!({"path": "pages/index/index"}),
    ));
    assert_eq!(result.messages[0].payload["ok"], true);
    assert_eq!(
        session.app_service().pages().current().unwrap().data["count"],
        2
    );
    assert!(session
        .view()
        .pending_patches
        .iter()
        .any(|patch| patch.path == "count"));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_provider_api_resolves_callbacks_and_applies_set_data() {
    let source = br#"App({}); Page({ data: { status: 0 }, onLoad() { wx.request({ url: 'https://example.test/data', success: (result) => this.setData({ status: result.statusCode }) }); } });"#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    session.dispatch(request(
        "push",
        op::PAGE_PUSH,
        json!({"path": "pages/index/index"}),
    ));
    assert_eq!(
        session.app_service().pages().current().unwrap().data["status"],
        200
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_offscreen_canvas_draw_commits_isolated_surface_snapshot() {
    let source = br#"App({}); exports.draw = function() {
            const canvas = wx.createOffscreenCanvas({ type: '2d', width: 3, height: 2 });
            const ctx = canvas.getContext('2d');
            ctx.fillStyle = '#00ff00';
            ctx.fillRect(1, 0, 2, 1);
            return ctx.draw();
        };"#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "offscreen-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let draw = session.dispatch(request(
        "offscreen-draw",
        op::MODULE_CALL,
        json!({"moduleId": "module:app.js", "export": "draw", "args": []}),
    ));
    assert_eq!(draw.messages[0].payload["ok"], true);
    let snapshot = session
        .canvas_snapshot("__offscreen_1")
        .expect("offscreen surface committed");
    assert_eq!((snapshot.width, snapshot.height), (3, 2));
    assert!(session.renderer_if_initialized().is_none());
    assert_eq!(session.render_revision(), 0);
    assert_eq!(
        &snapshot.pixels[0..16],
        &[0, 0, 0, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 0, 0, 0]
    );
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_offscreen_canvas_draw_commits_isolated_surface_snapshot() {
    let source = br#"App({}); exports.draw = function() {
            const canvas = wx.createOffscreenCanvas({ type: '2d', width: 3, height: 2 });
            const ctx = canvas.getContext('2d');
            ctx.fillStyle = '#00ff00';
            ctx.fillRect(1, 0, 2, 1);
            return ctx.draw();
        };"#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let config = SessionConfig {
        engine: EngineKind::V8,
        ..SessionConfig::default()
    };
    let mut session = Session::new(app_manifest, config).unwrap();
    let init = session.dispatch(request(
        "offscreen-init-v8",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let draw = session.dispatch(request(
        "offscreen-draw-v8",
        op::MODULE_CALL,
        json!({"moduleId": "module:app.js", "export": "draw", "args": []}),
    ));
    assert_eq!(draw.messages[0].payload["ok"], true);
    let snapshot = session
        .canvas_snapshot("__offscreen_1")
        .expect("offscreen surface committed");
    assert_eq!((snapshot.width, snapshot.height), (3, 2));
    assert!(session.renderer_if_initialized().is_none());
    assert_eq!(session.render_revision(), 0);
    assert_eq!(
        &snapshot.pixels[0..16],
        &[0, 0, 0, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 0, 0, 0]
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_canvas_context_draw_crosses_provider_once_per_frame() {
    let source = br#"App({}); Page({}); exports.draw = function() {
            const ctx = wx.createCanvasContext('main');
            ctx.fillStyle = '#f00';
            ctx.fillRect(0, 0, 10, 20);
            return ctx.draw();
        };"#;
    let mut app_manifest = manifest();
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "canvas-init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let draw = session.dispatch(request(
        "canvas-draw",
        op::MODULE_CALL,
        json!({"moduleId": "module:app.js", "export": "draw", "args": []}),
    ));
    assert_eq!(draw.messages[0].payload["ok"], true);
    assert!(draw.messages.iter().any(|message| {
        message.op == op::EVENT_BATCH
            && message.payload["effects"]
                .as_array()
                .is_some_and(|effects| {
                    effects.iter().any(|effect| {
                        effect["events"].as_array().is_some_and(|events| {
                            events.iter().any(|event| event["name"] == "wx.canvas.draw")
                        })
                    })
                })
    }));
}

#[test]
fn lifecycle_and_navigation_use_core_primitives() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let lifecycle = session.dispatch(request("l", op::APP_LIFECYCLE, json!({"event":"launch"})));
    assert_eq!(lifecycle.messages[0].payload["state"], "Active");
    let navigation = session.dispatch(request(
        "p",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index","query":{"id":7}}),
    ));
    assert_eq!(
        navigation.messages[0].payload["page"]["path"],
        "pages/index/index"
    );
    assert_eq!(
        session.app_service().pages().current().unwrap().query["id"],
        "7"
    );
    let pop = session.dispatch(request("x", op::PAGE_POP, json!({})));
    assert_eq!(pop.messages[0].payload["page"]["path"], "pages/index/index");
}

#[test]
fn page_replace_unbinds_the_disposed_registration() {
    let mut app_manifest = manifest();
    app_manifest.routes.extend([
        container_ir::Route {
            id: "route:first".into(),
            path: "pages/first/index".into(),
            kind: container_ir::RouteKind::Page,
            config: None,
            entry_module: "pages/first/index.js".into(),
        },
        container_ir::Route {
            id: "route:second".into(),
            path: "pages/second/index".into(),
            kind: container_ir::RouteKind::Page,
            config: None,
            entry_module: "pages/second/index.js".into(),
        },
    ]);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("init", op::APP_INIT, json!({})));

    let first = session.dispatch(request(
        "first",
        op::PAGE_PUSH,
        json!({"path":"pages/first/index"}),
    ));
    let first_id = first.messages[0].payload["pageId"]
        .as_u64()
        .map(PageId)
        .expect("page.push returns a page id");
    let second = session.dispatch(request(
        "second",
        op::PAGE_REPLACE,
        json!({"path":"pages/second/index"}),
    ));
    let second_id = second.messages[0].payload["pageId"]
        .as_u64()
        .map(PageId)
        .expect("page.replace returns a page id");

    assert_ne!(first_id, second_id);
    assert!(!session.page_bindings.values().any(|id| *id == first_id));
    assert!(session.page_bindings.values().any(|id| *id == second_id));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_relaunch_unloads_page_stack_from_top_to_bottom() {
    let source = br#"
            globalThis.__unloadLog = [];
            App({});
            Page({ onUnload() { globalThis.__unloadLog.push('first'); } });
            Page({ onUnload() { globalThis.__unloadLog.push('second'); } });
            Page({});
            exports.readLog = () => globalThis.__unloadLog;
        "#;
    let mut app_manifest = manifest();
    app_manifest
        .capabilities
        .insert("wx.reLaunch".into(), CapabilitySupport::Partial);
    app_manifest.routes.extend([
        container_ir::Route {
            id: "route:first".into(),
            path: "pages/first/index".into(),
            kind: container_ir::RouteKind::Page,
            config: None,
            entry_module: "pages/first/index.js".into(),
        },
        container_ir::Route {
            id: "route:second".into(),
            path: "pages/second/index".into(),
            kind: container_ir::RouteKind::Page,
            config: None,
            entry_module: "pages/second/index.js".into(),
        },
        container_ir::Route {
            id: "route:target".into(),
            path: "pages/target/index".into(),
            kind: container_ir::RouteKind::Page,
            config: None,
            entry_module: "pages/target/index.js".into(),
        },
    ]);
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app.js","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    session.dispatch(request(
        "first",
        op::PAGE_PUSH,
        json!({"path":"pages/first/index"}),
    ));
    session.dispatch(request(
        "second",
        op::PAGE_PUSH,
        json!({"path":"pages/second/index"}),
    ));

    let relaunched = session.dispatch(request(
        "relaunch",
        op::API_CALL,
        json!({"name":"wx.reLaunch","url":"pages/target/index"}),
    ));
    assert_eq!(relaunched.messages[0].payload["ok"], true);
    let log = session.dispatch(request(
        "log",
        op::MODULE_CALL,
        json!({"moduleId":"module:app.js","export":"readLog","args":[]}),
    ));
    assert_eq!(
        log.messages[0].payload["result"],
        json!(["second", "first"])
    );
}

#[test]
fn block_wxml_container_is_flattened_before_layout_and_hit_testing() {
    let ast = parse_wxml(
        r#"<block wx:if="{{visible}}"><view id="child"><text>hello</text></view></block>"#,
    )
    .unwrap();
    let evaluated = container_ir::evaluate_wxml(&ast, &json!({"visible": true})).unwrap();
    let nodes = wxml_nodes_to_render(
        &evaluated.nodes,
        &WxssIr::default(),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
        "",
        &[],
    )
    .unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, "child");
    assert_eq!(nodes[0].tag.as_deref(), Some("view"));
    assert_eq!(nodes[0].children[0].tag.as_deref(), Some("text"));
}

#[test]
fn keyed_wx_for_projects_identity_into_stable_render_paths() {
    let ast = parse_wxml(
            r#"<view wx:for="{{items}}" wx:for-item="item" wx:key="id"><text>{{item.label}}</text></view>"#,
        )
        .unwrap();
    let render = |items| {
        let evaluated = container_ir::evaluate_wxml(&ast, &json!({"items": items})).unwrap();
        wxml_nodes_to_render(
            &evaluated.nodes,
            &WxssIr::default(),
            Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            "",
            &[],
        )
        .unwrap()
    };
    let first = render(json!([
        {"id": "a", "label": "first"},
        {"id": "b", "label": "second"}
    ]));
    let reordered = render(json!([
        {"id": "b", "label": "second"},
        {"id": "a", "label": "first"}
    ]));

    assert_eq!(
        first
            .iter()
            .map(|node| node.key.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("a"), Some("b")]
    );
    assert_eq!(
        reordered
            .iter()
            .map(|node| node.key.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("b"), Some("a")]
    );
    // The generated identity follows the key, so a host can reconcile the
    // same item after a reorder instead of tearing down a positional node.
    assert_eq!(first[0].id, reordered[1].id);
    assert_eq!(first[1].id, reordered[0].id);
}

#[test]
fn keyed_multi_root_templates_keep_render_ids_across_reorder() {
    let ast = parse_wxml(r#"<template name="pair"><text>{{label}}</text><view>{{label}}</view></template><template wx:for="{{rows}}" wx:key="id" is="pair" data="{{item}}"/>"#).unwrap();
    let render = |rows| {
        let evaluated = container_ir::evaluate_wxml_with_templates(
            &ast,
            &json!({"rows":rows}),
            &BTreeMap::new(),
        )
        .unwrap();
        wxml_nodes_to_render(
            &evaluated.nodes,
            &WxssIr::default(),
            Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            "",
            &[],
        )
        .unwrap()
    };
    let first = render(json!([{"id":"a","label":"A"},{"id":"b","label":"B"}]));
    let reordered = render(json!([{"id":"b","label":"B"},{"id":"a","label":"A"}]));
    assert_eq!(first.len(), 4, "transparent blocks add no layout node");
    for (before, after) in [(0, 2), (1, 3), (2, 0), (3, 1)] {
        assert_eq!(first[before].id, reordered[after].id);
    }
    assert_ne!(first[0].id, first[1].id, "roots retain distinct identities");
}

#[test]
fn independent_repeat_sites_keep_unique_stable_render_ids() {
    let ast = parse_wxml(
        r#"<view wx:for="{{left}}" wx:key="*this"/><view wx:for="{{right}}" wx:key="*this"/>"#,
    )
    .unwrap();
    let render = |items| {
        let evaluated =
            container_ir::evaluate_wxml(&ast, &json!({"left":items,"right":items})).unwrap();
        wxml_nodes_to_render(
            &evaluated.nodes,
            &WxssIr::default(),
            Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            "",
            &[],
        )
        .unwrap()
    };
    let first = render(json!(["a", "b"]));
    let reordered = render(json!(["b", "a"]));
    assert_eq!(
        first
            .iter()
            .map(|node| &node.id)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4,
    );
    assert_eq!(first[0].key, first[2].key, "public keys remain unchanged");
    for (before, after) in [(0, 1), (1, 0), (2, 3), (3, 2)] {
        assert_eq!(first[before].id, reordered[after].id);
    }
}

#[test]
fn keyed_path_encoding_cannot_impersonate_another_scope_or_nested_path() {
    let outer = keyed_wxml_path_segment(Some("repeat"), "outer");
    let inner = keyed_wxml_path_segment(Some("repeat"), "inner");
    let delimiter_key = keyed_wxml_path_segment(Some("repeat"), "outer).key(inner");
    assert_ne!(delimiter_key, format!("{outer}.{inner}"));
    assert_ne!(
        keyed_wxml_path_segment(Some("a"), "bc"),
        keyed_wxml_path_segment(Some("ab"), "c"),
    );
    assert_ne!(
        keyed_wxml_path_segment(Some("a.b"), "c"),
        format!("{}.c", keyed_wxml_path_segment(Some("a"), "b")),
    );
    assert_ne!(
        keyed_wxml_path_segment(Some("first"), "😀.key(x)"),
        keyed_wxml_path_segment(Some("second"), "😀.key(x)"),
    );
    assert_eq!(
        keyed_wxml_path_segment(None, "old"),
        keyed_wxml_path_segment(Some("legacy"), "old"),
    );
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn expression_subset_matches_native_engine(engine: EngineKind) {
    let data = json!({"a":2,"b":3,"same":{"x":1},"other":{"x":1},"rows":[{"label":"A"},{"label":"B"}],"index":0,"column":"label"});
    let expressions = [
        "10-3-2",
        "24/4/2",
        "-a+b",
        "!a&&b",
        "[]?'yes':'no'",
        "({})?'yes':'no'",
        "null==undefined",
        "null===undefined",
        "missing===undefined",
        "'2'==2",
        "'2'===2",
        "same===same",
        "same===other",
        "rows[index+1][column]",
        "false&&(1/0)",
        "true?7:(1/0)",
        "(0/0)||7",
        "false==[]",
        "[1]==1",
        "'😀'.length",
        "'2'<10",
        "'2'<'10'",
        "({p:same}).p===same",
        "([...rows])[0]===rows[0]",
        "-0",
        "1e21",
        "1e-7",
        "'𐀀'<'\u{e000}'",
    ];
    let source = format!(
            "exports.expected=function(){{const {{a,b,same,other,rows,index,column}}={data};const missing=undefined;return [{}].map(value=>value==null?'':String(value));}};",
            expressions.join(",")
        );
    let mut session = Session::new(
        module_manifest(source.as_bytes(), ModuleFormat::Commonjs),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":source}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let result = session.dispatch(request(
        "expected",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"expected"}),
    ));
    assert_eq!(result.messages[0].payload["ok"], true);
    let expected = result.messages[0].payload["result"].as_array().unwrap();
    assert_eq!(expressions.len(), expected.len());
    for (expression, expected) in expressions.into_iter().zip(expected) {
        // Text AST isolates expression semantics from XML escaping.
        let ast = container_ir::WxmlAst {
            nodes: vec![WxmlNode::Text {
                value: format!("{{{{{expression}}}}}"),
                bindings: vec![expression.into()],
                lexical_origin: None,
            }],
            ..Default::default()
        };
        let rendered = container_ir::evaluate_wxml(&ast, &data).unwrap();
        let WxmlNode::Text { value, .. } = &rendered.nodes[0] else {
            panic!("text expected")
        };
        assert_eq!(
            value,
            expected.as_str().unwrap(),
            "{engine:?}: {expression}"
        );
    }
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_wxml_expression_subset_matches_native_engine() {
    expression_subset_matches_native_engine(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_wxml_expression_subset_matches_native_engine() {
    expression_subset_matches_native_engine(EngineKind::V8);
}

#[test]
fn manifest_render_defaults_to_current_page_data_without_overriding_explicit_data() {
    let wxml = parse_wxml("<text id=\"label\">{{label}}</text>")
        .unwrap()
        .canonical_json()
        .unwrap();
    let hash = container_ir::hex_digest(&wxml);
    let mut manifest = manifest();
    manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: format!("sha256:{hash}"),
        bindings: vec!["label".into()],
        wxs_modules: Default::default(),
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("init", op::APP_INIT, json!({})));
    let payload = json!({"templateId":"template:pages/index/index.wxml", "viewport":{"width":100,"height":50}, "blobs":{format!("sha256:{hash}"):wxml}});
    let render = |session: &mut Session, payload: Value| {
        let result = session.dispatch(request("render-current-data", op::RENDER_COMMIT, payload));
        assert_eq!(result.messages[0].payload["ok"], true);
        session
            .renderer()
            .last_frame()
            .unwrap()
            .query("#label", false)
            .unwrap()[0]
            .children[0]
            .text
            .clone()
            .unwrap()
    };
    assert_eq!(render(&mut session, payload.clone()), "");
    session.dispatch(request(
        "push-first",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index","data":{"label":"first"}}),
    ));
    assert_eq!(render(&mut session, payload.clone()), "first");
    session.dispatch(request(
        "push-second",
        op::PAGE_PUSH,
        json!({"path":"pages/second/index","data":{"label":"second"}}),
    ));
    assert_eq!(render(&mut session, payload.clone()), "second");
    let mut explicit = payload.clone();
    explicit["data"] = json!({"label":"override"});
    assert_eq!(render(&mut session, explicit), "override");
    let mut explicit_empty = payload.clone();
    explicit_empty["data"] = json!({});
    assert_eq!(render(&mut session, explicit_empty), "");
    assert_eq!(render(&mut session, payload.clone()), "second");
    session.dispatch(request("pop-second", op::PAGE_POP, json!({"delta":1})));
    assert_eq!(render(&mut session, payload), "first");
}

#[test]
fn inline_cascade_drives_layout_paint_and_only_supported_color_inherits() {
    let ast = parse_wxml(concat!(
            "<view id=\"parent\" style=\"width:80px;height:50px;background:blue;opacity:.5;color:red\">",
            "<view id=\"child\" style=\"width:10px;height:10px;padding:1px;padding-left:3px\"/>",
            "<view id=\"locked\" style=\"width:30px;height:10px;background:blue;color:green\"/>",
            "<view id=\"initial\" style=\"color:initial\"/>",
            "<view id=\"inherited\" style=\"color:inherit\"/>",
            "</view>"
        )).unwrap();
    let styles = parse_wxss("#locked { width:8px !important; background-color:red !important; } #child { padding-left:9px; }").unwrap();
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle {
        width: Some(100.0),
        height: Some(100.0),
        ..LayoutStyle::default()
    });
    root.children = wxml_nodes_to_render(&ast.nodes, &styles, viewport, "", &[]).unwrap();
    layout_tree(&mut root, viewport);
    let parent = &root.children[0];
    assert_eq!(parent.bounds.width, 80.0);
    assert_eq!(parent.bounds.height, 50.0);
    assert_eq!(parent.opacity, 0.5);
    assert_eq!(parent.background, parse_render_color("blue"));
    let child = &parent.children[0];
    // WXSS width/height are content-box by default: 3+1 horizontal
    // padding and 1+1 vertical padding extend the border rectangle.
    assert_eq!(child.bounds.width, 14.0);
    assert_eq!(child.bounds.height, 12.0);
    assert_eq!(child.style.unwrap().padding.left, 3.0);
    assert_eq!(child.opacity, 1.0);
    assert_eq!(child.background, None);
    assert_eq!(child.foreground, parse_render_color("red"));
    assert_eq!(
        child.computed_style.get("color").map(String::as_str),
        Some("red")
    );
    assert!(!child.computed_style.contains_key("background"));
    assert!(!child.computed_style.contains_key("opacity"));
    let locked = &parent.children[1];
    assert_eq!(locked.bounds.width, 8.0);
    assert_eq!(locked.background, parse_render_color("red"));
    assert_eq!(locked.foreground, parse_render_color("green"));
    assert_eq!(parent.children[2].foreground, parse_render_color("black"));
    assert_eq!(parent.children[3].foreground, parse_render_color("red"));
}

#[test]
fn inline_negative_margin_longhand_controls_geometry_without_negative_padding() {
    let ast = parse_wxml("<view id=\"box\" style=\"width:20px;height:10px;margin:4px;margin-left:-2px;padding:3px;padding-left:-1px\"/>").unwrap();
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle {
        width: Some(100.0),
        height: Some(100.0),
        ..LayoutStyle::default()
    });
    root.children =
        wxml_nodes_to_render(&ast.nodes, &WxssIr::default(), viewport, "", &[]).unwrap();
    layout_tree(&mut root, viewport);
    let node = &root.children[0];
    assert_eq!(node.bounds.x, -2.0);
    assert_eq!(node.bounds.y, 4.0);
    assert_eq!(node.style.unwrap().margin.left, -2.0);
    assert_eq!(node.style.unwrap().padding.left, 3.0);
    assert_eq!(
        node.computed_style.get("margin-left").map(String::as_str),
        Some("-2px")
    );
    assert!(root
        .hit_test(0.0, 5.0)
        .is_some_and(|target| target.id == "box"));
    assert!(root
        .hit_test(25.0, 5.0)
        .is_some_and(|target| target.id == "root"));
}

#[test]
fn border_inheritance_uses_computed_width_and_resolves_box_sizing_globals() {
    let ast = parse_wxml(concat!(
            "<view id=\"parent\" style=\"width:80px;box-sizing:border-box;border:5px none green;color:red\">",
            "<view id=\"inherited\" style=\"width:20px;height:10px;padding:2px;border-width:inherit;border-style:solid;border-color:inherit;box-sizing:inherit\"/>",
            "<view id=\"initial\" style=\"width:20px;height:10px;padding:2px;border:2px solid;box-sizing:initial\"/>",
            "<view id=\"unset\" style=\"width:20px;height:10px;padding:2px;border:unset;box-sizing:unset\"/>",
            "</view>"
        )).unwrap();
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle::default());
    root.children =
        wxml_nodes_to_render(&ast.nodes, &WxssIr::default(), viewport, "", &[]).unwrap();
    layout_tree(&mut root, viewport);
    let children = &root.children[0].children;
    let inherited = &children[0];
    assert_eq!(inherited.bounds.width, 20.0);
    assert_eq!(inherited.style.unwrap().border_insets(), EdgeInsets::ZERO);
    assert_eq!(inherited.computed_style["border-top-width"], "0px");
    assert_eq!(
        inherited.computed_style["border-top-color"],
        "rgb(0, 128, 0)"
    );
    assert_eq!(inherited.computed_style["box-sizing"], "border-box");
    assert_eq!(children[1].bounds.width, 28.0);
    assert_eq!(children[1].computed_style["box-sizing"], "content-box");
    assert_eq!(
        children[1].computed_style["border-top-color"],
        "rgb(255, 0, 0)"
    );
    assert_eq!(children[2].bounds.width, 24.0);
    assert_eq!(children[2].computed_style["box-sizing"], "content-box");
    assert_eq!(children[2].computed_style["border-top-style"], "none");
}

#[test]
fn unmanaged_wxml_text_does_not_invent_event_targets_through_visible_overflow() {
    let ast = parse_wxml("<view id=\"panel\" style=\"width:40px;height:30px\"><text id=\"label\" style=\"height:10px\">Hi</text></view>").unwrap();
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle {
        width: Some(viewport.width),
        height: Some(viewport.height),
        ..LayoutStyle::default()
    });
    root.children =
        wxml_nodes_to_render(&ast.nodes, &WxssIr::default(), viewport, "", &[]).unwrap();
    layout_tree(&mut root, viewport);
    let label = &root.children[0].children[0];
    let anonymous = &label.children[0];
    assert!(
        anonymous.bounds.height > label.bounds.height,
        "the painted text really overflows the host"
    );
    assert!(
        !anonymous.hit_testable,
        "anonymous text is absent from public WXML event nodes"
    );
    assert_eq!(
        root.hit_test(5.0, 5.0).map(|node| node.id.as_str()),
        Some("label")
    );
    assert_eq!(
        root.hit_test(5.0, 15.0).map(|node| node.id.as_str()),
        Some("panel")
    );
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn assert_bound_inline_styles_reach_real_layout_pixels_selectors_and_events(engine: EngineKind) {
    let source = br#"Page({
            data:{width:20,color:'red',opacity:1,layer:3,pad:0,textColor:'blue',taps:0},
            onTap(){this.setData({width:40,color:'blue',opacity:0.5,layer:9,pad:2,textColor:'red',taps:this.data.taps+1});}
        });
        exports.query=function(){
            const query=wx.createSelectorQuery();
            query.select('#panel').boundingClientRect();
            query.select('#panel').fields({computedStyle:['width','height','background-color','opacity','z-index','padding-left','color']});
            query.select('#child').fields({computedStyle:['color','background-color','opacity']});
            query.exec(values=>globalThis.__styleResults=values);
        };
        exports.read=function(){return {values:globalThis.__styleResults};};"#;
    let wxml = parse_wxml(concat!(
            "<view id=\"panel\" class=\"panel\" bindtap=\"onTap\" style=\"width:{{width}}px;height:20px;background-color:{{color}};opacity:{{opacity}};z-index:{{layer}};padding:0px;padding-left:{{pad}}px;color:{{textColor}}\">",
            "<text id=\"child\" style=\"height:10px\">Hi</text></view>"
        )).unwrap().canonical_json().unwrap();
    let wxss = parse_wxss(
        ".panel { width:90px; height:30px; background:green; opacity:.2; z-index:0; color:green; }",
    )
    .unwrap()
    .canonical_json()
    .unwrap();
    let wxml_hash = container_ir::hex_digest(&wxml);
    let wxss_hash = container_ir::hex_digest(&wxss);
    let mut manifest = module_manifest(source, ModuleFormat::Commonjs);
    manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: format!("sha256:{wxml_hash}"),
        bindings: vec![],
        wxs_modules: Default::default(),
    });
    manifest.styles.push(Style {
        id: "style:pages/index/index.wxss".into(),
        wxss_ir: format!("sha256:{wxss_hash}"),
        scope: StyleScope::Page,
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        manifest,
        SessionConfig {
            engine,
            // This integration path validates style, layout, selector,
            // and event behavior rather than the production View budget.
            view_execution: ViewExecutionPolicy {
                batch_timeout_ms: 2_000,
            },
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "inline-init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let push = session.dispatch(request(
        "inline-push",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index"}),
    ));
    assert_eq!(push.messages[0].payload["ok"], true);
    let render_payload = json!({
        "templateId":"template:pages/index/index.wxml", "frameId":1,
        "viewport":{"width":100,"height":50},
        "blobs":{format!("sha256:{wxml_hash}"):wxml, format!("sha256:{wxss_hash}"):wxss}
    });
    for (
        revision,
        expected_width,
        expected_color,
        expected_opacity,
        expected_layer,
        expected_pad,
        inherited_color,
    ) in [
        (1, 20.0, "red", "1", "3", "0px", "blue"),
        (2, 40.0, "blue", "0.5", "9", "2px", "red"),
    ] {
        let commit = session.dispatch(request(
            "inline-render",
            op::RENDER_COMMIT,
            render_payload.clone(),
        ));
        assert_eq!(
            commit.messages[0].payload["ok"], true,
            "{engine:?}: {commit:?}"
        );
        let frame = session.renderer().last_frame().unwrap();
        let panel = frame.query("#panel", false).unwrap()[0];
        let outer_width = expected_width + if revision == 2 { 2.0 } else { 0.0 };
        assert_eq!(panel.bounds.width, outer_width);
        assert_eq!(panel.bounds.height, 20.0);
        assert_eq!(panel.background, parse_render_color(expected_color));
        assert_eq!(panel.opacity.to_string(), expected_opacity);
        assert_eq!(panel.z_index.to_string(), expected_layer);
        assert_eq!(
            panel.children[0].foreground,
            parse_render_color(inherited_color)
        );
        assert!(frame
            .root
            .hit_test(outer_width - 1.0, 15.0)
            .is_some_and(|node| node.id == "panel"));
        let snapshot = session.renderer().snapshot().unwrap();
        let pixel = |x: usize, y: usize| &snapshot.pixels[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4];
        if revision == 1 {
            assert_eq!(pixel(15, 15), &[255, 0, 0, 255]);
            assert_eq!(pixel(35, 15), &[0, 0, 0, 0]);
        } else {
            assert_eq!(pixel(35, 15), &[0, 0, 128, 128]);
            assert_eq!(pixel(45, 15), &[0, 0, 0, 0]);
        }
        let query = session.dispatch(request(
            "inline-query",
            op::MODULE_CALL,
            json!({"moduleId":"module:app","export":"query"}),
        ));
        assert_eq!(query.messages[0].payload["ok"], true);
        let read = session.dispatch(request(
            "inline-read",
            op::MODULE_CALL,
            json!({"moduleId":"module:app","export":"read"}),
        ));
        assert_eq!(read.messages[0].payload["ok"], true, "{read:?}");
        // JsEngine::call exposes a ValueBatch: a top-level JS array is
        // the batch itself. The fixture returns an object to retain an
        // unambiguous named slot for its three SelectorQuery results.
        let values = &read.messages[0].payload["result"][0]["values"];
        assert_eq!(values.as_array().map(Vec::len), Some(3), "{read:?}");
        assert_eq!(values[0]["width"], outer_width);
        assert_eq!(values[0]["height"], 20.0);
        assert_eq!(values[1]["width"], format!("{expected_width}px"));
        assert_eq!(values[1]["height"], "20px");
        assert_eq!(values[1]["background-color"], expected_color);
        assert_eq!(values[1]["opacity"], expected_opacity);
        assert_eq!(values[1]["z-index"], expected_layer);
        assert_eq!(values[1]["padding-left"], expected_pad);
        assert_eq!(values[1]["color"], inherited_color);
        assert_eq!(values[2]["color"], inherited_color);
        assert_eq!(values[2]["background-color"], "");
        assert_eq!(values[2]["opacity"], "");
        if revision == 1 {
            let tap = session.dispatch(request(
                "inline-tap",
                op::EVENT_BATCH,
                json!({"events":[{"type":"tap","x":15.0,"y":15.0}]}),
            ));
            assert_eq!(tap.messages[0].payload["ok"], true);
            let data = &session.app_service().pages().current().unwrap().data;
            assert_eq!(data["width"], 40);
            assert_eq!(data["taps"], 1);
        }
    }
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_bound_inline_styles_reach_layout_pixels_selectors_and_events() {
    assert_bound_inline_styles_reach_real_layout_pixels_selectors_and_events(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_bound_inline_styles_reach_layout_pixels_selectors_and_events() {
    assert_bound_inline_styles_reach_real_layout_pixels_selectors_and_events(EngineKind::V8);
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn flex_page_state_selector_storage_and_rejection_conformance(engine: EngineKind) {
    let source = br#"Page({data:{weight:1,order:0,taps:0},onTap(){
            this.setData({weight:3,taps:this.data.taps+1});
            wx.setStorageSync('flex-weight',this.data.weight);
        }});
        exports.inspect=function(){const q=wx.createSelectorQuery();
            q.selectAll('.item').boundingClientRect();
            q.exec(values=>wx.setStorageSync('flex-rects',values[0]));
        };"#;
    let wxml = parse_wxml(concat!(
            "<view id=\"row\" style=\"display:flex;width:300px;height:30px\">",
            "<view id=\"first\" class=\"item\" bindtap=\"onTap\" style=\"flex:{{weight}};min-width:0;order:{{order}};background:red\"/>",
            "<view id=\"second\" class=\"item\" style=\"flex:2;min-width:0;background:blue\"/></view>"
        )).unwrap().canonical_json().unwrap();
    let pointer = format!("sha256:{}", container_ir::hex_digest(&wxml));
    let mut manifest = module_manifest(source, ModuleFormat::Commonjs);
    manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: pointer.clone(),
        bindings: vec![],
        wxs_modules: Default::default(),
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        manifest,
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    for (id, operation, payload) in [
        (
            "flex-init",
            op::APP_INIT,
            json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
        ),
        (
            "flex-push",
            op::PAGE_PUSH,
            json!({"path":"pages/index/index"}),
        ),
    ] {
        let response = session.dispatch(request(id, operation, payload));
        assert_eq!(response.messages[0].payload["ok"], true, "{response:?}");
    }
    let render_payload = json!({"templateId":"template:pages/index/index.wxml", "viewport":{"width":300,"height":60}, "blobs":{pointer:wxml}});
    for (revision, first_width, second_width) in [(1, 100.0, 200.0), (2, 180.0, 120.0)] {
        let mut payload = render_payload.clone();
        payload["frameId"] = json!(revision);
        let commit = session.dispatch(request("flex-render", op::RENDER_COMMIT, payload));
        assert_eq!(
            commit.messages[0].payload["ok"], true,
            "{engine:?}: {commit:?}"
        );
        let frame = session.renderer().last_frame().unwrap();
        let first = frame.query("#first", false).unwrap()[0];
        let second = frame.query("#second", false).unwrap()[0];
        assert!((first.bounds.width - first_width).abs() < 0.001);
        assert!((second.bounds.width - second_width).abs() < 0.001);
        assert!((second.bounds.x - first_width).abs() < 0.001);
        assert_eq!(
            frame
                .root
                .hit_test(first_width - 1.0, 15.0)
                .map(|node| node.id.as_str()),
            Some("first")
        );
        let inspect = session.dispatch(request(
            "flex-inspect",
            op::MODULE_CALL,
            json!({"moduleId":"module:app","export":"inspect"}),
        ));
        assert_eq!(inspect.messages[0].payload["ok"], true, "{inspect:?}");
        let stored = session.app_service().storage().get("flex-rects").unwrap();
        assert_eq!(stored[0]["id"], "first");
        assert!((stored[0]["width"].as_f64().unwrap() - f64::from(first_width)).abs() < 0.001);
        assert_eq!(stored[1]["id"], "second");
        if revision == 1 {
            let tap = session.dispatch(request(
                "flex-tap",
                op::EVENT_BATCH,
                json!({"events":[{"type":"tap","x":50.0,"y":15.0}]}),
            ));
            assert_eq!(tap.messages[0].payload["ok"], true, "{tap:?}");
            assert_eq!(
                session.app_service().pages().current().unwrap().data["weight"],
                3
            );
            assert_eq!(
                session.app_service().pages().current().unwrap().data["taps"],
                1
            );
            assert_eq!(
                session.app_service().storage().get("flex-weight"),
                Some(&json!(3))
            );
        }
    }
    let before = session.renderer().snapshot().unwrap();
    let page_before = session.app_service().pages().current().unwrap().clone();
    let mut unsupported = render_payload;
    unsupported["data"] = json!({"weight":3,"order":"var(--unresolved-order)"});
    let failed = session.dispatch(request("flex-rejected", op::RENDER_COMMIT, unsupported));
    assert_eq!(
        failed.messages[0].payload["error"]["code"],
        "ERR_UNSUPPORTED_CAPABILITY"
    );
    let after = session.renderer().snapshot().unwrap();
    assert_eq!(after.frame_id, before.frame_id);
    assert_eq!(after.pixels, before.pixels);
    assert_eq!(
        session.app_service().pages().current().unwrap().data,
        page_before.data
    );
    assert_eq!(
        session.app_service().storage().get("flex-weight"),
        Some(&json!(3))
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_flex_page_state_selector_storage_and_rejection_conformance() {
    flex_page_state_selector_storage_and_rejection_conformance(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_flex_page_state_selector_storage_and_rejection_conformance() {
    flex_page_state_selector_storage_and_rejection_conformance(EngineKind::V8);
}

#[test]
fn render_commit_decodes_manifest_wxml_wxss_blobs_and_builds_layout_tree() {
    let wxml =
        parse_wxml(r#"<view id="root" class="card"><text id="title">{{ title }}</text></view>"#)
            .unwrap()
            .canonical_json()
            .unwrap();
    let wxss = parse_wxss(
            ".card { width: 100%; height: 100rpx; padding: 4rpx; background-color: #ff0000; } #title { color: #ffffff; }",
        )
        .unwrap()
        .canonical_json()
        .unwrap();
    let wxml_hash = container_ir::hex_digest(&wxml);
    let wxss_hash = container_ir::hex_digest(&wxss);
    let mut render_manifest = manifest();
    render_manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: format!("sha256:{wxml_hash}"),
        bindings: vec!["title".into()],
        wxs_modules: Default::default(),
    });
    render_manifest.styles.push(Style {
        id: "style:pages/index/index.wxss".into(),
        wxss_ir: format!("sha256:{wxss_hash}"),
        scope: StyleScope::Page,
    });
    render_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(render_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let response = session.dispatch(request(
        "render-ir",
        op::RENDER_COMMIT,
        json!({
            "templateId": "template:pages/index/index.wxml",
            "frameId": 9,
            "viewport": {"width": 200, "height": 300},
            "data": {"title": "Hello"},
            "blobs": {
                format!("sha256:{wxml_hash}"): wxml,
                format!("sha256:{wxss_hash}"): wxss,
            }
        }),
    ));
    assert_eq!(response.messages[0].payload["ok"], true);
    assert_eq!(response.messages[0].payload["source"], "manifest");
    assert_eq!(response.messages[0].payload["frameId"], 9);
    let frame = session.renderer().last_frame().unwrap();
    let title = frame.query("#title", false).unwrap();
    assert_eq!(title.len(), 1);
    assert_eq!(title[0].children[0].text.as_deref(), Some("Hello"));
    assert!(title[0].bounds.width > 190.0);
    let snapshot = session.renderer().snapshot().unwrap();
    assert_eq!(snapshot.width, 200);
    assert_eq!(&snapshot.pixels[0..4], &[255, 0, 0, 255]);
}

#[test]
fn page_host_extent_resolves_after_font_padding_without_leaking_into_css_inherit() {
    let wxml = parse_wxml("<view id=\"child\" style=\"width:inherit;height:10px;padding:5px\"/>")
        .unwrap()
        .canonical_json()
        .unwrap();
    let wxss = parse_wxss("page { font-size:20px; padding:1em; }")
        .unwrap()
        .canonical_json()
        .unwrap();
    let wxml_pointer = format!("sha256:{}", container_ir::hex_digest(&wxml));
    let wxss_pointer = format!("sha256:{}", container_ir::hex_digest(&wxss));
    let mut manifest = manifest();
    manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: wxml_pointer.clone(),
        bindings: vec![],
        wxs_modules: Default::default(),
    });
    manifest.styles.push(Style {
        id: "style:app.wxss".into(),
        wxss_ir: wxss_pointer.clone(),
        scope: StyleScope::App,
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("init", op::APP_INIT, json!({})));
    for (width, height) in [(300, 100), (600, 200)] {
        let result = session.dispatch(request("page-extent",op::RENDER_COMMIT,json!({
                "templateId":"template:pages/index/index.wxml", "viewport":{"width":width,"height":height},
                "blobs":{wxml_pointer.clone():wxml.clone(),wxss_pointer.clone():wxss.clone()}
            })));
        assert_eq!(result.messages[0].payload["ok"], true, "{result:?}");
        let frame = session.renderer().last_frame().unwrap();
        assert_eq!(frame.root.bounds.width, width as f32);
        assert_eq!(frame.root.bounds.height, height as f32);
        let child = frame.query("#child", false).unwrap()[0];
        assert_eq!(child.bounds.x, 20.0);
        assert_eq!(child.bounds.y, 20.0);
        assert_eq!(child.bounds.width, width as f32 - 40.0);
        assert_eq!(child.bounds.height, 20.0);
    }
}

#[test]
fn transformed_fixed_containing_block_is_unsupported_and_preserves_accepted_frame() {
    let wxml = parse_wxml(concat!(
            "<view id=\"ancestor\" style=\"transform:{{transform}};width:60px;height:60px;background:red\">",
            "<view id=\"fixed\" style=\"position:fixed;left:2px;top:2px;width:10px;height:10px;background:blue\"/></view>"
        )).unwrap().canonical_json().unwrap();
    let pointer = format!("sha256:{}", container_ir::hex_digest(&wxml));
    let mut manifest = manifest();
    manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: pointer.clone(),
        bindings: vec![],
        wxs_modules: Default::default(),
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(manifest, SessionConfig::default()).unwrap();
    for (id, operation, payload) in [
        ("init", op::APP_INIT, json!({})),
        (
            "push",
            op::PAGE_PUSH,
            json!({"path":"pages/index/index","data":{"transform":"none","counter":7}}),
        ),
        (
            "storage",
            op::API_CALL,
            json!({"name":"wx.setStorageSync","key":"fixed-test","data":9}),
        ),
    ] {
        let response = session.dispatch(request(id, operation, payload));
        assert_eq!(response.messages[0].payload["ok"], true, "{response:?}");
    }
    let payload = json!({"templateId":"template:pages/index/index.wxml","frameId":1,
            "viewport":{"width":100,"height":100},"blobs":{pointer:wxml}});
    let initial = session.dispatch(request("initial-fixed", op::RENDER_COMMIT, payload.clone()));
    assert_eq!(initial.messages[0].payload["ok"], true, "{initial:?}");
    let before = session.renderer().snapshot().unwrap();
    let page_before = session.app_service().pages().current().unwrap().clone();
    for transform in ["translateX(0px)", "translateX(10px)"] {
        let mut candidate = payload.clone();
        candidate["frameId"] = json!(2);
        candidate["data"] = json!({"transform":transform,"counter":99});
        let response = session.dispatch(request("unsupported-fixed", op::RENDER_COMMIT, candidate));
        assert_eq!(response.messages[0].payload["ok"], false, "{response:?}");
        assert_eq!(
            response.messages[0].payload["error"]["code"],
            "ERR_UNSUPPORTED_CAPABILITY"
        );
        assert!(response.messages[0].payload["error"]["message"]
            .as_str()
            .unwrap()
            .contains("transformed-fixed-containing-block"));
        let after = session.renderer().snapshot().unwrap();
        assert_eq!(after.frame_id, before.frame_id);
        assert_eq!(after.pixels, before.pixels);
        let page = session.app_service().pages().current().unwrap();
        assert_eq!(page.id, page_before.id);
        assert_eq!(page.data, page_before.data);
        assert_eq!(
            session.app_service().storage().get("fixed-test"),
            Some(&json!(9))
        );
        let selected = session.dispatch(request(
            "accepted-fixed",
            op::API_CALL,
            json!({"name":"wx.createSelectorQuery","selector":"#fixed"}),
        ));
        assert_eq!(selected.messages[0].payload["result"]["left"], 2.0);
        assert_eq!(selected.messages[0].payload["result"]["top"], 2.0);
    }
}

#[test]
fn portable_media_queries_match_recorded_auxiliary_chrome_corpus() {
    let corpus: Value =
        serde_json::from_str(include_str!("../tests/fixtures/media-queries-chrome.json")).unwrap();
    let cases = corpus["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 184);
    for case in cases {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: case["viewport"]["width"].as_f64().unwrap() as f32,
            height: case["viewport"]["height"].as_f64().unwrap() as f32,
        };
        let actual =
            style_conditions::media_matches(case["query"].as_str().unwrap(), viewport).unwrap();
        assert_eq!(actual, case["matches"].as_bool().unwrap(), "{case}");
    }
}

#[test]
fn media_viewport_commits_update_pixels_and_reject_active_unsupported_rules_atomically() {
    let wxml = parse_wxml("<view id=\"panel\"/>")
        .unwrap()
        .canonical_json()
        .unwrap();
    let wxss = parse_wxss(concat!(
        "#panel { width:20px; height:20px; background:red; } ",
        "@media (min-width:150px) { #panel { width:40px; background:blue; } } ",
        "@media (min-width:300px) { @supports (display:flex) { #panel { height:60px; } } }"
    ))
    .unwrap()
    .canonical_json()
    .unwrap();
    let wxml_pointer = format!("sha256:{}", container_ir::hex_digest(&wxml));
    let wxss_pointer = format!("sha256:{}", container_ir::hex_digest(&wxss));
    let mut manifest = manifest();
    manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: wxml_pointer.clone(),
        bindings: vec![],
        wxs_modules: Default::default(),
    });
    manifest.styles.push(Style {
        id: "style:pages/index/index.wxss".into(),
        wxss_ir: wxss_pointer.clone(),
        scope: StyleScope::Page,
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(manifest, SessionConfig::default()).unwrap();
    for (id, operation, payload) in [
        ("init", op::APP_INIT, json!({})),
        (
            "push",
            op::PAGE_PUSH,
            json!({"path":"pages/index/index","data":{"counter":7}}),
        ),
        (
            "storage",
            op::API_CALL,
            json!({"name":"wx.setStorageSync","key":"media-test","data":9}),
        ),
    ] {
        let response = session.dispatch(request(id, operation, payload));
        assert_eq!(response.messages[0].payload["ok"], true, "{response:?}");
    }
    let initial_page = session.app_service().pages().current().unwrap().clone();
    let payload = |width| {
        json!({
            "templateId":"template:pages/index/index.wxml", "viewport":{"width":width,"height":100},
            "blobs":{wxml_pointer.clone():wxml.clone(), wxss_pointer.clone():wxss.clone()}
        })
    };
    for (width, expected_width, color) in [
        (100, 20.0, [255, 0, 0, 255]),
        (200, 40.0, [0, 0, 255, 255]),
        (100, 20.0, [255, 0, 0, 255]),
    ] {
        let response = session.dispatch(request("media-frame", op::RENDER_COMMIT, payload(width)));
        assert_eq!(response.messages[0].payload["ok"], true, "{response:?}");
        let frame = session.renderer().last_frame().unwrap();
        assert_eq!(
            frame.query("#panel", false).unwrap()[0].bounds.width,
            expected_width
        );
        assert_eq!(&session.renderer().snapshot().unwrap().pixels[..4], &color);
        let page = session.app_service().pages().current().unwrap();
        assert_eq!(page.id, initial_page.id);
        assert_eq!(page.data, initial_page.data);
    }
    let before = session.renderer().snapshot().unwrap();
    let failed = session.dispatch(request(
        "unsupported-media",
        op::RENDER_COMMIT,
        payload(400),
    ));
    assert_eq!(failed.messages[0].payload["ok"], false);
    assert_eq!(
        failed.messages[0].payload["error"]["code"],
        "ERR_UNSUPPORTED_CAPABILITY"
    );
    let after = session.renderer().snapshot().unwrap();
    assert_eq!(after.frame_id, before.frame_id);
    assert_eq!(after.width, before.width);
    assert_eq!(after.pixels, before.pixels);
    let storage = session.dispatch(request(
        "read-storage",
        op::API_CALL,
        json!({"name":"wx.getStorageSync","key":"media-test"}),
    ));
    assert_eq!(storage.messages[0].payload["result"], 9);
    assert_eq!(
        session.app_service().pages().current().unwrap().id,
        initial_page.id
    );
}

#[test]
fn wxml_auto_height_is_measured_by_renderer_after_resolving_content_width() {
    let ast = parse_wxml(concat!(
        "<view id=\"card\"><text id=\"line\">12345678</text>",
        "<view id=\"gone\"/><view id=\"overlay\"/><view id=\"fixed\"/></view>",
        "<view id=\"after\"/>"
    ))
    .unwrap();
    let styles = parse_wxss(concat!(
        // Keep this auto-height regression deliberately wrapped: normal
        // word breaking leaves the continuous numeric word unbroken.
        "#card { padding: 4px; } #line { margin-top: 3px; word-break: break-all; } ",
        "#gone { display: none; height: 500px; margin-top: 100px; } ",
        "#overlay { position: absolute; height: 500px; } ",
        "#fixed { height: 10px; margin-top: 2px; margin-bottom: 5px; }"
    ))
    .unwrap();
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 64.0,
        height: 200.0,
    };
    let nodes = wxml_nodes_to_render(&ast.nodes, &styles, viewport, "", &[]).unwrap();
    // WXML conversion owns style/tree construction, not a duplicate
    // unconstrained intrinsic-height approximation.
    assert_eq!(nodes[0].bounds.height, 0.0);
    let mut root = RenderNode::new("page", viewport).with_style(LayoutStyle {
        width: Some(viewport.width),
        height: Some(viewport.height),
        ..LayoutStyle::default()
    });
    root.children = nodes;
    layout_tree(&mut root, viewport);
    let card = &root.children[0];
    assert_eq!(card.bounds.width, 64.0);
    assert_eq!(card.children[0].bounds.width, 56.0);
    assert!((card.children[0].bounds.height - 38.4).abs() < 0.001);
    assert!((card.bounds.height - 66.4).abs() < 0.001);
    assert!((root.children[1].bounds.y - 66.4).abs() < 0.001);
    assert_eq!(card.children[1].bounds.height, 0.0);
}

#[test]
fn manifest_render_rejects_template_from_unrelated_blob_without_import() {
    let page_wxml = parse_wxml(r#"<view><template is="private"/></view>"#)
        .unwrap()
        .canonical_json()
        .unwrap();
    let unrelated_wxml = parse_wxml(r#"<template name="private"><text>secret</text></template>"#)
        .unwrap()
        .canonical_json()
        .unwrap();
    let page_hash = container_ir::hex_digest(&page_wxml);
    let unrelated_hash = container_ir::hex_digest(&unrelated_wxml);
    let mut render_manifest = manifest();
    render_manifest.templates.extend([
        Template {
            id: "template:pages/index/index.wxml".into(),
            wxml_ast: format!("sha256:{page_hash}"),
            bindings: vec![],
            wxs_modules: Default::default(),
        },
        Template {
            id: "template:pages/other/other.wxml".into(),
            wxml_ast: format!("sha256:{unrelated_hash}"),
            bindings: vec![],
            wxs_modules: Default::default(),
        },
    ]);
    render_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(render_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let response = session.dispatch(request(
        "render-unrelated-template",
        op::RENDER_COMMIT,
        json!({
            "templateId": "template:pages/index/index.wxml",
            "frameId": 10,
            "viewport": {"width": 200, "height": 300},
            "blobs": {
                format!("sha256:{page_hash}"): page_wxml,
                format!("sha256:{unrelated_hash}"): unrelated_wxml,
            }
        }),
    ));
    assert_eq!(response.messages[0].payload["ok"], false);
    assert_eq!(response.messages[0].payload["error"]["code"], "ERR_RENDER");
    assert!(response.messages[0].payload["error"]["message"]
        .as_str()
        .unwrap()
        .contains("WXML template target not found: private"));
    assert!(session.renderer().last_frame().is_none());
}

#[test]
fn render_layout_style_resolves_wxss_transform_and_origin() {
    let ast = parse_wxml(r#"<view id="box" class="box" />"#).unwrap();
    let wxss = parse_wxss(
            ".box { width: 20px; height: 10px; transform: translate(12px, 8px) rotate(90deg); transform-origin: left top; }",
        )
        .unwrap();
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 100.0,
    };
    let mut nodes = wxml_nodes_to_render(&ast.nodes, &wxss, viewport, "", &[]).unwrap();
    let transforms = style_transforms::prepare_tree(&mut nodes[0], viewport).unwrap();
    SkiaRenderer::new()
        .layout_tree(&mut nodes[0], viewport)
        .unwrap();
    style_transforms::finish_tree(&mut nodes[0], transforms).unwrap();
    let style = nodes[0].style.expect("resolved layout style");
    let transform = style.transform.expect("resolved transform");
    assert!((transform.e - 12.0).abs() < 0.001);
    assert!((transform.f - 8.0).abs() < 0.001);
    assert!((transform.a).abs() < 0.001);
    assert!((transform.b - 1.0).abs() < 0.001);
    let origin = style.transform_origin.expect("resolved transform origin");
    assert_eq!(
        origin.x.unit,
        container_render_skia::TransformOriginUnit::Percent
    );
    assert_eq!(origin.x.value, 0.0);
    assert_eq!(origin.y.value, 0.0);
}

#[test]
fn render_tree_applies_wxss_descendant_and_child_selectors_to_nested_nodes() {
    let ast =
        parse_wxml(r#"<view class="card"><view class="title"><text>hello</text></view></view>"#)
            .unwrap();
    let wxss = parse_wxss(
        ".card { color: blue; } .card .title { color: red; } .card > .title { height: 24px; }",
    )
    .unwrap();
    let nodes = wxml_nodes_to_render(
        &ast.nodes,
        &wxss,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
        "",
        &[],
    )
    .unwrap();
    let title = &nodes[0].children[0];
    assert_eq!(title.computed_style.get("color"), Some(&"red".into()));
    assert_eq!(title.computed_style.get("height"), Some(&"24px".into()));
    assert_eq!(
        title.children[0].computed_style.get("color"),
        Some(&"red".into())
    );
}

#[test]
fn render_tree_applies_wxss_structural_pseudo_classes_to_siblings() {
    let ast = parse_wxml(
            r#"<view><text id="first">one</text><text id="middle" class="muted">two</text><text id="last">three</text></view>"#,
        )
        .unwrap();
    let wxss = parse_wxss(
            "text:first-child { color: red; } text:nth-child(2) { color: green; } text:last-child { color: blue; } text:not(.muted) { opacity: 0.5; }",
        )
        .unwrap();
    let nodes = wxml_nodes_to_render(
        &ast.nodes,
        &wxss,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
        "",
        &[],
    )
    .unwrap();
    let children = &nodes[0].children;
    assert_eq!(children[0].computed_style.get("color"), Some(&"red".into()));
    assert_eq!(
        children[1].computed_style.get("color"),
        Some(&"green".into())
    );
    assert_eq!(
        children[2].computed_style.get("color"),
        Some(&"blue".into())
    );
    assert_eq!(
        children[0].computed_style.get("opacity"),
        Some(&"0.5".into())
    );
    assert_eq!(children[1].computed_style.get("opacity"), None);
}

#[test]
fn render_tree_counts_flattened_block_children_for_structural_pseudos() {
    let ast = parse_wxml(
            r#"<view><block><text id="first">one</text><text id="middle">two</text></block><text id="last">three</text></view>"#,
        )
        .unwrap();
    let wxss = parse_wxss(
            "text:first-child { color: red; } text:nth-child(2) { color: green; } text:last-child { color: blue; }",
        )
        .unwrap();
    let nodes = wxml_nodes_to_render(
        &ast.nodes,
        &wxss,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
        "",
        &[],
    )
    .unwrap();
    let children = &nodes[0].children;
    assert_eq!(children.len(), 3);
    assert_eq!(children[0].computed_style.get("color"), Some(&"red".into()));
    assert_eq!(
        children[1].computed_style.get("color"),
        Some(&"green".into())
    );
    assert_eq!(
        children[2].computed_style.get("color"),
        Some(&"blue".into())
    );
}

#[test]
fn render_layout_style_resolves_border_radius_axes_and_longhands() {
    let wxss = parse_wxss(
        ".card { border-radius: 10px 20px / 30px 40px; border-bottom-left-radius: 5px 6px; }",
    )
    .unwrap();
    let declarations = resolve_wxss_style(&wxss, Some("view"), None, &["card"]);
    let style = render_layout_style(
        &declarations,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
    );
    assert_eq!(
        style.border_radius,
        [
            CornerRadius { x: 10.0, y: 30.0 },
            CornerRadius { x: 20.0, y: 40.0 },
            CornerRadius { x: 10.0, y: 30.0 },
            CornerRadius { x: 5.0, y: 6.0 },
        ]
    );
}

#[test]
fn selector_fields_project_properties_styles_mark_node_and_context() {
    let ast = parse_wxml(
            r#"<canvas id="canvas" class="hero active" data-state="ready" mark:source="fixture" custom-prop="42" style="color: red; width: 12px" />"#,
        )
        .unwrap();
    let wxss = parse_wxss("canvas { color: blue; height: 24px; }").unwrap();
    let mut nodes = wxml_nodes_to_render(
        &ast.nodes,
        &wxss,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
        "",
        &[],
    )
    .unwrap();
    let mut root = RenderNode::new(
        "root",
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
    )
    .with_style(LayoutStyle {
        width: Some(200.0),
        height: Some(100.0),
        ..LayoutStyle::default()
    });
    root.children = std::mem::take(&mut nodes);
    layout_tree(
        &mut root,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
    );
    let node = root.children.first().unwrap();
    assert_eq!(node.attributes.get("custom-prop"), Some(&"42".into()));
    assert_eq!(node.mark.get("source"), Some(&"fixture".into()));
    assert_eq!(node.computed_style.get("color"), Some(&"red".into()));
    let fields = parse_selector_fields(Some(&json!({
        "id": true,
        "dataset": true,
        "mark": true,
        "rect": true,
        "size": true,
        "properties": ["custom-prop", "class"],
        "computedStyle": ["color", "background-color"],
        "node": true,
        "context": true,
    })))
    .unwrap();
    let value = selector_result(node, fields.as_ref(), "fields");
    assert_eq!(value["id"], "canvas");
    assert_eq!(value["dataset"]["state"], "ready");
    assert_eq!(value["mark"]["source"], "fixture");
    assert_eq!(value["custom-prop"], "42");
    assert_eq!(value["class"], "hero active");
    assert_eq!(value["color"], "red");
    assert_eq!(value["background-color"], "");
    assert_eq!(value["width"], 12.0);
    assert_eq!(value["height"], 24.0);
    assert_eq!(value["node"]["type"], "canvas");
    assert_eq!(value["context"]["type"], "canvas");
}

#[test]
fn selector_fields_reject_malformed_property_and_style_lists() {
    let malformed = [
        json!({"properties": true}),
        json!({"properties": [1]}),
        json!({"computedStyle": "color"}),
        json!({"computedStyle": [false]}),
        json!({"rect": "yes"}),
    ];
    for value in malformed {
        assert!(parse_selector_fields(Some(&value)).is_err(), "{value}");
    }
}

#[test]
fn render_layout_style_maps_wxss_position_offsets_and_negative_lengths() {
    let wxss = parse_wxss(
        ".dock { position: absolute; left: -2rpx; top: 4rpx; right: 10px; bottom: 6px; }",
    )
    .unwrap();
    let declarations = resolve_wxss_style(&wxss, Some("view"), None, &["dock"]);
    let style = render_layout_style(
        &declarations,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 750.0,
            height: 1_000.0,
        },
    );
    assert_eq!(style.position, PositionMode::Absolute);
    assert_eq!(style.left, Some(-2.0));
    assert_eq!(style.top, Some(4.0));
    assert_eq!(style.right, Some(10.0));
    assert_eq!(style.bottom, Some(6.0));
}

#[test]
fn render_layout_style_preserves_reverse_flex_direction() {
    let viewport = Rect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 100.0,
    };
    for (value, expected) in [
        ("row", FlexDirection::Row),
        ("row-reverse", FlexDirection::RowReverse),
        ("column", FlexDirection::Column),
        ("column-reverse", FlexDirection::ColumnReverse),
    ] {
        let wxss = parse_wxss(&format!(".axis {{ flex-direction: {value}; }}")).unwrap();
        let declarations = resolve_wxss_style(&wxss, Some("view"), None, &["axis"]);
        assert_eq!(
            render_layout_style(&declarations, viewport).direction,
            expected
        );
    }
}

#[test]
fn render_commit_expands_manifest_components_and_projects_named_slot_fallback() {
    let page_wxml = parse_wxml(
            r#"<card><text id="header" slot="header">Header</text><text wx:if="{{show}}" id="default">Default</text></card>"#,
        )
        .unwrap()
        .canonical_json()
        .unwrap();
    let component_wxml = parse_wxml(
            r#"<view id="card"><slot name="header"/><slot><text id="fallback">Default fallback</text></slot></view>"#,
        )
        .unwrap()
        .canonical_json()
        .unwrap();
    let page_hash = container_ir::hex_digest(&page_wxml);
    let component_hash = container_ir::hex_digest(&component_wxml);
    let mut render_manifest = manifest();
    render_manifest.templates.extend([
        Template {
            id: "template:pages/index/index.wxml".into(),
            wxml_ast: format!("sha256:{page_hash}"),
            bindings: vec![],
            wxs_modules: Default::default(),
        },
        Template {
            id: "template:components/card/index.wxml".into(),
            wxml_ast: format!("sha256:{component_hash}"),
            bindings: vec![],
            wxs_modules: Default::default(),
        },
    ]);
    render_manifest.components.push(Component {
        id: "components:pages/index/index.json".into(),
        owner: "pages/index/index.json".into(),
        using_components: [("card".into(), "components/card/index".into())]
            .into_iter()
            .collect(),
        multiple_slots: None,
    });
    render_manifest.components.push(Component {
        id: "components:components/card/index.json".into(),
        owner: "components/card/index.json".into(),
        using_components: BTreeMap::new(),
        multiple_slots: Some(true),
    });
    render_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(render_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let response = session.dispatch(request(
        "component-render",
        op::RENDER_COMMIT,
        json!({
            "templateId": "template:pages/index/index.wxml",
            "frameId": 12,
            "viewport": {"width": 200, "height": 300},
            "data": {"show": false},
            "blobs": {
                format!("sha256:{page_hash}"): page_wxml,
                format!("sha256:{component_hash}"): component_wxml,
            }
        }),
    ));
    assert_eq!(response.messages[0].payload["ok"], true);
    let frame = session.renderer().last_frame().unwrap();
    assert_eq!(frame.query("#header", false).unwrap().len(), 1);
    assert_eq!(frame.query("#fallback", false).unwrap().len(), 1);
    assert_eq!(frame.query("#default", false).unwrap().len(), 0);
    assert!(frame.query("card", false).unwrap().is_empty());

    let response = session.dispatch(request(
        "component-render-default-slot",
        op::RENDER_COMMIT,
        json!({
            "templateId": "template:pages/index/index.wxml",
            "frameId": 13,
            "viewport": {"width": 200, "height": 300},
            "data": {"show": true},
            "blobs": {
                format!("sha256:{page_hash}"): page_wxml,
                format!("sha256:{component_hash}"): component_wxml,
            }
        }),
    ));
    assert_eq!(response.messages[0].payload["ok"], true);
    let frame = session.renderer().last_frame().unwrap();
    assert_eq!(frame.query("#header", false).unwrap().len(), 1);
    assert_eq!(frame.query("#default", false).unwrap().len(), 1);
    assert_eq!(frame.query("#fallback", false).unwrap().len(), 0);
}

#[test]
fn render_commit_isolates_repeated_component_property_scopes() {
    let page_wxml = parse_wxml(r#"<card title="A"/><card title="B"/>"#)
        .unwrap()
        .canonical_json()
        .unwrap();
    let component_wxml = parse_wxml(
        r#"<view><text id="value">{{title}}</text><text id="secret">{{secret}}</text></view>"#,
    )
    .unwrap()
    .canonical_json()
    .unwrap();
    let page_hash = container_ir::hex_digest(&page_wxml);
    let component_hash = container_ir::hex_digest(&component_wxml);
    let mut render_manifest = manifest();
    render_manifest.templates.extend([
        Template {
            id: "template:pages/index/index.wxml".into(),
            wxml_ast: format!("sha256:{page_hash}"),
            bindings: vec![],
            wxs_modules: Default::default(),
        },
        Template {
            id: "template:components/card/index.wxml".into(),
            wxml_ast: format!("sha256:{component_hash}"),
            bindings: vec!["title".into(), "secret".into()],
            wxs_modules: Default::default(),
        },
    ]);
    render_manifest.components.push(Component {
        id: "components:pages/index/index.json".into(),
        owner: "pages/index/index.json".into(),
        using_components: [("card".into(), "components/card/index".into())]
            .into_iter()
            .collect(),
        multiple_slots: None,
    });
    render_manifest.components.push(Component {
        id: "components:components/card/index.json".into(),
        owner: "components/card/index.json".into(),
        using_components: BTreeMap::new(),
        multiple_slots: None,
    });
    render_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(render_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let response = session.dispatch(request(
        "component-scope",
        op::RENDER_COMMIT,
        json!({
            "templateId": "template:pages/index/index.wxml",
            "frameId": 14,
            "viewport": {"width": 200, "height": 300},
            "data": {"secret": "parent-only"},
            "blobs": {
                format!("sha256:{page_hash}"): page_wxml,
                format!("sha256:{component_hash}"): component_wxml,
            }
        }),
    ));
    assert_eq!(response.messages[0].payload["ok"], true);
    let frame = session.renderer().last_frame().unwrap();
    let values = frame.query("#value", true).unwrap();
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].children[0].text.as_deref(), Some("A"));
    assert_eq!(values[1].children[0].text.as_deref(), Some("B"));
    let secrets = frame.query("#secret", true).unwrap();
    assert_eq!(secrets.len(), 2);
    assert!(secrets
        .iter()
        .all(|node| node.children[0].text.as_deref() == Some("")));
}

#[test]
fn render_commit_rejects_manifest_blob_hash_mismatch() {
    let wxml = parse_wxml("<view />").unwrap().canonical_json().unwrap();
    let hash = container_ir::hex_digest(&wxml);
    let mut render_manifest = manifest();
    render_manifest.templates.push(Template {
        id: "template:pages/index/index.wxml".into(),
        wxml_ast: format!("sha256:{hash}"),
        bindings: Vec::new(),
        wxs_modules: Default::default(),
    });
    render_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(render_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let response = session.dispatch(request(
        "render-ir-invalid",
        op::RENDER_COMMIT,
        json!({
            "templateId": "template:pages/index/index.wxml",
            "blobs": {format!("sha256:{hash}"): [1, 2, 3]}
        }),
    ));
    assert_eq!(response.messages[0].payload["error"]["code"], "ERR_RENDER");
    assert!(session.renderer().last_frame().is_none());
}

#[test]
fn data_patch_batch_updates_view_and_page() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    session.dispatch(request("p", op::PAGE_PUSH, json!({"path":"index"})));
    let response = session.dispatch(request("d", op::DATA_PATCH_BATCH, json!({"pageId":1,"patches":[{"path":"user.name","op":"set","value":"Ada"},{"path":"old","op":"delete"}]})));
    assert_eq!(response.messages[0].payload["changed"], 1);
    assert_eq!(
        session.app_service().pages().current().unwrap().data["user"]["name"],
        "Ada"
    );
    assert_eq!(session.view().pending_patches.len(), 2);
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn assert_bridge_data_patches_remain_visible_to_javascript(engine: EngineKind) {
    let source = br#"App({}); Page({
            data: { count: 0, user: { name: 'initial' }, items: [{ count: 0 }, { count: 1 }], obsolete: true },
            onLoad() { this.savedData = this.data; this.savedItems = this.data.items; },
            observers: { count() { this.observerCount = (this.observerCount || 0) + 1; } },
            bump() { this.setData({ count: this.data.count + 1, 'items[1].count': this.data.items[1].count + 1 }); },
        });
        exports.read = function(index) {
            const page = getCurrentPages()[index];
            return { data: page.data, observers: page.observerCount || 0,
                prototypePolluted: Object.prototype.injected === true,
                dataIdentityRetained: page.savedData === page.data,
                arrayIdentityRetained: page.savedItems === page.data.items };
        };
        exports.freezeData = function(index) { Object.freeze(getCurrentPages()[index].data.user); return true; };
        exports.invalidPatch = function(index, path) {
            const page = getCurrentPages()[index];
            const patch = {count:999}; patch[path] = false;
            try { page.setData(patch); }
            catch (error) { return {rejected:true, data:page.data}; }
            return {rejected:false, data:page.data};
        };"#;
    let mut manifest = module_manifest(source, ModuleFormat::Commonjs);
    manifest
        .capabilities
        .insert("getCurrentPages".into(), CapabilitySupport::Partial);
    manifest.routes.push(container_ir::Route {
        id: "route:index".into(),
        path: "pages/index/index".into(),
        kind: container_ir::RouteKind::Page,
        config: None,
        entry_module: "app.js".into(),
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        manifest.clone(),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "init-sync",
        op::APP_INIT,
        json!({
            "modules": [{"id":"module:app", "source":String::from_utf8_lossy(source)}]
        }),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    // Two instances of one route must never share a data synchronization
    // target just because they share a Page registration index.
    for index in 0..2 {
        let push = session.dispatch(request(
            &format!("push-sync-{index}"),
            op::PAGE_PUSH,
            json!({"path":"pages/index/index"}),
        ));
        assert_eq!(push.messages[0].payload["ok"], true);
    }
    let ids = session
        .app_service()
        .pages()
        .iter()
        .map(|page| page.id)
        .collect::<Vec<_>>();
    let patches = vec![
        DataPatch::set("count", json!(40)),
        DataPatch::set("user.name", json!("patched")),
        DataPatch::set("items[1].count", json!(70)),
        DataPatch::delete("items[0].count"),
        DataPatch::delete("obsolete"),
        DataPatch::set("items[3].count", json!(12)),
        DataPatch::set("__proto__.injected", json!(true)),
    ];
    let response = session.dispatch(request(
        "patch-hidden",
        op::DATA_PATCH_BATCH,
        json!({"pageId": ids[0].0, "patches":patches}),
    ));
    assert_eq!(response.messages[0].payload["ok"], true);
    assert_eq!(
        session.view().pending_patches.len(),
        patches.len(),
        "synchronizing JS must not emit duplicate setData effects"
    );
    let read = session.dispatch(request(
        "read-hidden",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"read", "args":[0]}),
    ));
    assert_eq!(read.messages[0].payload["ok"], true, "{:?}", read.messages);
    assert_eq!(
        read.messages[0].payload["result"][0]["data"],
        session.app_service().pages().get(ids[0]).unwrap().data,
        "bridge patches must update JS data as well as the Rust View"
    );
    assert_eq!(
        read.messages[0].payload["result"][0]["observers"], 0,
        "the engine mirror must not call user observers a second time"
    );
    assert_eq!(
        read.messages[0].payload["result"][0]["prototypePolluted"],
        false
    );
    assert_eq!(
        read.messages[0].payload["result"][0]["dataIdentityRetained"],
        true
    );
    assert_eq!(
        read.messages[0].payload["result"][0]["arrayIdentityRetained"],
        true
    );
    let current = session.dispatch(request(
        "read-current",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"read", "args":[1]}),
    ));
    assert_eq!(current.messages[0].payload["result"][0]["data"]["count"], 0);

    let response = session.dispatch(request(
        "patch-visible",
        op::DATA_PATCH_BATCH,
        json!({"pageId":ids[1].0, "patches":[
            DataPatch::set("count", json!(90)),
            DataPatch::set("items[1].count", json!(110)),
        ]}),
    ));
    assert_eq!(response.messages[0].payload["ok"], true);
    // The manifest replacement used for style/template reload retains
    // both mirrors and their per-instance identity.
    session.replace_manifest(manifest).unwrap();
    let event = session.dispatch(request(
        "bump-visible",
        op::EVENT_BATCH,
        json!({
            "events":[{"type":"custom", "target":"button", "handler":"bump"}]
        }),
    ));
    assert_eq!(event.messages[0].payload["ok"], true);
    let page = session.app_service().pages().get(ids[1]).unwrap();
    assert_eq!(
        page.data["count"], 91,
        "a JS event must read the most recent bridge patch"
    );
    assert_eq!(page.data["items"][1]["count"], 111);
    assert!(
        page.data.get("items[1]").is_none(),
        "bracket paths must target arrays"
    );
    assert_eq!(
        session.app_service().pages().get(ids[0]).unwrap().data["count"],
        40
    );
    let read = session.dispatch(request(
        "read-after-event",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"read", "args":[1]}),
    ));
    assert_eq!(
        read.messages[0].payload["result"][0]["data"],
        session.app_service().pages().get(ids[1]).unwrap().data
    );
    assert_eq!(read.messages[0].payload["result"][0]["observers"], 1);

    let before = session
        .app_service()
        .pages()
        .get(ids[1])
        .unwrap()
        .data
        .clone();
    let rejected = session.dispatch(request(
        "reject-invalid-path",
        op::DATA_PATCH_BATCH,
        json!({"pageId":ids[1].0, "patches":[
            DataPatch::set("count", json!(999)),
            DataPatch::set("items[1", json!(false)),
        ]}),
    ));
    assert!(rejected.messages[0].payload.get("error").is_some());
    assert_eq!(
        session.app_service().pages().get(ids[1]).unwrap().data,
        before
    );
    let read = session.dispatch(request(
        "read-after-reject",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"read", "args":[1]}),
    ));
    assert_eq!(
        read.messages[0].payload["result"][0]["data"], before,
        "validation must reject the whole batch before touching JS"
    );

    for path in ["items[1", "items[1048576]", "items[9007199254740993]"] {
        let invalid_js = session.dispatch(request(
            "reject-js-path",
            op::MODULE_CALL,
            json!({"moduleId":"module:app", "export":"invalidPatch", "args":[1,path]}),
        ));
        assert_eq!(
            invalid_js.messages[0].payload["result"][0]["rejected"],
            true
        );
        assert_eq!(invalid_js.messages[0].payload["result"][0]["data"], before);
        let invalid_host = session.dispatch(request(
            "reject-host-path",
            op::DATA_PATCH_BATCH,
            json!({"pageId":ids[1].0,"patches":[DataPatch::set(path,json!(false))]}),
        ));
        assert!(invalid_host.messages[0].payload.get("error").is_some());
        assert_eq!(
            session.app_service().pages().get(ids[1]).unwrap().data,
            before
        );
    }

    session.dispatch(request(
        "freeze-current",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"freezeData", "args":[1]}),
    ));
    let frozen = session.dispatch(request(
        "reject-frozen-batch",
        op::DATA_PATCH_BATCH,
        json!({"pageId":ids[1].0,"patches":[
            DataPatch::set("count",json!(999)),
            DataPatch::set("user.name",json!("must not partially apply")),
        ]}),
    ));
    assert_eq!(frozen.messages[0].payload["error"]["code"], "ERR_ENGINE");
    let read = session.dispatch(request(
        "read-after-frozen-batch",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"read", "args":[1]}),
    ));
    assert_eq!(read.messages[0].payload["result"][0]["data"], before);
    assert_eq!(
        session.app_service().pages().get(ids[1]).unwrap().data,
        before
    );

    session.dispatch(request("pop-sync", op::PAGE_POP, json!({})));
    let stale = session.dispatch(request(
        "reject-disposed-page",
        op::DATA_PATCH_BATCH,
        json!({"pageId":ids[1].0, "patches":[DataPatch::set("count", json!(999))]}),
    ));
    assert!(stale.messages[0].payload.get("error").is_some());
    let read = session.dispatch(request(
        "read-survivor",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"read", "args":[0]}),
    ));
    assert_eq!(
        read.messages[0].payload["result"][0]["data"]["count"], 40,
        "a disposed page id must not fall back to the visible instance"
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_bridge_data_patches_remain_visible_to_javascript() {
    assert_bridge_data_patches_remain_visible_to_javascript(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_bridge_data_patches_remain_visible_to_javascript() {
    assert_bridge_data_patches_remain_visible_to_javascript(EngineKind::V8);
}

#[test]
fn event_batch_returns_capture_target_bubble_dispatches() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let response = session.dispatch(request(
        "event",
        op::EVENT_BATCH,
        json!({
            "events": [{
                "type": "tap",
                "id": "tap-1",
                "target": "button",
                "path": ["page", "panel", "button"],
                "capture": true,
                "bubbles": true,
                "dataset": {"id": "save"},
                "detail": {"x": 4}
            }]
        }),
    ));
    assert_eq!(response.messages[0].payload["events"], 1);
    assert_eq!(
        response.messages[0].payload["dispatches"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(
        response.messages[0].payload["dispatches"][0]["phase"],
        "capture"
    );
    assert_eq!(
        response.messages[0].payload["dispatches"][2]["phase"],
        "target"
    );
    assert_eq!(
        response.messages[0].payload["dispatches"][4]["phase"],
        "bubble"
    );
    assert_eq!(
        response.messages[0].payload["dispatches"][2]["dataset"]["id"],
        "save"
    );
    assert_eq!(session.view().event_count, 1);
}

#[test]
fn event_batch_rejects_a_path_that_does_not_end_at_target() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let response = session.dispatch(request(
        "event-invalid",
        op::EVENT_BATCH,
        json!({"events":[{"type":"tap","target":"button","path":["page","other"]}]}),
    ));
    assert_eq!(
        response.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert_eq!(session.view().event_count, 0);
}

#[test]
fn can_i_use_returns_matrix_result_for_unknown_capability() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let response = session.dispatch(request(
        "a",
        op::API_CALL,
        json!({"name":"wx.canIUse", "capability":"wx.camera"}),
    ));
    assert_eq!(response.messages[0].payload["ok"], true);
    assert_eq!(response.messages[0].payload["result"], false);
    assert_eq!(response.messages[0].payload["support"], "unsupported");

    let supported = session.dispatch(request(
        "b",
        op::API_CALL,
        json!({"name":"wx.canIUse", "capability":"wx.navigateTo"}),
    ));
    assert_eq!(supported.messages[0].payload["result"], true);
    assert_eq!(supported.messages[0].payload["support"], "partial");
}

#[test]
fn can_i_use_accepts_public_short_api_names() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));

    let short = session.dispatch(request(
        "short",
        op::API_CALL,
        json!({"name": "wx.canIUse", "capability": "request"}),
    ));
    assert_eq!(short.messages[0].payload["result"], true);
    assert_eq!(short.messages[0].payload["support"], "partial");

    let component = session.dispatch(request(
        "component",
        op::API_CALL,
        json!({"name": "wx.canIUse", "capability": "button.open-type.getUserInfo"}),
    ));
    assert_eq!(component.messages[0].payload["result"], false);
    assert_eq!(component.messages[0].payload["support"], "unsupported");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn network_status_change_updates_provider_and_invokes_quickjs_listeners() {
    let source = br#"exports.register = function() {
          globalThis.__network_statuses = [];
          wx.onNetworkStatusChange(function(status) { globalThis.__network_statuses.push(status); });
          return wx.canIUse('wx.onNetworkStatusChange');
        };
        exports.statuses = function() { return globalThis.__network_statuses || []; };"#;
    let mut app_manifest = module_manifest(source, ModuleFormat::Commonjs);
    app_manifest.capabilities.insert(
        "wx.onNetworkStatusChange".into(),
        CapabilitySupport::Partial,
    );
    app_manifest
        .capabilities
        .insert("wx.getNetworkType".into(), CapabilitySupport::Partial);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "network-init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let register = session.dispatch(request(
        "network-register",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"register","args":[]}),
    ));
    assert_eq!(register.messages[0].payload["result"], json!([true]));

    let transition = session
        .notify_network_status_change(NetworkType::FourG)
        .expect("network status transition");
    assert_eq!(transition.messages[0].op, op::EVENT_BATCH);
    assert_eq!(
        transition.messages[0].payload["networkStatus"]["networkType"],
        "4g"
    );
    let effects = transition
        .messages
        .iter()
        .find(|message| message.op == op::EVENT_BATCH && message.payload.get("effects").is_some())
        .expect("listener effect batch");
    assert_eq!(
        effects.payload["effects"][0]["events"][0]["type"],
        "network.status.change"
    );
    assert_eq!(
        effects.payload["effects"][0]["events"][0]["status"]["networkType"],
        "4g"
    );
    let statuses = session.dispatch(request(
        "network-status",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"statuses","args":[]}),
    ));
    assert_eq!(
        statuses.messages[0].payload["result"][0]["networkType"],
        "4g"
    );
    let current = session.dispatch(request(
        "network-current",
        op::API_CALL,
        json!({"name":"wx.getNetworkType"}),
    ));
    assert_eq!(current.messages[0].payload["result"]["networkType"], "4g");
}

#[cfg(feature = "v8-native")]
#[test]
fn network_status_change_updates_provider_and_invokes_v8_listeners() {
    let source = br#"exports.register = function() {
          globalThis.__network_statuses = [];
          wx.onNetworkStatusChange(function(status) { globalThis.__network_statuses.push(status); });
          return wx.canIUse('wx.onNetworkStatusChange');
        };
        exports.statuses = function() { return globalThis.__network_statuses || []; };"#;
    let mut app_manifest = module_manifest(source, ModuleFormat::Commonjs);
    app_manifest.capabilities.insert(
        "wx.onNetworkStatusChange".into(),
        CapabilitySupport::Partial,
    );
    app_manifest
        .capabilities
        .insert("wx.getNetworkType".into(), CapabilitySupport::Partial);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        app_manifest,
        SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "v8-network-init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let register = session.dispatch(request(
        "v8-network-register",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"register","args":[]}),
    ));
    assert_eq!(register.messages[0].payload["result"], json!([true]));
    let transition = session
        .notify_network_status_change(NetworkType::FiveG)
        .expect("network status transition");
    assert_eq!(
        transition.messages[0].payload["networkStatus"]["networkType"],
        "5g"
    );
    let statuses = session.dispatch(request(
        "v8-network-status",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"statuses","args":[]}),
    ));
    assert_eq!(
        statuses.messages[0].payload["result"][0]["networkType"],
        "5g"
    );
    let current = session.dispatch(request(
        "v8-network-current",
        op::API_CALL,
        json!({"name":"wx.getNetworkType"}),
    ));
    assert_eq!(current.messages[0].payload["result"]["networkType"], "5g");
}

#[test]
fn account_info_sync_uses_provider_identity_and_rejects_invalid_env_version() {
    let mut account_manifest = manifest();
    account_manifest
        .capabilities
        .insert("wx.getAccountInfoSync".into(), CapabilitySupport::Full);
    account_manifest.refresh_integrity().unwrap();

    let mut session = Session::new(account_manifest.clone(), SessionConfig::default()).unwrap();
    session.set_provider(Box::new(SandboxProvider::new().with_account_info(
        "wx-account-fixture",
        "trial",
        "2.0.0",
    )));
    session.dispatch(request("init", op::APP_INIT, json!({})));

    let account = session.dispatch(request(
        "account",
        op::API_CALL,
        json!({"name": "wx.getAccountInfoSync"}),
    ));
    assert_eq!(account.messages[0].payload["ok"], true);
    assert_eq!(
        account.messages[0].payload["result"],
        json!({
            "miniProgram": {
                "appId": "wx-account-fixture",
                "envVersion": "trial",
                "version": "2.0.0"
            },
            "plugin": {}
        })
    );
    let capability = session.dispatch(request(
        "account-capability",
        op::API_CALL,
        json!({"name": "wx.canIUse", "capability": "getAccountInfoSync"}),
    ));
    assert_eq!(capability.messages[0].payload["result"], true);
    assert_eq!(capability.messages[0].payload["support"], "full");

    let mut invalid = Session::new(account_manifest, SessionConfig::default()).unwrap();
    invalid.set_provider(Box::new(SandboxProvider::new().with_account_info(
        "wx-account-fixture",
        "preview",
        "2.0.0",
    )));
    invalid.dispatch(request("init-invalid", op::APP_INIT, json!({})));
    let response = invalid.dispatch(request(
        "account-invalid",
        op::API_CALL,
        json!({"name": "wx.getAccountInfoSync"}),
    ));
    assert_eq!(response.messages[0].payload["ok"], false);
    assert_eq!(
        response.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
}

#[test]
fn provider_and_navigation_apis_return_structured_results() {
    let mut provider_manifest = manifest();
    for name in [
        "wx.getSystemInfoSync",
        "wx.getSystemInfo",
        "wx.getBatteryInfo",
        "wx.getBatteryInfoSync",
        "wx.getScreenBrightness",
        "wx.setScreenBrightness",
        "wx.getAccountInfoSync",
        "wx.getExtConfigSync",
        "wx.getExtConfig",
        "wx.request",
        "wx.setClipboardData",
        "wx.getClipboardData",
        "wx.showToast",
        "wx.hideToast",
        "wx.showModal",
        "wx.showActionSheet",
        "wx.pageScrollTo",
        "wx.setNavigationBarColor",
        "wx.setNavigationBarTitle",
        "wx.scanCode",
        "wx.chooseLocation",
        "wx.openLocation",
        "wx.startLocationUpdate",
        "wx.stopLocationUpdate",
        "wx.createInnerAudioContext",
        "wx.createVideoContext",
    ] {
        provider_manifest.capabilities.insert(
            name.into(),
            if name == "wx.getAccountInfoSync" {
                CapabilitySupport::Full
            } else {
                CapabilitySupport::Partial
            },
        );
    }
    provider_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(provider_manifest, SessionConfig::default()).unwrap();
    session.set_provider(Box::new(
        SandboxProvider::new()
            .with_system_info(SystemInfoSnapshot {
                brand: "Weapp Container Test Device".into(),
                model: "container-test".into(),
                pixel_ratio: 2.0,
                language: "en_US".into(),
                sdk_version: "3.17.4".into(),
                status_bar_height: 24,
                device_orientation: "landscape".into(),
                theme: "dark".into(),
                font_size_setting: 20.0,
            })
            .expect("system info fixture should validate")
            .with_ext_config(json!({"source": "fixture", "revision": 2})),
    ));
    session.dispatch(request("i", op::APP_INIT, json!({})));

    let page = session.dispatch(request(
        "page",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index"}),
    ));
    assert_eq!(page.messages[0].payload["ok"], true);
    let title = session.dispatch(request(
        "title",
        op::API_CALL,
        json!({"name":"wx.setNavigationBarTitle", "title":"Saved"}),
    ));
    assert_eq!(title.messages[0].payload["ok"], true);
    assert_eq!(
        title.messages[0].payload["errMsg"],
        "setNavigationBarTitle:ok"
    );
    assert_eq!(
        title.messages[0].payload["page"]["navigationBarTitle"],
        "Saved"
    );
    assert_eq!(
        session
            .app_service()
            .pages()
            .current()
            .unwrap()
            .navigation_bar_title,
        "Saved"
    );
    let clear_title = session.dispatch(request(
        "clear-title",
        op::API_CALL,
        json!({"name":"wx.setNavigationBarTitle", "title":""}),
    ));
    assert_eq!(clear_title.messages[0].payload["ok"], true);
    assert!(clear_title.messages[0].payload["page"]
        .get("navigationBarTitle")
        .is_none());
    assert!(session
        .app_service()
        .pages()
        .current()
        .unwrap()
        .navigation_bar_title
        .is_empty());

    let system = session.dispatch(request(
        "system",
        op::API_CALL,
        json!({"name":"wx.getSystemInfoSync"}),
    ));
    assert_eq!(system.messages[0].payload["ok"], true);
    assert_eq!(system.messages[0].payload["provider"], "sandbox");
    assert_eq!(system.messages[0].payload["result"]["SDKVersion"], "3.17.4");
    assert_eq!(
        system.messages[0].payload["result"]["brand"],
        "Weapp Container Test Device"
    );
    assert_eq!(system.messages[0].payload["result"]["pixelRatio"], 2.0);
    assert_eq!(system.messages[0].payload["result"]["theme"], "dark");

    let system_async = session.dispatch(request(
        "system-async",
        op::API_CALL,
        json!({"name":"wx.getSystemInfo"}),
    ));
    assert_eq!(system_async.messages[0].payload["ok"], true);
    assert_eq!(
        system_async.messages[0].payload["result"]["errMsg"],
        "getSystemInfo:ok"
    );
    assert_eq!(
        system_async.messages[0].payload["result"]["fontSizeSetting"],
        20.0
    );

    let battery = session.dispatch(request(
        "battery",
        op::API_CALL,
        json!({"name":"wx.getBatteryInfo"}),
    ));
    assert_eq!(battery.messages[0].payload["result"]["level"], 100);
    assert_eq!(
        battery.messages[0].payload["result"]["errMsg"],
        "getBatteryInfo:ok"
    );
    let battery_sync = session.dispatch(request(
        "battery-sync",
        op::API_CALL,
        json!({"name":"wx.getBatteryInfoSync"}),
    ));
    assert_eq!(
        battery_sync.messages[0].payload["result"]["errMsg"],
        "getBatteryInfoSync:ok"
    );

    let brightness = session.dispatch(request(
        "brightness",
        op::API_CALL,
        json!({"name":"wx.getScreenBrightness"}),
    ));
    assert_eq!(brightness.messages[0].payload["ok"], true);
    assert_eq!(
        brightness.messages[0].payload["result"]["errMsg"],
        "getScreenBrightness:ok"
    );
    assert_eq!(brightness.messages[0].payload["result"]["value"], 1.0);
    let set_brightness = session.dispatch(request(
        "brightness-set",
        op::API_CALL,
        json!({"name":"wx.setScreenBrightness", "value":0.42}),
    ));
    assert_eq!(set_brightness.messages[0].payload["ok"], true);
    assert_eq!(
        set_brightness.messages[0].payload["result"]["errMsg"],
        "setScreenBrightness:ok"
    );
    let brightness_after = session.dispatch(request(
        "brightness-after",
        op::API_CALL,
        json!({"name":"wx.getScreenBrightness"}),
    ));
    assert_eq!(
        brightness_after.messages[0].payload["result"]["value"],
        0.42
    );

    let account = session.dispatch(request(
        "account-info",
        op::API_CALL,
        json!({"name":"wx.getAccountInfoSync"}),
    ));
    assert_eq!(account.messages[0].payload["ok"], true);
    assert_eq!(
        account.messages[0].payload["result"]["miniProgram"]["envVersion"],
        "develop"
    );

    let ext_sync = session.dispatch(request(
        "ext-config-sync",
        op::API_CALL,
        json!({"name":"wx.getExtConfigSync"}),
    ));
    assert_eq!(
        ext_sync.messages[0].payload["result"]["extConfig"]["source"],
        "fixture"
    );
    let ext_async = session.dispatch(request(
        "ext-config-async",
        op::API_CALL,
        json!({"name":"wx.getExtConfig"}),
    ));
    assert_eq!(
        ext_async.messages[0].payload["result"]["extConfig"]["revision"],
        2
    );
    assert_eq!(
        ext_async.messages[0].payload["result"]["errMsg"],
        "getExtConfig:ok"
    );

    let request_result = session.dispatch(request(
        "request",
        op::API_CALL,
        json!({"name":"wx.request", "url":"https://example.test/data"}),
    ));
    assert_eq!(
        request_result.messages[0].payload["result"]["statusCode"],
        200
    );

    let clipboard = session.dispatch(request(
        "clipboard",
        op::API_CALL,
        json!({"name":"wx.setClipboardData", "data":"hello"}),
    ));
    assert_eq!(clipboard.messages[0].payload["ok"], true);
    let read_clipboard = session.dispatch(request(
        "clipboard-read",
        op::API_CALL,
        json!({"name":"wx.getClipboardData"}),
    ));
    assert_eq!(
        read_clipboard.messages[0].payload["result"]["data"],
        "hello"
    );

    let toast = session.dispatch(request(
        "toast",
        op::API_CALL,
        json!({"name":"wx.showToast", "title":"Saved"}),
    ));
    assert_eq!(
        toast.messages[0].payload["result"]["errMsg"],
        "showToast:ok"
    );
    let modal = session.dispatch(request(
        "modal",
        op::API_CALL,
        json!({"name":"wx.showModal", "content":"Continue?"}),
    ));
    assert_eq!(modal.messages[0].payload["result"]["confirm"], true);
    let action = session.dispatch(request(
        "action-sheet",
        op::API_CALL,
        json!({"name":"wx.showActionSheet", "itemList":["One"]}),
    ));
    assert_eq!(action.messages[0].payload["result"]["tapIndex"], 0);
    let scroll = session.dispatch(request(
        "scroll",
        op::API_CALL,
        json!({"name":"wx.pageScrollTo", "scrollTop":120}),
    ));
    // A provider record cannot stand in for an actual page/frame scroll.
    assert_eq!(scroll.messages[0].payload["error"]["code"], "ERR_RENDER");
    let nav_bar = session.dispatch(request(
            "nav-bar",
            op::API_CALL,
            json!({"name":"wx.setNavigationBarColor", "frontColor":"#ffffff", "backgroundColor":"#000000"}),
        ));
    assert_eq!(
        nav_bar.messages[0].payload["result"]["errMsg"],
        "setNavigationBarColor:ok"
    );
    session.set_provider(Box::new(
        SandboxProvider::new()
            .grant("photos/camera")
            .grant("location"),
    ));
    let scan = session.dispatch(request(
        "scan",
        op::API_CALL,
        json!({"name":"wx.scanCode", "scanType":["qrCode"]}),
    ));
    assert_eq!(scan.messages[0].payload["result"]["errMsg"], "scanCode:ok");
    let chosen = session.dispatch(request(
        "choose-location",
        op::API_CALL,
        json!({"name":"wx.chooseLocation"}),
    ));
    assert_eq!(
        chosen.messages[0].payload["result"]["errMsg"],
        "chooseLocation:ok"
    );
    let opened = session.dispatch(request(
        "open-location",
        op::API_CALL,
        json!({"name":"wx.openLocation", "latitude": 31.2304, "longitude": 121.4737}),
    ));
    assert_eq!(
        opened.messages[0].payload["result"]["errMsg"],
        "openLocation:ok"
    );
    let location_start = session.dispatch(request(
        "location-start",
        op::API_CALL,
        json!({"name":"wx.startLocationUpdate", "type":"gcj02"}),
    ));
    assert_eq!(
        location_start.messages[0].payload["result"]["errMsg"],
        "startLocationUpdate:ok"
    );
    let audio_create = session.dispatch(request(
        "audio-create",
        op::API_CALL,
        json!({"name":"wx.innerAudioContext", "contextId":"audio-1", "command":"create"}),
    ));
    assert_eq!(audio_create.messages[0].payload["result"]["paused"], true);
    let audio_play_without_source = session.dispatch(request(
        "audio-play-invalid",
        op::API_CALL,
        json!({"name":"wx.innerAudioContext", "contextId":"audio-1", "command":"play"}),
    ));
    assert_eq!(audio_play_without_source.messages[0].payload["ok"], false);
    assert_eq!(
        audio_play_without_source.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );

    let video_create = session.dispatch(request(
            "video-create",
            op::API_CALL,
            json!({"name":"wx.videoContext", "contextId":"video-1", "videoId":"hero", "command":"create"}),
        ));
    assert_eq!(video_create.messages[0].payload["ok"], true);
    let video_play = session.dispatch(request(
        "video-play",
        op::API_CALL,
        json!({"name":"wx.videoContext", "contextId":"video-1", "command":"play"}),
    ));
    assert_eq!(video_play.messages[0].payload["result"]["playing"], true);
    let video_bad_direction = session.dispatch(request(
            "video-direction",
            op::API_CALL,
            json!({"name":"wx.videoContext", "contextId":"video-1", "command":"requestFullScreen", "direction":"landscape"}),
        ));
    assert_eq!(
        video_bad_direction.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );

    let camera_can_use = session.dispatch(request(
        "camera-can-use",
        op::API_CALL,
        json!({"name":"wx.canIUse", "capability":"wx.createCameraContext"}),
    ));
    assert_eq!(camera_can_use.messages[0].payload["result"], true);
    let camera_create = session.dispatch(request(
        "camera-create",
        op::API_CALL,
        json!({"name":"wx.cameraContext", "contextId":"camera-1", "command":"create"}),
    ));
    assert_eq!(
        camera_create.messages[0].payload["result"]["recording"],
        false
    );
    let camera_capture = session.dispatch(request(
            "camera-capture",
            op::API_CALL,
            json!({"name":"wx.cameraContext", "contextId":"camera-1", "command":"takePhoto", "quality":"high"}),
        ));
    assert_eq!(camera_capture.messages[0].payload["ok"], false);
    assert_eq!(
        camera_capture.messages[0].payload["error"]["code"],
        "ERR_UNSUPPORTED_CAPABILITY"
    );

    let navigate = session.dispatch(request(
        "navigate",
        op::API_CALL,
        json!({"name":"wx.navigateTo", "url":"pages/detail/index", "query":{"id":7}}),
    ));
    assert_eq!(navigate.messages[0].payload["ok"], true);
    assert_eq!(navigate.messages[0].payload["page"]["query"]["id"], "7");
}

#[test]
fn permission_apis_expose_scope_state_and_stable_denials() {
    let mut permission_manifest = manifest();
    for name in [
        "wx.authorize",
        "wx.openSetting",
        "wx.getSetting",
        "wx.getAppAuthorizeSetting",
    ] {
        permission_manifest
            .capabilities
            .insert(name.into(), CapabilitySupport::Partial);
    }
    permission_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(permission_manifest, SessionConfig::default()).unwrap();
    session.set_provider(Box::new(SandboxProvider::new().grant("location")));
    session.dispatch(request("init", op::APP_INIT, json!({})));

    let can_use = session.dispatch(request(
        "can-use",
        op::API_CALL,
        json!({"name": "wx.canIUse", "capability": "wx.getSetting"}),
    ));
    assert_eq!(can_use.messages[0].payload["result"], true);

    let authorized = session.dispatch(request(
        "authorize",
        op::API_CALL,
        json!({"name": "wx.authorize", "scope": "scope.userLocation"}),
    ));
    assert_eq!(
        authorized.messages[0].payload["result"]["errMsg"],
        "authorize:ok"
    );

    let settings = session.dispatch(request(
        "settings",
        op::API_CALL,
        json!({"name": "wx.getSetting"}),
    ));
    assert_eq!(
        settings.messages[0].payload["result"]["errMsg"],
        "getSetting:ok"
    );
    assert_eq!(
        settings.messages[0].payload["result"]["authSetting"]["scope.userLocation"],
        true
    );
    assert_eq!(
        settings.messages[0].payload["result"]["authSetting"]["scope.camera"],
        false
    );

    let app_settings = session.dispatch(request(
        "app-settings",
        op::API_CALL,
        json!({"name": "wx.getAppAuthorizeSetting"}),
    ));
    assert_eq!(
        app_settings.messages[0].payload["result"]["locationAuthorized"],
        "authorized"
    );
    assert_eq!(
        app_settings.messages[0].payload["result"]["cameraAuthorized"],
        "not determined"
    );

    let denied = session.dispatch(request(
        "denied",
        op::API_CALL,
        json!({"name": "wx.authorize", "scope": "scope.camera"}),
    ));
    assert_eq!(
        denied.messages[0].payload["error"]["code"],
        "ERR_PERMISSION_DENIED"
    );

    let opened = session.dispatch(request(
        "open-setting",
        op::API_CALL,
        json!({"name": "wx.openSetting"}),
    ));
    assert_eq!(
        opened.messages[0].payload["result"]["errMsg"],
        "openSetting:ok"
    );
}

#[test]
fn provider_auth_session_keeps_login_and_check_session_stateful() {
    let mut provider_manifest = manifest();
    for name in ["wx.login", "wx.checkSession"] {
        provider_manifest
            .capabilities
            .insert(name.into(), CapabilitySupport::Partial);
    }
    provider_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(provider_manifest, SessionConfig::default()).unwrap();
    session.set_provider(Box::new(
        SandboxProvider::new()
            .grant("account")
            .with_login_code("runtime-login-code"),
    ));
    session.dispatch(request("init", op::APP_INIT, json!({})));

    let before_login = session.dispatch(request(
        "check-before-login",
        op::API_CALL,
        json!({"name": "wx.checkSession"}),
    ));
    assert_eq!(
        before_login.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert_eq!(
        before_login.messages[0].payload["error"]["message"],
        "checkSession:fail session expired"
    );

    let login = session.dispatch(request("login", op::API_CALL, json!({"name": "wx.login"})));
    assert_eq!(
        login.messages[0].payload["result"]["code"],
        "runtime-login-code"
    );
    assert_eq!(login.messages[0].payload["result"]["errMsg"], "login:ok");

    let after_login = session.dispatch(request(
        "check-after-login",
        op::API_CALL,
        json!({"name": "wx.checkSession"}),
    ));
    assert_eq!(
        after_login.messages[0].payload["result"]["errMsg"],
        "checkSession:ok"
    );
}

#[test]
fn provider_user_profile_requires_desc_and_preserves_snapshot_shape() {
    let mut provider_manifest = manifest();
    provider_manifest
        .capabilities
        .insert("wx.getUserProfile".into(), CapabilitySupport::Partial);
    provider_manifest.refresh_integrity().unwrap();
    let profile = UserProfileSnapshot {
        nick_name: "Ada".into(),
        avatar_url: "https://example.test/avatar.png".into(),
        gender: 1,
        country: "US".into(),
        province: "CA".into(),
        city: "San Francisco".into(),
        language: "en".into(),
    };
    let mut session = Session::new(provider_manifest, SessionConfig::default()).unwrap();
    session.set_provider(Box::new(
        SandboxProvider::new()
            .grant("profile")
            .with_user_profile(profile.clone()),
    ));
    session.dispatch(request("init", op::APP_INIT, json!({})));

    let missing_desc = session.dispatch(request(
        "profile-missing-desc",
        op::API_CALL,
        json!({"name": "wx.getUserProfile"}),
    ));
    assert_eq!(
        missing_desc.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert!(missing_desc.messages[0].payload["error"]["message"]
        .as_str()
        .unwrap()
        .contains("desc"));

    let success = session.dispatch(request(
        "profile-success",
        op::API_CALL,
        json!({"name": "wx.getUserProfile", "desc": "Personalize your profile"}),
    ));
    assert_eq!(success.messages[0].payload["ok"], true);
    assert_eq!(
        success.messages[0].payload["result"]["errMsg"],
        "getUserProfile:ok"
    );
    assert_eq!(
        success.messages[0].payload["result"]["userInfo"],
        serde_json::to_value(profile).unwrap()
    );
    let raw_data = success.messages[0].payload["result"]["rawData"]
        .as_str()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(raw_data).unwrap(),
        success.messages[0].payload["result"]["userInfo"]
    );
    assert_eq!(success.messages[0].payload["result"]["encryptedData"], "");
    assert_eq!(success.messages[0].payload["result"]["iv"], "");
}

#[test]
fn provider_save_file_copies_content_and_reports_missing_temp_path() {
    let mut provider_manifest = manifest();
    // Keep only the historical manager capability here to verify that
    // legacy manifests still negotiate the global wx.saveFile alias.
    provider_manifest
        .capabilities
        .insert("wx.getFileSystemManager".into(), CapabilitySupport::Partial);
    provider_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(provider_manifest, SessionConfig::default()).unwrap();
    session.set_provider(Box::new(
        SandboxProvider::new().seed_file("/tmp/source.txt", "hello"),
    ));
    session.dispatch(request("init", op::APP_INIT, json!({})));

    let saved = session.dispatch(request(
        "save",
        op::API_CALL,
        json!({
            "name": "wx.saveFile",
            "tempFilePath": "/tmp/source.txt",
            "filePath": "/saved/report.txt"
        }),
    ));
    assert_eq!(saved.messages[0].payload["ok"], true);
    assert_eq!(
        saved.messages[0].payload["result"]["savedFilePath"],
        "saved/report.txt"
    );

    let read = session.dispatch(request(
        "read",
        op::API_CALL,
        json!({"name":"wx.fs.readFile", "filePath":"/saved/report.txt"}),
    ));
    assert_eq!(read.messages[0].payload["result"]["data"], "hello");

    let missing = session.dispatch(request(
        "missing",
        op::API_CALL,
        json!({"name":"wx.saveFile", "tempFilePath":"/tmp/missing.txt"}),
    ));
    assert_eq!(
        missing.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert!(missing.messages[0].payload["error"]["message"]
        .as_str()
        .unwrap()
        .contains("tempFilePath not found"));
}

#[test]
fn provider_network_errors_preserve_permission_timeout_and_cancel_codes() {
    let mut provider_manifest = manifest();
    provider_manifest
        .capabilities
        .insert("wx.request".into(), CapabilitySupport::Partial);
    provider_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(provider_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("init", op::APP_INIT, json!({})));

    let denied = session.dispatch(request(
        "denied",
        op::API_CALL,
        json!({"name":"wx.request", "url":"deny://network"}),
    ));
    assert_eq!(
        denied.messages[0].payload["error"]["code"],
        "ERR_PERMISSION_DENIED"
    );

    let timed_out = session.dispatch(request(
        "timeout",
        op::API_CALL,
        json!({"name":"wx.request", "url":"timeout://network"}),
    ));
    assert_eq!(
        timed_out.messages[0].payload["error"]["code"],
        "ERR_TIMEOUT"
    );

    session.dispatch(request(
        "cancel",
        op::CANCEL,
        json!({"cancelToken":"network-request"}),
    ));
    let mut cancelled = request(
        "cancelled-request",
        op::API_CALL,
        json!({"name":"wx.request", "url":"https://example.test"}),
    );
    cancelled.cancel_token = Some("network-request".into());
    assert_eq!(
        session.dispatch(cancelled).messages[0].payload["error"]["code"],
        "ERR_CANCELLED"
    );

    let mut expired = request(
        "expired-request",
        op::API_CALL,
        json!({"name":"wx.request", "url":"https://example.test"}),
    );
    expired.deadline_ns = Some(1);
    assert_eq!(
        session.dispatch(expired).messages[0].payload["error"]["code"],
        "ERR_TIMEOUT"
    );
}

#[test]
fn navigation_target_separates_and_decodes_url_query() {
    let mut app_manifest = manifest();
    app_manifest.routes.push(container_ir::Route {
        id: "route:detail".into(),
        path: "pages/detail/index".into(),
        kind: container_ir::RouteKind::Page,
        config: None,
        entry_module: "pages/detail/index.js".into(),
    });
    let (path, query) = navigation_target(
        &app_manifest,
        "wx.navigateTo",
        Some("/pages/detail/index?id=7&name=hello%20world#ignored"),
        Some(&json!({"id": 8, "flag": true})),
    )
    .expect("navigation URL is valid");
    assert_eq!(path.as_deref(), Some("pages/detail/index"));
    assert_eq!(query["id"], "8");
    assert_eq!(query["name"], "hello world");
    assert_eq!(query["flag"], "true");
}

#[test]
fn switch_tab_requires_declared_tab_route() {
    let mut app_manifest = manifest();
    app_manifest.routes.push(container_ir::Route {
        id: "route:page".into(),
        path: "pages/index/index".into(),
        kind: container_ir::RouteKind::Page,
        config: None,
        entry_module: "pages/index/index.js".into(),
    });
    let error = navigation_target(
        &app_manifest,
        "wx.switchTab",
        Some("pages/index/index"),
        None,
    )
    .expect_err("switchTab must reject a non-tab route");
    assert!(error.to_string().contains("requires a tab route"));
}

#[test]
fn navigate_to_and_redirect_to_reject_tab_routes_before_stack_mutation() {
    let mut app_manifest = manifest();
    app_manifest
        .capabilities
        .insert("wx.navigateTo".into(), CapabilitySupport::Partial);
    app_manifest
        .capabilities
        .insert("wx.redirectTo".into(), CapabilitySupport::Partial);
    app_manifest.routes.push(container_ir::Route {
        id: "route:home".into(),
        path: "pages/home/index".into(),
        kind: container_ir::RouteKind::Tab,
        config: None,
        entry_module: "pages/home/index.js".into(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("init", op::APP_INIT, json!({})));

    for (id, name) in [
        ("navigate-tab", "wx.navigateTo"),
        ("redirect-tab", "wx.redirectTo"),
    ] {
        let result = session.dispatch(request(
            id,
            op::API_CALL,
            json!({"name": name, "url": "pages/home/index"}),
        ));
        assert_eq!(
            result.messages[0].payload["error"]["code"], "ERR_INVALID_REQUEST",
            "{name} should reject tab routes"
        );
        assert_eq!(session.app_service().pages().len(), 0);
    }
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_navigation_rejects_tab_route_before_lifecycle() {
    let mut app_manifest = manifest();
    app_manifest
        .capabilities
        .insert("wx.navigateTo".into(), CapabilitySupport::Partial);
    app_manifest.routes.push(container_ir::Route {
        id: "route:home".into(),
        path: "pages/home/index".into(),
        kind: container_ir::RouteKind::Tab,
        config: None,
        entry_module: "pages/home/index.js".into(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        app_manifest,
        SessionConfig {
            engine: EngineKind::Quickjs,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    session.dispatch(request("init", op::APP_INIT, json!({})));
    let result = session.dispatch(request(
        "navigate-tab",
        op::API_CALL,
        json!({"name": "wx.navigateTo", "url": "pages/home/index"}),
    ));
    assert_eq!(
        result.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert!(session.app_service().pages().is_empty());
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_navigation_rejects_tab_route_before_lifecycle() {
    let mut app_manifest = manifest();
    app_manifest
        .capabilities
        .insert("wx.navigateTo".into(), CapabilitySupport::Partial);
    app_manifest.routes.push(container_ir::Route {
        id: "route:home".into(),
        path: "pages/home/index".into(),
        kind: container_ir::RouteKind::Tab,
        config: None,
        entry_module: "pages/home/index.js".into(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        app_manifest,
        SessionConfig {
            engine: EngineKind::V8,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    session.dispatch(request("init", op::APP_INIT, json!({})));
    let result = session.dispatch(request(
        "navigate-tab",
        op::API_CALL,
        json!({"name": "wx.navigateTo", "url": "pages/home/index"}),
    ));
    assert_eq!(
        result.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert!(session.app_service().pages().is_empty());
}

#[test]
fn switch_tab_unloads_nested_pages_and_reuses_cached_tab_state() {
    let mut app_manifest = manifest();
    app_manifest
        .capabilities
        .insert("wx.switchTab".into(), CapabilitySupport::Partial);
    app_manifest
        .capabilities
        .insert("wx.navigateTo".into(), CapabilitySupport::Partial);
    app_manifest.routes.extend([
        container_ir::Route {
            id: "route:home".into(),
            path: "pages/home/index".into(),
            kind: container_ir::RouteKind::Tab,
            config: None,
            entry_module: "pages/home/index.js".into(),
        },
        container_ir::Route {
            id: "route:settings".into(),
            path: "pages/settings/index".into(),
            kind: container_ir::RouteKind::Tab,
            config: None,
            entry_module: "pages/settings/index.js".into(),
        },
        container_ir::Route {
            id: "route:detail".into(),
            path: "pages/detail/index".into(),
            kind: container_ir::RouteKind::Page,
            config: None,
            entry_module: "pages/detail/index.js".into(),
        },
    ]);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    session.dispatch(request("init", op::APP_INIT, json!({})));

    let home = session.dispatch(request(
        "home",
        op::API_CALL,
        json!({"name": "wx.switchTab", "url": "pages/home/index"}),
    ));
    assert_eq!(home.messages[0].payload["ok"], true);
    let home_id = home.messages[0].payload["pageId"].as_u64().unwrap();
    session.dispatch(request(
        "patch-home",
        op::DATA_PATCH_BATCH,
        json!({
            "pageId": home_id,
            "patches": [{"path": "selected", "op": "set", "value": "home"}]
        }),
    ));

    session.dispatch(request(
        "detail",
        op::API_CALL,
        json!({"name": "wx.navigateTo", "url": "pages/detail/index"}),
    ));
    assert_eq!(session.app_service().pages().len(), 2);
    let settings = session.dispatch(request(
        "settings",
        op::API_CALL,
        json!({"name": "wx.switchTab", "url": "pages/settings/index"}),
    ));
    assert_eq!(settings.messages[0].payload["ok"], true);
    assert_eq!(session.app_service().pages().len(), 1);
    assert_eq!(
        session.app_service().pages().current().unwrap().path,
        "pages/settings/index"
    );
    assert!(session.app_service().pages().get(PageId(home_id)).is_none());

    let home_again = session.dispatch(request(
        "home-again",
        op::API_CALL,
        json!({"name": "wx.switchTab", "url": "pages/home/index"}),
    ));
    assert_eq!(home_again.messages[0].payload["ok"], true);
    assert_eq!(home_again.messages[0].payload["pageId"], home_id);
    let page = session.app_service().pages().current().unwrap();
    assert_eq!(page.path, "pages/home/index");
    assert_eq!(page.data["selected"], "home");
    assert_eq!(session.app_service().pages().len(), 1);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_switch_tab_does_not_hide_an_already_hidden_tab_root() {
    let source = br#"
            globalThis.__navLog = [];
            App({});
            Page({
              onLoad() { globalThis.__navLog.push('home.load'); },
              onShow() { globalThis.__navLog.push('home.show'); },
              onReady() { globalThis.__navLog.push('home.ready'); },
              onHide() { globalThis.__navLog.push('home.hide'); }
            });
            Page({ onUnload() { globalThis.__navLog.push('detail.unload'); } });
            Page({
              onLoad() { globalThis.__navLog.push('settings.load'); },
              onShow() { globalThis.__navLog.push('settings.show'); },
              onReady() { globalThis.__navLog.push('settings.ready'); },
              onHide() { globalThis.__navLog.push('settings.hide'); }
            });
            exports.readLog = () => globalThis.__navLog;
        "#;
    let mut app_manifest = manifest();
    app_manifest
        .capabilities
        .insert("wx.switchTab".into(), CapabilitySupport::Partial);
    app_manifest
        .capabilities
        .insert("wx.navigateTo".into(), CapabilitySupport::Partial);
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.routes.extend([
        container_ir::Route {
            id: "route:home".into(),
            path: "pages/home/index".into(),
            kind: container_ir::RouteKind::Tab,
            config: None,
            entry_module: "pages/home/index.js".into(),
        },
        container_ir::Route {
            id: "route:detail".into(),
            path: "pages/detail/index".into(),
            kind: container_ir::RouteKind::Page,
            config: None,
            entry_module: "pages/detail/index.js".into(),
        },
        container_ir::Route {
            id: "route:settings".into(),
            path: "pages/settings/index".into(),
            kind: container_ir::RouteKind::Tab,
            config: None,
            entry_module: "pages/settings/index.js".into(),
        },
    ]);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules": [{"id": "module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    session.dispatch(request(
        "home",
        op::API_CALL,
        json!({"name": "wx.switchTab", "url": "pages/home/index"}),
    ));
    session.dispatch(request(
        "detail",
        op::API_CALL,
        json!({"name": "wx.navigateTo", "url": "pages/detail/index"}),
    ));
    session.dispatch(request(
        "settings",
        op::API_CALL,
        json!({"name": "wx.switchTab", "url": "pages/settings/index"}),
    ));
    session.dispatch(request(
        "home-again",
        op::API_CALL,
        json!({"name": "wx.switchTab", "url": "pages/home/index"}),
    ));
    let log = session.dispatch(request(
        "log",
        op::MODULE_CALL,
        json!({"moduleId": "module:app.js", "export": "readLog", "args": []}),
    ));
    let values = log.messages[0].payload["result"].as_array().unwrap();
    assert_eq!(values[0], "home.load");
    assert_eq!(values[1], "home.show");
    assert_eq!(values[2], "home.ready");
    assert_eq!(values[3], "home.hide");
    assert_eq!(values[4], "detail.unload");
    assert_eq!(values[5], "settings.load");
    assert_eq!(values[6], "settings.show");
    assert_eq!(values[7], "settings.ready");
    assert_eq!(values[8], "settings.hide");
    assert_eq!(values[9], "home.show");
    assert_eq!(values.len(), 10);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_sync_provider_snapshot_and_filesystem_manager_are_available_to_modules() {
    let source = br#"
            const initial = wx.getSystemInfoSync();
            const appBase = wx.getAppBaseInfo();
            const device = wx.getDeviceInfo();
            const window = wx.getWindowInfo();
            const menu = wx.getMenuButtonBoundingClientRect();
            const launch = wx.getLaunchOptionsSync();
            App({});
            Page({});
            exports.run = function() {
              const manager = wx.getFileSystemManager();
              const syncData = manager.readFileSync('/hello.txt', 'utf8');
              manager.readFile({
                filePath: '/hello.txt',
                success(value) { globalThis.__file_data = value.data; },
                complete() { globalThis.__file_complete = true; }
              });
              return {
                sdk: initial.SDKVersion,
                appVersion: appBase.version,
                platform: device.platform,
                width: window.windowWidth,
                menuWidth: menu.width,
                menuHeight: menu.height,
                scene: launch.scene,
                hasRead: typeof manager.readFile === 'function',
                syncData
              };
            };
            exports.status = function() {
              return { data: globalThis.__file_data, complete: !!globalThis.__file_complete };
            };
        "#;
    let mut app_manifest = manifest();
    for name in [
        "wx.getSystemInfoSync",
        "wx.getAppBaseInfo",
        "wx.getDeviceInfo",
        "wx.getWindowInfo",
        "wx.getMenuButtonBoundingClientRect",
        "wx.getLaunchOptionsSync",
        "wx.getFileSystemManager",
    ] {
        app_manifest
            .capabilities
            .insert(name.into(), CapabilitySupport::Partial);
    }
    app_manifest.modules.push(Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source),
        format: ModuleFormat::Commonjs,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    session.set_provider(Box::new(
        SandboxProvider::new().seed_file("/hello.txt", "hello"),
    ));
    let init = session.dispatch(request(
        "sync-provider-init",
        op::APP_INIT,
        json!({"modules": [{"id":"module:app.js", "source": String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let run = session.dispatch(request(
        "sync-provider-run",
        op::MODULE_CALL,
        json!({"moduleId":"module:app.js", "export":"run", "args": []}),
    ));
    assert_eq!(run.messages[0].payload["result"][0]["sdk"], "3.17.4");
    assert_eq!(run.messages[0].payload["result"][0]["width"], 0);
    assert_eq!(run.messages[0].payload["result"][0]["menuWidth"], 0);
    assert_eq!(run.messages[0].payload["result"][0]["menuHeight"], 0);
    assert_eq!(run.messages[0].payload["result"][0]["hasRead"], true);
    assert_eq!(run.messages[0].payload["result"][0]["syncData"], "hello");
    let status = session.dispatch(request(
        "sync-provider-status",
        op::MODULE_CALL,
        json!({"moduleId":"module:app.js", "export":"status", "args": []}),
    ));
    assert_eq!(status.messages[0].payload["result"][0]["data"], "hello");
    assert_eq!(status.messages[0].payload["result"][0]["complete"], true);
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn storage_engine_bridge_conformance(engine: EngineKind) {
    let source = br#"
          wx.setStorageSync('module-scope', { value: 1 });
          wx.onNetworkStatusChange(function() {
            wx.setStorageSync('network', wx.getStorageSync('host'));
          });
          exports.write = function() {
            wx.setStorageSync('script', { value: 2 });
            wx.setStorageSync('undefined', undefined);
            wx.setStorageSync('null', null);
            return true;
          };
          exports.read = function() {
            const host = wx.getStorageSync('host');
            return { module: wx.getStorageSync('module-scope'), host: host,
              script: wx.getStorageSync('script'),
              undefinedValue: wx.getStorageSync('undefined') === undefined,
              nullValue: wx.getStorageSync('null') === null };
          };
          exports.throwAfterWrite = function() {
            wx.setStorageSync('before-throw', 9);
            throw new Error('expected fixture error');
          };
          exports.remove = function() { wx.removeStorageSync('script'); };
          exports.clear = function() { wx.clearStorageSync(); };
          exports.schedule = function() {
            setTimeout(function() { wx.setStorageSync('timer', wx.getStorageSync('host')); }, 1);
          };
        "#;
    let mut session = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true, "{init:?}");
    assert_eq!(
        session.app_service().storage().get("module-scope"),
        Some(&json!({"value":1}))
    );
    let call = |session: &mut Session, export: &str| {
        session.dispatch(request(
            export,
            op::MODULE_CALL,
            json!({"moduleId":"module:app", "export":export, "args":[]}),
        ))
    };
    assert_eq!(call(&mut session, "write").messages[0].payload["ok"], true);
    assert_eq!(
        session.app_service().storage().get("script"),
        Some(&json!({"value":2}))
    );
    assert!(session.app_service().storage().is_undefined("undefined"));
    let host = session.dispatch(request(
        "host",
        op::API_CALL,
        json!({"name":"wx.setStorageSync", "key":"host", "data":{"value":3}}),
    ));
    assert_eq!(host.messages[0].payload["result"], Value::Null);
    let read = call(&mut session, "read");
    assert_eq!(
        read.messages[0].payload["result"][0],
        json!({
            "module":{"value":1},"host":{"value":3},"script":{"value":2},
            "undefinedValue":true,"nullValue":true
        })
    );
    let get = session.dispatch(request(
        "get",
        op::API_CALL,
        json!({"name":"wx.getStorageSync", "key":"script"}),
    ));
    assert_eq!(get.messages[0].payload["result"], json!({"value":2}));
    assert_eq!(
        call(&mut session, "schedule").messages[0].payload["ok"],
        true
    );
    session.dispatch(request(
        "host-before-timer",
        op::API_CALL,
        json!({"name":"wx.setStorageSync", "key":"host", "data":{"value":4}}),
    ));
    let timer_events = session.poll_timers(u64::MAX);
    assert_eq!(
        session.app_service().storage().get("timer"),
        Some(&json!({"value":4}))
    );
    let timer_kind = if engine == EngineKind::V8 {
        "v8.timer"
    } else {
        "quickjs.timer"
    };
    assert!(timer_events
        .messages
        .iter()
        .any(|message| message.payload["type"] == timer_kind));
    assert!(session.poll_timers(u64::MAX).messages.is_empty());
    session.dispatch(request(
        "host-before-network",
        op::API_CALL,
        json!({"name":"wx.setStorageSync", "key":"host", "data":{"value":5}}),
    ));
    session
        .notify_network_status_change(NetworkType::FiveG)
        .unwrap();
    assert_eq!(
        session.app_service().storage().get("network"),
        Some(&json!({"value":5}))
    );
    let failure = call(&mut session, "throwAfterWrite");
    assert_eq!(failure.messages[0].payload["ok"], false);
    assert_eq!(
        session.app_service().storage().get("before-throw"),
        Some(&json!(9))
    );
    assert_eq!(call(&mut session, "remove").messages[0].payload["ok"], true);
    assert!(!session.app_service().storage().contains_key("script"));
    assert_eq!(call(&mut session, "clear").messages[0].payload["ok"], true);
    assert!(session.app_service().storage().is_empty());
    drop(session);

    // Lazy module.load has its own batch boundary; module-scope writes
    // must already be visible before any exported function is called.
    let mut lazy = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    lazy.dispatch(request("lazy-init", op::APP_INIT, json!({})));
    let loaded = lazy.dispatch(request(
        "lazy-load",
        op::MODULE_LOAD,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(loaded.messages[0].payload["ok"], true);
    assert_eq!(
        lazy.app_service().storage().get("module-scope"),
        Some(&json!({"value":1}))
    );
    let mut restored = container_core::MemoryStorage::default();
    restored.set("host", json!({"value":8})).unwrap();
    *lazy.app_service_mut().storage_mut() = restored;
    let read = call(&mut lazy, "read");
    assert_eq!(
        read.messages[0].payload["result"][0]["host"],
        json!({"value":8})
    );
    assert_eq!(read.messages[0].payload["result"][0]["module"], "");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_storage_engine_and_host_share_one_store() {
    storage_engine_bridge_conformance(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_storage_engine_and_host_share_one_store() {
    storage_engine_bridge_conformance(EngineKind::V8);
}

#[test]
fn storage_bridge_preserves_async_failure_and_sync_value_shapes() {
    let mut session = session();
    session.dispatch(request("init", op::APP_INIT, json!({})));
    let missing = session.dispatch(request(
        "missing",
        op::API_CALL,
        json!({"name":"wx.getStorage", "key":"absent"}),
    ));
    assert_eq!(missing.messages[0].payload["ok"], false);
    assert_eq!(missing.messages[0].payload["found"], false);
    assert_eq!(
        missing.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert_eq!(
        missing.messages[0].payload["error"]["errMsg"],
        "wx.getStorage:fail data not found"
    );
    let sync = session.dispatch(request(
        "sync",
        op::API_CALL,
        json!({"name":"wx.getStorageSync", "key":"absent"}),
    ));
    assert_eq!(sync.messages[0].payload["ok"], true);
    assert_eq!(sync.messages[0].payload["result"], "");
    session.dispatch(request(
        "undefined",
        op::API_CALL,
        json!({"name":"wx.setStorageSync", "key":"value", "undefined":true}),
    ));
    let value = session.dispatch(request(
        "get-undefined",
        op::API_CALL,
        json!({"name":"wx.getStorage", "key":"value"}),
    ));
    assert_eq!(value.messages[0].payload["ok"], true);
    assert_eq!(value.messages[0].payload["found"], true);
    assert_eq!(value.messages[0].payload["undefined"], true);
    assert!(value.messages[0].payload["result"].get("data").is_none());
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn initial_page_data_conformance(engine: EngineKind) {
    let source = br#"
          Page({ data: { title: 'registered', keep: true, nested: { default: 1 } } });
          Page({ data: { title: 'before-load', keep: true }, onLoad() {
            this.setData({ observed: this.data.title, title: 'loaded' });
          }});
          exports.snapshot = function() { return { pages: getCurrentPages().map(page => ({ route: page.route, data: page.data })) }; };
        "#;
    let mut manifest = module_manifest(source, ModuleFormat::Commonjs);
    for path in ["static", "hooks"] {
        manifest.routes.push(container_ir::Route {
            id: format!("route:{path}"),
            path: path.into(),
            kind: container_ir::RouteKind::Page,
            config: None,
            entry_module: "module:app".into(),
        });
    }
    manifest
        .capabilities
        .insert("getCurrentPages".into(), CapabilitySupport::Full);
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(
        manifest,
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let push = session.dispatch(request("first", op::PAGE_PUSH, json!({"path":"static"})));
    assert_eq!(push.messages[0].payload["ok"], true);
    let defaults = json!({"title":"registered", "keep":true, "nested":{"default":1}});
    assert_eq!(
        session.app_service().pages().current().unwrap().data,
        defaults
    );
    let duplicate = session.dispatch(request(
        "duplicate",
        op::PAGE_PUSH,
        json!({"path":"static","data":{"title":"injected","nested":{"override":2}}}),
    ));
    assert_eq!(duplicate.messages[0].payload["ok"], true);
    let overrides = json!({"title":"injected","keep":true,"nested":{"override":2}});
    assert_eq!(
        session.app_service().pages().current().unwrap().data,
        overrides
    );
    assert_eq!(
        session.app_service().pages().iter().next().unwrap().data,
        defaults
    );
    let snapshot = session.dispatch(request(
        "snapshot",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"snapshot","args":[]}),
    ));
    assert_eq!(
        snapshot.messages[0].payload["result"][0]["pages"][0]["data"],
        defaults
    );
    assert_eq!(
        snapshot.messages[0].payload["result"][0]["pages"][1]["data"],
        overrides
    );

    let hooks = session.dispatch(request(
        "hooks",
        op::PAGE_PUSH,
        json!({"path":"hooks","data":{"title":"cli-value","extra":3}}),
    ));
    assert_eq!(hooks.messages[0].payload["ok"], true);
    assert_eq!(
        session.app_service().pages().current().unwrap().data,
        json!({"title":"loaded","keep":true,"observed":"cli-value","extra":3})
    );
    let replacement = session.dispatch(request(
        "replace",
        op::PAGE_REPLACE,
        json!({"path":"static","data":{"title":"replacement"}}),
    ));
    assert_eq!(replacement.messages[0].payload["ok"], true);
    assert_eq!(
        session.app_service().pages().current().unwrap().data,
        json!({"title":"replacement","keep":true,"nested":{"default":1}})
    );
    let navigation = session.dispatch(request(
        "navigate",
        op::API_CALL,
        json!({"name":"wx.navigateTo","url":"static"}),
    ));
    assert_eq!(navigation.messages[0].payload["ok"], true);
    assert_eq!(
        session.app_service().pages().current().unwrap().data,
        defaults
    );
    let current_id = session.app_service().pages().current().unwrap().id;
    let invalid = session.dispatch(request(
        "invalid",
        op::PAGE_PUSH,
        json!({"path":"hooks","data":[]}),
    ));
    assert_eq!(invalid.messages[0].payload["ok"], false);
    assert_eq!(
        session.app_service().pages().current().unwrap().id,
        current_id
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_initial_page_data_is_shared_before_lifecycle() {
    initial_page_data_conformance(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_initial_page_data_is_shared_before_lifecycle() {
    initial_page_data_conformance(EngineKind::V8);
}

#[test]
fn storage_api_uses_session_scoped_memory_and_reports_missing_keys() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let set = session.dispatch(request(
        "set",
        op::API_CALL,
        json!({"name":"wx.setStorage", "key":"greeting", "data":{"text":"hello"}}),
    ));
    assert_eq!(set.messages[0].payload["ok"], true);
    let get = session.dispatch(request(
        "get",
        op::API_CALL,
        json!({"name":"wx.getStorage", "key":"greeting"}),
    ));
    assert_eq!(get.messages[0].payload["found"], true);
    assert_eq!(get.messages[0].payload["data"]["text"], "hello");
    let remove = session.dispatch(request(
        "remove",
        op::API_CALL,
        json!({"name":"wx.removeStorage", "key":"greeting"}),
    ));
    assert_eq!(remove.messages[0].payload["removed"], true);
    let missing = session.dispatch(request(
        "missing",
        op::API_CALL,
        json!({"name":"wx.getStorage", "key":"greeting"}),
    ));
    assert_eq!(missing.messages[0].payload["found"], false);
    assert_eq!(session.app_service().storage().len(), 0);
}

#[test]
fn timer_api_can_schedule_poll_and_cancel_without_native_threads() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let set = session.dispatch(request(
        "timer",
        op::API_CALL,
        json!({"name":"setTimeout", "delayMs":1, "callbackId":"cb"}),
    ));
    let timer_id = set.messages[0].payload["timerId"].as_u64().unwrap();
    let due_ns = session
        .app_service()
        .timers()
        .entries()
        .find(|entry| entry.id.0 == timer_id)
        .unwrap()
        .due_ns;
    let fired = session.poll_timers(due_ns);
    assert_eq!(fired.messages.len(), 1);
    assert_eq!(fired.messages[0].payload["timers"][0]["callbackId"], "cb");

    let interval = session.dispatch(request(
        "interval",
        op::API_CALL,
        json!({"name":"setInterval", "delayMs":10}),
    ));
    let interval_id = interval.messages[0].payload["timerId"].as_u64().unwrap();
    let clear = session.dispatch(request(
        "clear",
        op::API_CALL,
        json!({"name":"clearInterval", "timerId":interval_id}),
    ));
    assert_eq!(clear.messages[0].payload["cancelled"], true);
    assert!(session
        .app_service()
        .timers()
        .entries()
        .all(|entry| entry.id.0 != interval_id));
}

#[test]
fn selector_query_reads_committed_frame_in_tree_order() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let frame = json!({
        "frameId": 1,
        "viewport": {"x": 0.0, "y": 0.0, "width": 320.0, "height": 640.0},
        "root": {
            "id": "root",
            "tag": "view",
            "bounds": {"x": 0.0, "y": 0.0, "width": 320.0, "height": 640.0},
            "opacity": 1.0,
            "children": [
                {
                    "id": "hero",
                    "tag": "view",
                    "classes": ["card", "primary"],
                    "dataset": {"itemId": "42"},
                    "attributes": {"id":"hero","data-sim-scope": "component"},
                    "bounds": {"x": 10.0, "y": 20.0, "width": 100.0, "height": 40.0},
                    "opacity": 1.0,
                    "children": []
                },
                {
                    "id": "copy",
                    "attributes": {"id":"copy"},
                    "tag": "text",
                    "classes": ["card"],
                    "bounds": {"x": 10.0, "y": 80.0, "width": 100.0, "height": 20.0},
                    "opacity": 1.0,
                    "children": []
                }
            ]
        }
    });
    let committed = session.dispatch(request("frame", op::RENDER_COMMIT, frame));
    assert_eq!(committed.messages[0].payload["ok"], true);
    let one = session.dispatch(request(
        "select-one",
        op::API_CALL,
        json!({"name":"wx.createSelectorQuery","selector":".card"}),
    ));
    assert_eq!(one.messages[0].payload["count"], 1);
    assert_eq!(one.messages[0].payload["result"]["id"], "hero");
    assert_eq!(one.messages[0].payload["result"]["right"], 110.0);
    let all = session.dispatch(request(
            "select-all",
            op::API_CALL,
            json!({"name":"wx.createSelectorQuery","selector":".card","all":true,"fields":["id","width"]}),
        ));
    assert_eq!(all.messages[0].payload["count"], 2);
    assert_eq!(all.messages[0].payload["result"][1]["id"], "copy");
    assert_eq!(all.messages[0].payload["result"][0]["width"], 100.0);

    let fields = session.dispatch(request(
        "select-fields",
        op::API_CALL,
        json!({"name":"wx.createSelectorQuery","selector":"#hero","fields":["id","dataset"]}),
    ));
    assert_eq!(
        fields.messages[0].payload["result"]["dataset"]["itemId"],
        "42"
    );

    // mpcore's selector fields use a boolean object for projections.  A
    // size-only query must return width/height without leaking the
    // bounding rectangle or node identity, while `class` follows the
    // normalized WXML class token order.
    let projected = session.dispatch(request(
        "select-projection",
        op::API_CALL,
        json!({
            "name":"wx.createSelectorQuery",
            "selector":"#hero",
            "operation":"fields",
            "fields":{"size":true,"properties":["class"]}
        }),
    ));
    assert_eq!(projected.messages[0].payload["result"]["width"], 100.0);
    assert_eq!(projected.messages[0].payload["result"]["height"], 40.0);
    assert_eq!(
        projected.messages[0].payload["result"]["class"],
        "card primary"
    );
    assert!(projected.messages[0].payload["result"].get("id").is_none());
    assert!(projected.messages[0].payload["result"]
        .get("left")
        .is_none());

    let scoped = session.dispatch(request(
            "select-scoped",
            op::API_CALL,
            json!({"name":"wx.createSelectorQuery","selector":".card","scopeId":"component","all":true}),
        ));
    assert_eq!(scoped.messages[0].payload["count"], 1);
    assert_eq!(scoped.messages[0].payload["result"][0]["id"], "hero");

    let batch = session.dispatch(request(
        "select-batch",
        op::API_CALL,
        json!({"name":"wx.createSelectorQuery","queries":[
            {"selector":"#hero","operation":"fields","fields":{"dataset":true,"id":false}},
            {"selector":".card","all":true,"fields":["id"]},
            {"selector":"#missing"},
            {"selector":".card","scopeId":"destroyed-component","all":true},
            {"target":"viewport","operation":"scrollOffset"}
        ]}),
    ));
    assert_eq!(batch.messages[0].payload["ok"], true);
    let result = &batch.messages[0].payload["result"];
    assert_eq!(result.as_array().unwrap().len(), 5);
    assert_eq!(result[0], json!({"dataset":{"itemId":"42"}}));
    assert_eq!(result[1], json!([{"id":"hero"},{"id":"copy"}]));
    assert!(result[2].is_null());
    assert_eq!(result[3], json!([]));
    assert_eq!(result[4]["scrollTop"], 0.0);

    // Missing scopes must return the same empty result through the
    // legacy direct request, never fall through to the global frame.
    let gone = session.dispatch(request(
        "select-disposed-scope",
        op::API_CALL,
        json!({"name":"wx.createSelectorQuery","selector":".card","scopeId":"destroyed-component"}),
    ));
    assert!(gone.messages[0].payload["result"].is_null());
    assert_eq!(gone.messages[0].payload["count"], 0);

    let invalid = session.dispatch(request(
            "select-invalid-batch",
            op::API_CALL,
            json!({"name":"wx.createSelectorQuery","queries":[{"selector":"#hero"},{"selector":"view:hover"}]}),
        ));
    assert_eq!(invalid.messages[0].payload["ok"], false);
    assert_eq!(
        invalid.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn native_selector_batch_conformance(engine: EngineKind) {
    let source = br#"
          const trace = [];
          let result, failure;
          exports.query = function() {
            const query = wx.createSelectorQuery();
            query.select('#hero').fields({id:false,dataset:true}, value => trace.push(['fields',value]));
            query.selectAll('.card').boundingClientRect(value => trace.push(['all',value.length]));
            query.select('#missing').boundingClientRect(value => trace.push(['missing',value]));
            query.exec(values => trace.push(['exec',values.length])).then(values => {result=values;}, error => {failure=error.code;});
          };
          exports.state = function() { return {trace, result, failure:failure || null}; };
        "#;
    let mut session = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let frame = session.dispatch(request("frame", op::RENDER_COMMIT, json!({
            "frameId":1,"viewport":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},
            "root":{"id":"root","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},"opacity":1.0,"children":[
                {"id":"hero","attributes":{"id":"hero"},"classes":["card"],"dataset":{"enabled":"false"},"bounds":{"x":1.0,"y":2.0,"width":30.0,"height":40.0},"opacity":1.0,"children":[]}
            ]}
        })));
    assert_eq!(frame.messages[0].payload["ok"], true);
    let run = session.dispatch(request(
        "query",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"query"}),
    ));
    assert_eq!(run.messages[0].payload["ok"], true);
    let state = session.dispatch(request(
        "state",
        op::MODULE_CALL,
        json!({"moduleId":"module:app","export":"state"}),
    ));
    let value = &state.messages[0].payload["result"][0];
    assert_eq!(
        value["trace"],
        json!([
            ["fields",{"dataset":{"enabled":"false"}}],["all",1],["missing",null],["exec",3]
        ])
    );
    assert_eq!(value["result"][0], json!({"dataset":{"enabled":"false"}}));
    assert_eq!(value["result"][1][0]["id"], "hero");
    assert_eq!(value["result"][1][0]["width"], 30.0);
    assert!(value["result"][2].is_null());
    assert!(value["failure"].is_null());
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_selector_batch_reaches_frame_and_callbacks_through_provider() {
    native_selector_batch_conformance(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_selector_batch_reaches_frame_and_callbacks_through_provider() {
    native_selector_batch_conformance(EngineKind::V8);
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn assert_native_selector_capability_denial(engine: EngineKind) {
    let source = br#"
          let callbackCount = 0;
          let result = null;
          const failures = [];
          const rawFailures = [];
          exports.query = function() {
            const supported = wx.canIUse('createSelectorQuery');
            // Deliberately call even when canIUse is false. The runtime boundary
            // must enforce negotiation rather than trusting application branches.
            const query = wx.createSelectorQuery();
            query.select('#hero').fields({id:true}, () => { callbackCount += 1; });
            query.selectAll('.card').boundingClientRect(() => { callbackCount += 1; });
            query.exec(() => { callbackCount += 1; }).then(
              value => { result = value; },
              error => { failures.push(error); }
            );
            return supported;
          };
          // Simulate an engine effect which bypasses the public facade. The
          // shared Rust helper must independently enforce the same capability.
          exports.rawQuery = function() {
            __container_api_call('wx.createSelectorQuery', {queries:[{selector:'#hero',operation:'fields',fields:{id:true}}]}).then(
              value => { result = value; callbackCount += 1; },
              error => { rawFailures.push(error); }
            );
          };
          exports.state = function() { return {callbackCount, result, failures, rawFailures}; };
        "#;
    for denial in ["manifest", "host", "undeclared"] {
        let mut manifest = module_manifest(source, ModuleFormat::Commonjs);
        let mut config = SessionConfig {
            engine,
            ..SessionConfig::default()
        };
        match denial {
            "manifest" => {
                manifest.capabilities.insert(
                    "wx.createSelectorQuery".into(),
                    CapabilitySupport::Unsupported,
                );
            }
            "host" => {
                config.capabilities.insert(
                    "wx.createSelectorQuery".into(),
                    CapabilitySupport::Unsupported,
                );
            }
            "undeclared" => {
                manifest.capabilities.remove("wx.createSelectorQuery");
            }
            _ => unreachable!(),
        }
        manifest.refresh_integrity().unwrap();
        let mut session = Session::new(manifest, config).unwrap();
        let init = session.dispatch(request(
            "init",
            op::APP_INIT,
            json!({
                "modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]
            }),
        ));
        assert_eq!(init.messages[0].payload["ok"], true, "{denial}");
        let frame = session.dispatch(request("frame", op::RENDER_COMMIT, json!({
                "frameId":1,"viewport":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},
                "root":{"id":"root","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},"opacity":1.0,"children":[
                    {"id":"hero","classes":["card"],"bounds":{"x":1.0,"y":2.0,"width":30.0,"height":40.0},"opacity":1.0,"children":[]}
                ]}
            })));
        assert_eq!(frame.messages[0].payload["ok"], true, "{denial}");

        // Both public bridge forms already enforce the same negotiation;
        // aliases must not reopen the capability at the common helper.
        for name in ["wx.createSelectorQuery", "SelectorQuery"] {
            for payload in [
                json!({"name":name,"selector":"#hero"}),
                json!({"name":name,"queries":[{"selector":"#hero"},{"selector":".card","all":true}]}),
            ] {
                let direct = session.dispatch(request("direct-denied", op::API_CALL, payload));
                assert_eq!(direct.messages[0].payload["ok"], false, "{denial}/{name}");
                assert_eq!(
                    direct.messages[0].payload["error"]["code"], "ERR_UNSUPPORTED_CAPABILITY",
                    "{denial}/{name}"
                );
            }
        }

        for _ in 0..2 {
            let raw = session.dispatch(request(
                "raw-native-denied",
                op::MODULE_CALL,
                json!({"moduleId":"module:app","export":"rawQuery"}),
            ));
            assert_eq!(raw.messages[0].payload["ok"], true, "{denial}");
            let run = session.dispatch(request(
                "native-denied",
                op::MODULE_CALL,
                json!({
                    "moduleId":"module:app","export":"query"
                }),
            ));
            assert_eq!(run.messages[0].payload["ok"], true, "{denial}");
            assert_eq!(
                run.messages[0].payload["result"][0], false,
                "canIUse: {denial}"
            );
        }
        let state = session.dispatch(request(
            "state",
            op::MODULE_CALL,
            json!({
                "moduleId":"module:app","export":"state"
            }),
        ));
        assert_eq!(state.messages[0].payload["ok"], true, "{denial}");
        let value = &state.messages[0].payload["result"][0];
        assert_eq!(value["callbackCount"], 0, "success callbacks: {denial}");
        assert!(value["result"].is_null(), "geometry result: {denial}");
        let failures = value["failures"].as_array().unwrap();
        assert_eq!(
            failures.len(),
            2,
            "one rejection for each native query: {denial}"
        );
        for failure in failures {
            assert_eq!(failure["code"], "ERR_UNSUPPORTED_CAPABILITY", "{denial}");
            assert!(
                failure["errMsg"]
                    .as_str()
                    .unwrap()
                    .starts_with("wx.createSelectorQuery:fail "),
                "{denial}"
            );
        }
        let raw_failures = value["rawFailures"].as_array().unwrap();
        assert_eq!(raw_failures.len(), 2, "raw provider effects: {denial}");
        for failure in raw_failures {
            assert_eq!(failure["code"], "ERR_UNSUPPORTED_CAPABILITY", "{denial}");
            assert_eq!(failure["retryable"], false, "{denial}");
            assert!(
                failure["errMsg"]
                    .as_str()
                    .unwrap()
                    .starts_with("wx.createSelectorQuery:fail "),
                "{denial}"
            );
        }
        assert_eq!(
            session.skia_backend.renderer.last_frame().unwrap().frame_id,
            1,
            "{denial}"
        );
    }
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_selector_capability_denial_rejects_native_and_bridge_queries() {
    assert_native_selector_capability_denial(EngineKind::Quickjs);
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_selector_capability_denial_rejects_native_and_bridge_queries() {
    assert_native_selector_capability_denial(EngineKind::V8);
}

#[test]
fn pointer_event_uses_committed_hit_test_and_dataset() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    session.dispatch(request(
            "frame",
            op::RENDER_COMMIT,
            json!({
                "frameId": 1,
                "viewport": {"x":0.0,"y":0.0,"width":100.0,"height":100.0},
                "root": {"id":"root","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},"opacity":1.0,"children":[
                    {"id":"button","tag":"button","dataset":{"action":"save"},"bounds":{"x":10.0,"y":10.0,"width":40.0,"height":20.0},"opacity":1.0,"children":[]}
                ]}
            }),
        ));
    let event = session.dispatch(request(
        "tap",
        op::EVENT_BATCH,
        json!({"events":[{"type":"tap","x":15.0,"y":15.0}]}),
    ));
    assert_eq!(
        event.messages[0].payload["dispatches"][0]["target"],
        "button"
    );
    assert_eq!(
        event.messages[0].payload["dispatches"][0]["dataset"]["action"],
        "save"
    );
}

#[test]
fn checkbox_group_change_reports_checked_values_and_skips_disabled() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let committed = session.dispatch(request(
        "frame",
        op::RENDER_COMMIT,
        json!({
            "frameId": 1,
            "viewport": {"x":0.0,"y":0.0,"width":100.0,"height":120.0},
            "root": {"id":"group","tag":"checkbox-group","attributes":{"bindchange":"onSelectTalents"},"bounds":{"x":0.0,"y":0.0,"width":100.0,"height":120.0},"opacity":1.0,"children":[
                {"id":"label-0","tag":"label","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":20.0},"opacity":1.0,"children":[
                    {"id":"box-0","tag":"checkbox","attributes":{"value":"0,alpha"},"bounds":{"x":0.0,"y":0.0,"width":20.0,"height":20.0},"opacity":1.0,"children":[]}
                ]},
                {"id":"box-1","tag":"checkbox","attributes":{"value":"1,beta"},"bounds":{"x":0.0,"y":30.0,"width":20.0,"height":20.0},"opacity":1.0,"children":[]},
                {"id":"box-2","tag":"checkbox","attributes":{"value":"2,gamma"},"bounds":{"x":0.0,"y":60.0,"width":20.0,"height":20.0},"opacity":1.0,"children":[]},
                {"id":"box-3","tag":"checkbox","attributes":{"value":"3,delta","disabled":"true"},"bounds":{"x":0.0,"y":90.0,"width":20.0,"height":20.0},"opacity":1.0,"children":[]}
            ]}
        }),
    ));
    assert_eq!(committed.messages[0].payload["ok"], true);
    let change_values = |session: &mut Session, id: &str, y: f64| {
        let event = session.dispatch(request(
            id,
            op::EVENT_BATCH,
            json!({"events":[{"type":"tap","x":10.0,"y":y}]}),
        ));
        event.messages[0].payload["dispatches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|dispatch| dispatch["type"] == "change")
            .map(|dispatch| dispatch["detail"]["value"].clone())
    };
    assert_eq!(
        change_values(&mut session, "tap-0", 10.0),
        Some(json!(["0,alpha"]))
    );
    assert_eq!(
        change_values(&mut session, "tap-1", 40.0),
        Some(json!(["0,alpha", "1,beta"]))
    );
    assert_eq!(
        change_values(&mut session, "tap-2", 70.0),
        Some(json!(["0,alpha", "1,beta", "2,gamma"]))
    );
    assert_eq!(change_values(&mut session, "tap-3", 100.0), None);
    assert_eq!(
        session.checkbox_checked.values().next().map(|values| {
            let mut values: Vec<_> = values.iter().cloned().collect();
            values.sort();
            values
        }),
        Some(vec![
            "0,alpha".to_owned(),
            "1,beta".to_owned(),
            "2,gamma".to_owned()
        ])
    );
}

fn commit_pointer_input_test_frame(session: &mut Session) {
    let committed = session.dispatch(request(
            "pointer-frame",
            op::RENDER_COMMIT,
            json!({
                "frameId": 1,
                "viewport": {"x":0.0,"y":0.0,"width":100.0,"height":100.0},
                // Empty space inside the viewport is also a legal miss. A
                // host-side viewport filter alone cannot implement this.
                "root": {"id":"root","bounds":{"x":10.0,"y":10.0,"width":80.0,"height":80.0},"opacity":1.0,"children":[
                    {"id":"button","attributes":{"bindtap":"onButton"},"dataset":{"action":"save"},"bounds":{"x":10.0,"y":10.0,"width":40.0,"height":20.0},"opacity":1.0,"children":[]}
                ]}
            }),
        ));
    assert_eq!(committed.messages[0].payload["ok"], true);
}

#[test]
fn pointer_viewport_boundary_preserves_interior_overflow_and_rejects_padding() {
    let mut runtime = session();
    runtime.dispatch(request("init", op::APP_INIT, json!({})));
    let committed = runtime.dispatch(request(
            "overflow-frame",
            op::RENDER_COMMIT,
            json!({
                "frameId": 1,
                "viewport": {"x":0.0,"y":0.0,"width":100.0,"height":100.0},
                "root": {"id":"root","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},"opacity":1.0,"children":[
                    {"id":"component-host","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":0.0},"opacity":1.0,"children":[
                        {"id":"native-wrapper","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":0.0},"opacity":1.0,"children":[
                            {"id":"marker","bounds":{"x":24.0,"y":32.0,"width":64.0,"height":48.0},"opacity":1.0,"children":[]},
                            {"id":"top-left-overflow","bounds":{"x":-10.0,"y":-10.0,"width":20.0,"height":20.0},"opacity":1.0,"children":[]},
                            {"id":"bottom-right-overflow","bounds":{"x":90.0,"y":90.0,"width":30.0,"height":30.0},"opacity":1.0,"children":[]}
                        ]}
                    ]}
                ]}
            }),
        ));
    assert_eq!(committed.messages[0].payload["ok"], true);
    let frame = runtime.skia_backend.renderer.last_frame().unwrap();
    assert_eq!(
        frame
            .root
            .hit_test_path(40.0, 48.0)
            .iter()
            .map(|node| node.id.as_str())
            .collect::<Vec<_>>(),
        vec!["root", "component-host", "native-wrapper", "marker"]
    );
    // These descendants genuinely overflow the frame; ordinary tree
    // targeting alone would select them beyond the presented pixels.
    for (x, y, target) in [
        (-1.0, 5.0, "top-left-overflow"),
        (5.0, -1.0, "top-left-overflow"),
        (100.0, 95.0, "bottom-right-overflow"),
        (95.0, 100.0, "bottom-right-overflow"),
        (115.0, 115.0, "bottom-right-overflow"),
    ] {
        assert_eq!(
            frame.root.hit_test(x, y).map(|node| node.id.as_str()),
            Some(target)
        );
    }
    let revision = runtime.view.revision;
    let event_count = runtime.view.event_count;
    let misses = runtime.dispatch(request(
        "padding-misses",
        op::EVENT_BATCH,
        json!({"events":[
            {"type":"tap","x":-1.0,"y":5.0},
            {"type":"tap","clientX":5.0,"clientY":-1.0},
            {"type":"tap","x":100.0,"y":95.0},
            {"type":"tap","x":95.0,"y":100.0},
            {"type":"tap","x":115.0,"y":115.0}
        ]}),
    ));
    assert_eq!(misses.messages[0].payload["ok"], true);
    assert_eq!(misses.messages[0].payload["events"], 0);
    assert_eq!(misses.messages[0].payload["dispatches"], json!([]));
    assert_eq!(misses.messages[0].payload["hooks"], json!([]));
    assert_eq!(runtime.view.revision, revision);
    assert_eq!(runtime.view.event_count, event_count);

    let interior = runtime.dispatch(request(
        "interior-overflow",
        op::EVENT_BATCH,
        json!({"events":[
            {"type":"tap","x":40.0,"y":48.0,"bubbles":true},
            {"type":"tap","x":99.0,"y":95.0,"bubbles":false}
        ]}),
    ));
    assert_eq!(interior.messages[0].payload["ok"], true);
    assert_eq!(interior.messages[0].payload["events"], 2);
    let dispatches = interior.messages[0].payload["dispatches"]
        .as_array()
        .unwrap();
    assert_eq!(
        dispatches
            .iter()
            .map(|dispatch| dispatch["current_target"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec![
            "marker",
            "native-wrapper",
            "component-host",
            "root",
            "bottom-right-overflow"
        ]
    );
}

#[test]
fn pointer_misses_are_accepted_without_dispatch_or_view_invalidation() {
    let mut runtime = session();
    runtime.dispatch(request("init", op::APP_INIT, json!({})));
    commit_pointer_input_test_frame(&mut runtime);
    let revision = runtime.view.revision;
    let event_count = runtime.view.event_count;
    let frame_id = runtime.view.last_frame_id;

    let missed = runtime.dispatch(request(
        "misses",
        op::EVENT_BATCH,
        json!({"events":[
            {"type":"pointermove","x":-1.0,"y":20.0},
            {"type":"tap","x":150.0,"y":20.0},
            {"type":"wheel","clientX":5.0,"clientY":5.0}
        ]}),
    ));
    let response = &missed.messages[0].payload;
    assert_eq!(response["ok"], true);
    assert_eq!(response["events"], 0);
    assert_eq!(response["dispatches"], json!([]));
    assert_eq!(response["hooks"], json!([]));
    assert_eq!(response["revision"], revision);
    assert_eq!(runtime.view.revision, revision);
    assert_eq!(runtime.view.event_count, event_count);
    assert_eq!(runtime.view.last_frame_id, frame_id);
    assert!(missed
        .messages
        .iter()
        .all(|message| message.op != op::ERROR));
}

#[test]
fn pointer_misses_keep_malformed_explicit_route_and_missing_frame_errors() {
    let mut runtime = session();
    runtime.dispatch(request("init", op::APP_INIT, json!({})));
    commit_pointer_input_test_frame(&mut runtime);
    for input in [
        json!({"x":150.0,"y":20.0}),
        json!({"type":1,"x":150.0,"y":20.0}),
        json!({"type":" ","x":150.0,"y":20.0}),
        json!({"type":"tap","x":"150","y":20.0}),
        json!({"type":"tap","x":150.0}),
        json!({"type":"tap","x":1e100,"y":20.0}),
        json!({"type":"tap","x":150.0,"y":20.0,"target":null}),
        json!({"type":"tap","x":150.0,"y":20.0,"path":"root"}),
        json!({"type":"tap","x":150.0,"y":20.0,"dataset":[]}),
        json!({"type":"tap","x":150.0,"y":20.0,"mark":false}),
        json!({"type":"tap","x":150.0,"y":20.0,"capture":"yes"}),
        json!({"type":"tap","x":150.0,"y":20.0,"bubbles":1}),
        json!({"type":"tap","x":150.0,"y":20.0,"id":{}}),
        json!({"type":"tap","x":150.0,"y":20.0,"target":"button","path":["root"]}),
    ] {
        let failed = runtime.dispatch(request(
            "malformed",
            op::EVENT_BATCH,
            json!({"events":[input.clone()]}),
        ));
        assert_eq!(
            failed.messages[0].payload["error"]["code"], "ERR_INVALID_REQUEST",
            "{input}"
        );
    }

    // Explicit routes describe an already targeted event, so coordinates
    // outside the frame must not discard a valid route or repair a bad one.
    let explicit = runtime.dispatch(request(
            "explicit",
            op::EVENT_BATCH,
            json!({"events":[{"type":"tap","x":150.0,"y":20.0,"target":"button","path":["root","button"]}]}),
        ));
    assert_eq!(explicit.messages[0].payload["ok"], true);
    assert_eq!(explicit.messages[0].payload["events"], 1);
    assert_eq!(
        explicit.messages[0].payload["dispatches"][0]["target"],
        "button"
    );

    let mut missing_frame = session();
    missing_frame.dispatch(request("init", op::APP_INIT, json!({})));
    let failed = missing_frame.dispatch(request(
        "missing-frame",
        op::EVENT_BATCH,
        json!({"events":[{"type":"pointermove","x":150.0,"y":20.0}]}),
    ));
    assert_eq!(failed.messages[0].payload["error"]["code"], "ERR_RENDER");
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn assert_pointer_misses_skip_handlers_and_preserve_following_taps(engine: EngineKind) {
    let source = br#"Page({data:{count:0},onButton(){this.setData({count:this.data.count+1});}});"#;
    let mut runtime = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    runtime.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    runtime.dispatch(request(
        "push",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index"}),
    ));
    commit_pointer_input_test_frame(&mut runtime);
    let revision = runtime.view.revision;
    let missed = runtime.dispatch(request(
        "misses",
        op::EVENT_BATCH,
        json!({"events":[
            {"type":"tap","x":150.0,"y":20.0,"handler":"onButton"},
            {"type":"tap","x":5.0,"y":5.0,"handler":"onButton"}
        ]}),
    ));
    assert_eq!(missed.messages[0].payload["ok"], true);
    assert_eq!(missed.messages[0].payload["events"], 0);
    assert_eq!(missed.messages[0].payload["hooks"], json!([]));
    assert_eq!(runtime.view.revision, revision);
    assert_eq!(
        runtime.app_service().pages().current().unwrap().data["count"],
        0
    );

    let mixed = runtime.dispatch(request(
        "miss-hit-miss",
        op::EVENT_BATCH,
        json!({"events":[
            {"type":"tap","x":150.0,"y":20.0,"handler":"onButton"},
            {"type":"tap","x":15.0,"y":15.0},
            {"type":"tap","x":5.0,"y":5.0,"handler":"onButton"}
        ]}),
    ));
    assert_eq!(mixed.messages[0].payload["ok"], true);
    assert_eq!(mixed.messages[0].payload["events"], 1);
    assert_eq!(
        mixed.messages[0].payload["dispatches"][0]["dataset"]["action"],
        "save"
    );
    assert_eq!(
        runtime.app_service().pages().current().unwrap().data["count"],
        1
    );
}

#[test]
#[cfg(feature = "quickjs-native")]
fn quickjs_pointer_misses_skip_handlers_and_preserve_following_taps() {
    assert_pointer_misses_skip_handlers_and_preserve_following_taps(EngineKind::Quickjs);
}

#[test]
#[cfg(feature = "v8-native")]
fn v8_pointer_misses_skip_handlers_and_preserve_following_taps() {
    assert_pointer_misses_skip_handlers_and_preserve_following_taps(EngineKind::V8);
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn assert_committed_wxml_bindings_control_capture_target_bubble_and_catch(engine: EngineKind) {
    let source = br#"Page({
            data:{order:[],legacy:0},
            record(label,event){this.setData({order:this.data.order.concat(label+':'+event.phase)});},
            onCapture(event){this.record('root-capture',event);},
            onTargetCapture(event){this.record('target-capture',event);},
            onButton(event){this.record('button',event);},
            onPanel(event){this.record('panel',event);},
            onRoot(event){this.record('root-bubble',event);},
            legacyFallback(){this.setData({legacy:this.data.legacy+1});}
        });"#;
    let mut session = Session::new(
        module_manifest(source, ModuleFormat::Commonjs),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    session.dispatch(request(
        "init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    session.dispatch(request(
        "push",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index"}),
    ));
    session.dispatch(request("frame",op::RENDER_COMMIT,json!({
            "frameId":1,"viewport":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},
            "root":{"id":"root","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},
                "attributes":{"capture-bind:tap":"onCapture","bindtap":"onRoot"},
                "opacity":1.0,"children":[
                    {"id":"panel","bounds":{"x":0.0,"y":0.0,"width":80.0,"height":80.0},
                        "attributes":{"catch:tap":"onPanel"},"opacity":1.0,"children":[
                            {"id":"button","bounds":{"x":10.0,"y":10.0,"width":20.0,"height":20.0},
                                "attributes":{"bindtap":"onButton","capture-bind:tap":"onTargetCapture"},
                                "opacity":1.0,"children":[]}
                        ]}
                ]}
        })));
    let event = session.dispatch(request(
        "tap",
        op::EVENT_BATCH,
        json!({"events":[{
            "type":"tap","x":15.0,"y":15.0,
            "handler":"legacyFallback","handlers":{"button":"legacyFallback"}
        }]}),
    ));
    let data = &session.app_service().pages().current().unwrap().data;
    assert_eq!(
        data["order"],
        json!([
            "root-capture:capture",
            "target-capture:capture",
            "button:target",
            "panel:bubble"
        ])
    );
    assert_eq!(
        data["legacy"], 0,
        "bound listeners must run exactly once and take priority"
    );
    assert_eq!(
        event.messages[0].payload["dispatches"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["current_target"],
        "panel"
    );

    // A legal explicit protocol handler still works when that event has
    // no committed WXML listener. No on<Type> method is ever guessed.
    session.dispatch(request(
        "legacy",
        op::EVENT_BATCH,
        json!({"events":[{
            "type":"custom","target":"button","handler":"legacyFallback"
        }]}),
    ));
    assert_eq!(
        session.app_service().pages().current().unwrap().data["legacy"],
        1
    );
    session.dispatch(request(
        "unbound",
        op::EVENT_BATCH,
        json!({"events":[{
            "type":"legacyFallback","x":15.0,"y":15.0
        }]}),
    ));
    assert_eq!(
        session.app_service().pages().current().unwrap().data["legacy"],
        1,
        "an unbound event must never infer a page method from its type"
    );
}

#[test]
#[cfg(feature = "quickjs-native")]
fn quickjs_committed_wxml_bindings_control_capture_target_bubble_and_catch() {
    assert_committed_wxml_bindings_control_capture_target_bubble_and_catch(EngineKind::Quickjs);
}

#[test]
#[cfg(feature = "v8-native")]
fn v8_committed_wxml_bindings_control_capture_target_bubble_and_catch() {
    assert_committed_wxml_bindings_control_capture_target_bubble_and_catch(EngineKind::V8);
}

#[test]
fn selector_query_rejects_missing_frame_and_invalid_selector() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let missing = session.dispatch(request(
        "missing-frame",
        op::API_CALL,
        json!({"name":"wx.createSelectorQuery","selector":"#hero"}),
    ));
    assert_eq!(missing.messages[0].payload["error"]["code"], "ERR_RENDER");
    let frame = json!({
        "frameId": 1,
        "viewport": {"x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0},
        "root": {"id":"root", "bounds":{"x":0.0,"y":0.0,"width":10.0,"height":10.0}, "opacity":1.0, "children":[]}
    });
    session.dispatch(request("frame", op::RENDER_COMMIT, frame));
    let invalid = session.dispatch(request(
        "invalid-selector",
        op::API_CALL,
        json!({"name":"wx.createSelectorQuery","selector":"view >"}),
    ));
    assert_eq!(
        invalid.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
}

#[test]
fn selector_query_returns_scroll_offset_and_nested_combinator_matches() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    session.dispatch(request(
            "frame",
            op::RENDER_COMMIT,
            json!({
                "frameId": 2,
                "viewport": {"x":0.0,"y":0.0,"width":100.0,"height":100.0},
                "root": {"id":"root","tag":"view","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},"opacity":1.0,"children":[
                    {"id":"scroll","attributes":{"id":"scroll"},"tag":"scroll-view","bounds":{"x":0.0,"y":0.0,"width":100.0,"height":80.0},"opacity":1.0,"scrollOffset":{"scrollLeft":4.0,"scrollTop":12.0},"children":[
                        {"id":"row","attributes":{"id":"row"},"tag":"view","classes":["row"],"bounds":{"x":0.0,"y":0.0,"width":100.0,"height":20.0},"opacity":1.0,"children":[]}
                    ]}
                ]}
            }),
        ));
    let offset = session.dispatch(request(
            "offset",
            op::API_CALL,
            json!({"name":"wx.createSelectorQuery","selector":"#scroll","operation":"scrollOffset","exec":true}),
        ));
    assert_eq!(offset.messages[0].payload["result"][0]["scrollTop"], 12.0);
    let nested = session.dispatch(request(
        "nested",
        op::API_CALL,
        json!({"name":"wx.createSelectorQuery","selector":"scroll-view > .row"}),
    ));
    assert_eq!(nested.messages[0].payload["result"]["id"], "row");
}

#[test]
fn pointer_event_uses_current_target_dataset_for_each_phase() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    session.dispatch(request(
            "frame",
            op::RENDER_COMMIT,
            json!({
                "frameId": 3,
                "viewport": {"x":0.0,"y":0.0,"width":100.0,"height":100.0},
                "root": {"id":"root","dataset":{"scope":"root"},"mark":{"source":"root","shared":"root"},"bounds":{"x":0.0,"y":0.0,"width":100.0,"height":100.0},"opacity":1.0,"children":[
                    {"id":"parent","dataset":{"scope":"parent"},"mark":{"shared":"parent","parentOnly":"yes"},"bounds":{"x":0.0,"y":0.0,"width":50.0,"height":50.0},"opacity":1.0,"children":[
                        {"id":"button","dataset":{"scope":"button"},"mark":{"shared":"button","targetOnly":"yes"},"bounds":{"x":5.0,"y":5.0,"width":20.0,"height":20.0},"opacity":1.0,"children":[]}
                    ]}
                ]}
            }),
        ));
    let event = session.dispatch(request(
        "tap",
        op::EVENT_BATCH,
        json!({"events":[{"type":"tap","x":10.0,"y":10.0,"capture":true}]}),
    ));
    let dispatches = event.messages[0].payload["dispatches"].as_array().unwrap();
    assert_eq!(dispatches[0]["current_target"], "root");
    assert_eq!(dispatches[0]["dataset"]["scope"], "root");
    assert_eq!(dispatches[1]["current_target"], "parent");
    assert_eq!(dispatches[1]["dataset"]["scope"], "parent");
    assert_eq!(dispatches[2]["current_target"], "button");
    assert_eq!(dispatches[2]["dataset"]["scope"], "button");
    assert_eq!(dispatches[3]["current_target"], "parent");
    assert_eq!(dispatches[3]["dataset"]["scope"], "parent");
    assert_eq!(dispatches[4]["current_target"], "root");
    assert_eq!(dispatches[4]["dataset"]["scope"], "root");
    assert_eq!(dispatches[2]["mark"]["source"], "root");
    assert_eq!(dispatches[2]["mark"]["shared"], "button");
    assert_eq!(dispatches[2]["mark"]["parentOnly"], "yes");
    assert_eq!(dispatches[2]["mark"]["targetOnly"], "yes");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn selector_query_exec_effect_resolves_against_committed_frame() {
    let source = br#"Page({ query() {
          wx.createSelectorQuery().select('.card').boundingClientRect().exec((values) => {
            this.setData({ selected: values[0] && values[0].id });
          });
        } }); exports.query = () => getCurrentPages()[0].query();"#;
    let mut app_manifest = module_manifest(source, ModuleFormat::Commonjs);
    app_manifest.routes.push(container_ir::Route {
        id: "route:index".into(),
        path: "pages/index/index".into(),
        kind: container_ir::RouteKind::Page,
        config: None,
        entry_module: "app.js".into(),
    });
    app_manifest
        .capabilities
        .insert("getCurrentPages".into(), CapabilitySupport::Partial);
    app_manifest.refresh_integrity().unwrap();
    let mut session = Session::new(app_manifest, SessionConfig::default()).unwrap();
    let init = session.dispatch(request(
        "selector-init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    session.dispatch(request(
        "selector-page",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index"}),
    ));
    session.dispatch(request(
            "selector-frame",
            op::RENDER_COMMIT,
            json!({"frameId":1,"viewport":{"x":0.0,"y":0.0,"width":320.0,"height":640.0},"root":{"id":"root","tag":"view","bounds":{"x":0.0,"y":0.0,"width":320.0,"height":640.0},"opacity":1.0,"children":[{"id":"hero","attributes":{"id":"hero"},"tag":"view","classes":["card"],"bounds":{"x":10.0,"y":20.0,"width":100.0,"height":40.0},"opacity":1.0,"children":[]}]}}),
        ));
    let queried = session.dispatch(request(
        "selector-query",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"query", "args":[]}),
    ));
    assert_eq!(queried.messages[0].payload["ok"], true, "{queried:?}");
    assert_eq!(session.view().pending_patches[0].path, "selected");
    assert_eq!(session.view().pending_patches[0].value, Some(json!("hero")));
}

#[cfg(feature = "v8-native")]
#[test]
fn v8_selector_query_exec_effect_resolves_against_committed_frame() {
    let source = br#"Page({ query() {
          wx.createSelectorQuery().select('.card').boundingClientRect().exec((values) => {
            this.setData({ selected: values[0] && values[0].id });
          });
        } }); exports.query = () => getCurrentPages()[0].query();"#;
    let mut app_manifest = module_manifest(source, ModuleFormat::Commonjs);
    app_manifest.routes.push(container_ir::Route {
        id: "route:index".into(),
        path: "pages/index/index".into(),
        kind: container_ir::RouteKind::Page,
        config: None,
        entry_module: "app.js".into(),
    });
    app_manifest
        .capabilities
        .insert("getCurrentPages".into(), CapabilitySupport::Partial);
    app_manifest.refresh_integrity().unwrap();
    let config = SessionConfig {
        engine: EngineKind::V8,
        ..SessionConfig::default()
    };
    let mut session = Session::new(app_manifest, config).unwrap();
    let init = session.dispatch(request(
        "v8-selector-init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app","source":String::from_utf8_lossy(source)}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    session.dispatch(request(
        "v8-selector-page",
        op::PAGE_PUSH,
        json!({"path":"pages/index/index"}),
    ));
    session.dispatch(request(
            "v8-selector-frame",
            op::RENDER_COMMIT,
            json!({"frameId":1,"viewport":{"x":0.0,"y":0.0,"width":320.0,"height":640.0},"root":{"id":"root","tag":"view","bounds":{"x":0.0,"y":0.0,"width":320.0,"height":640.0},"opacity":1.0,"children":[{"id":"hero","attributes":{"id":"hero"},"tag":"view","classes":["card"],"bounds":{"x":10.0,"y":20.0,"width":100.0,"height":40.0},"opacity":1.0,"children":[]}]}}),
        ));
    let queried = session.dispatch(request(
        "v8-selector-query",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"query", "args":[]}),
    ));
    assert_eq!(queried.messages[0].payload["ok"], true, "{queried:?}");
    assert_eq!(session.view().pending_patches[0].path, "selected");
    assert_eq!(session.view().pending_patches[0].value, Some(json!("hero")));
}

#[test]
fn protocol_error_is_returned_as_envelope() {
    let mut session = session();
    let mut request = request("p", op::APP_INIT, json!({}));
    request.protocol_version = "2.0".into();
    let response = session.dispatch(request);
    assert_eq!(
        response.messages[0].payload["error"]["code"],
        "ERR_PROTOCOL_VERSION"
    );
}

#[test]
fn expired_deadline_returns_timeout_before_mutation() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let mut expired = request("p", op::PAGE_PUSH, json!({"path": "index"}));
    expired.deadline_ns = Some(1);
    let response = session.dispatch(expired);
    assert_eq!(response.messages[0].payload["error"]["code"], "ERR_TIMEOUT");
    assert!(session.app_service().pages().is_empty());
}

#[test]
fn future_deadline_allows_the_request() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let mut push = request("p", op::PAGE_PUSH, json!({"path": "index"}));
    push.deadline_ns = Some(u64::MAX);
    let response = session.dispatch(push);
    assert_eq!(response.messages[0].payload["ok"], true);
    assert_eq!(session.app_service().pages().len(), 1);
}

#[test]
fn cancellation_prevents_cancelled_request() {
    let mut session = session();
    session.dispatch(request("i", op::APP_INIT, json!({})));
    let cancelled = session.dispatch(request("c", op::CANCEL, json!({"cancelToken":"t1"})));
    assert_eq!(cancelled.messages[0].payload["cancelled"], true);
    let mut call = request("a", op::API_CALL, json!({"name":"wx.setStorage"}));
    call.cancel_token = Some("t1".into());
    let response = session.dispatch(call);
    assert_eq!(
        response.messages[0].payload["error"]["code"],
        "ERR_CANCELLED"
    );
}

#[test]
fn selector_fields_reject_malformed_lists() {
    for value in [
        json!({"properties":true}),
        json!({"properties":[1]}),
        json!({"computedStyle":"color"}),
        json!({"computedStyle":[false]}),
        json!({"rect":"yes"}),
    ] {
        assert!(parse_selector_fields(Some(&value)).is_err(), "{value}");
    }
}

#![cfg(feature = "quickjs-native")]

use container_bridge::{op, BridgeEnvelope};
use container_ir::{
    hex_digest, parse_wxml, CapabilitySupport, ContainerManifestV1, Module, ModuleFormat,
    ModuleScope, Route, RouteKind, Template,
};
use container_simulator::{
    MemoryWarningProviderMode, Simulator, SimulatorConfig, MEMORY_WARNING_LEVEL_LOW,
};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempPack {
    dir: PathBuf,
}

impl TempPack {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "weapp-container-memwarn-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(dir.join("blobs/sha256")).unwrap();
        Self { dir }
    }

    fn write_blob(&self, content: &[u8]) -> String {
        let digest = hex_digest(content);
        fs::write(self.dir.join("blobs/sha256").join(&digest), content).unwrap();
        digest
    }

    fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for TempPack {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn build_ordinary_pack(label: &str, declare_memory_warning: bool) -> TempPack {
    let pack = TempPack::new(label);
    let app_json = br#"{"pages":["pages/index/index","pages/detail/index"]}"#;
    let app_js = br#"
globalThis.__memProbe = {
  events: [],
  pageEvents: [],
  unloaded: false,
  canUseOn: wx.canIUse('onMemoryWarning'),
  offType: typeof wx.offMemoryWarning,
};
const appHandler = function(res) {
  globalThis.__memProbe.events.push({ source: 'app', level: res && res.level });
};
const secondHandler = function(res) {
  globalThis.__memProbe.events.push({ source: 'second', level: res && res.level });
};
App({});
exports.inspect = function() {
  return {
    canUseOn: wx.canIUse('onMemoryWarning'),
    canUseOff: wx.canIUse('offMemoryWarning'),
    preview: wx.canIUse('getExptInfoSync') ? wx.getExptInfoSync(['test']).test : null,
    offType: typeof wx.offMemoryWarning,
    events: globalThis.__memProbe.events.slice(),
    pageEvents: globalThis.__memProbe.pageEvents.slice(),
    unloaded: globalThis.__memProbe.unloaded,
  };
};
exports.subscribeApp = function() {
  wx.onMemoryWarning(appHandler);
  return true;
};
exports.subscribeSecond = function() {
  wx.onMemoryWarning(secondHandler);
  return true;
};
exports.unsubscribeApp = function() {
  wx.offMemoryWarning(appHandler);
  return true;
};
exports.clearAll = function() {
  wx.offMemoryWarning();
  return true;
};
exports.trySubscribe = function() {
  try {
    wx.onMemoryWarning(appHandler);
    return 'admitted';
  } catch (error) {
    return error && (error.code || error.message) || 'error';
  }
};
"#;
    let index_js = br#"Page({ data: { title: 'index' } });"#;
    let detail_js = br#"
let detailHandler = null;
Page({
  data: { title: 'detail' },
  onLoad() {
    if (wx.canIUse('onMemoryWarning') && typeof wx.offMemoryWarning === 'function') {
      detailHandler = function(res) {
        globalThis.__memProbe.pageEvents.push(res && res.level);
      };
      wx.onMemoryWarning(detailHandler);
    }
  },
  onUnload() {
    globalThis.__memProbe.unloaded = true;
    if (detailHandler) {
      wx.offMemoryWarning(detailHandler);
      detailHandler = null;
    }
  }
});
"#;
    let empty_json = br#"{}"#;
    let template_ast = parse_wxml("<view></view>")
        .unwrap()
        .canonical_json()
        .unwrap();

    let app_json_sha = pack.write_blob(app_json);
    let app_js_sha = pack.write_blob(app_js);
    let index_js_sha = pack.write_blob(index_js);
    let index_json_sha = pack.write_blob(empty_json);
    let detail_js_sha = pack.write_blob(detail_js);
    let detail_json_sha = pack.write_blob(empty_json);
    let template_sha = pack.write_blob(&template_ast);

    let mut manifest = ContainerManifestV1::default();
    manifest.compiler.commit = "memory-warning-sim-test".into();
    manifest.app.app_json = "app.json".into();
    manifest.app.entry_module = "app.js".into();
    manifest.modules = vec![
        Module {
            id: "module:app.js".into(),
            sha256: app_js_sha,
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::App,
            dependencies: Vec::new(),
        },
        Module {
            id: "module:app.json".into(),
            sha256: app_json_sha,
            format: ModuleFormat::Json,
            scope: ModuleScope::App,
            dependencies: Vec::new(),
        },
        Module {
            id: "module:pages/index/index.js".into(),
            sha256: index_js_sha,
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::Page,
            dependencies: Vec::new(),
        },
        Module {
            id: "module:pages/index/index.json".into(),
            sha256: index_json_sha,
            format: ModuleFormat::Json,
            scope: ModuleScope::Page,
            dependencies: Vec::new(),
        },
        Module {
            id: "module:pages/detail/index.js".into(),
            sha256: detail_js_sha,
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::Page,
            dependencies: Vec::new(),
        },
        Module {
            id: "module:pages/detail/index.json".into(),
            sha256: detail_json_sha,
            format: ModuleFormat::Json,
            scope: ModuleScope::Page,
            dependencies: Vec::new(),
        },
    ];
    manifest.routes = vec![
        Route {
            id: "route:pages/index/index".into(),
            path: "pages/index/index".into(),
            entry_module: "pages/index/index.js".into(),
            config: Some("pages/index/index.json".into()),
            kind: RouteKind::Page,
        },
        Route {
            id: "route:pages/detail/index".into(),
            path: "pages/detail/index".into(),
            entry_module: "pages/detail/index.js".into(),
            config: Some("pages/detail/index.json".into()),
            kind: RouteKind::Page,
        },
    ];
    manifest.templates = vec![
        Template {
            id: "template:pages/index/index.wxml".into(),
            wxml_ast: format!("sha256:{template_sha}"),
            bindings: Vec::new(),
            wxs_modules: Default::default(),
        },
        Template {
            id: "template:pages/detail/index.wxml".into(),
            wxml_ast: format!("sha256:{template_sha}"),
            bindings: Vec::new(),
            wxs_modules: Default::default(),
        },
    ];
    manifest
        .capabilities
        .insert("wx.canIUse".into(), CapabilitySupport::Full);
    if declare_memory_warning {
        manifest
            .capabilities
            .insert("wx.onMemoryWarning".into(), CapabilitySupport::Partial);
        manifest
            .capabilities
            .insert("wx.offMemoryWarning".into(), CapabilitySupport::Partial);
    }
    manifest.refresh_integrity().unwrap();
    fs::write(
        pack.path().join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    pack
}

fn call_app(sim: &mut Simulator, id: &str, export: &str) -> Value {
    let batch = sim
        .dispatch(BridgeEnvelope::request(
            sim.session_id(),
            id,
            op::MODULE_CALL,
            json!({"moduleId": "module:app.js", "export": export, "args": []}),
        ))
        .unwrap();
    assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
    batch.messages[0].payload["result"][0].clone()
}

#[test]
fn ordinary_simulator_degrades_cleanly_without_provider() {
    for declare in [true, false] {
        let pack = build_ordinary_pack("no-provider", declare);
        let config = SimulatorConfig {
            memory_warning_provider: MemoryWarningProviderMode::Disabled,
            ..SimulatorConfig::default()
        };
        let mut sim = Simulator::from_pack_dir(pack.path(), config).unwrap();
        assert!(!sim.memory_warning_provider_available());
        sim.run().unwrap();

        let state = call_app(&mut sim, "inspect-1", "inspect");
        assert_eq!(state["canUseOn"], false);
        assert_eq!(state["offType"], "function");
        assert_eq!(
            call_app(&mut sim, "try-1", "trySubscribe"),
            "ERR_UNSUPPORTED_CAPABILITY"
        );
        assert_eq!(sim.active_memory_warning_subscriptions(), 0);
        let inject_err = sim
            .inject_memory_warning(MEMORY_WARNING_LEVEL_LOW)
            .unwrap_err();
        assert!(
            inject_err
                .to_string()
                .contains("ERR_UNSUPPORTED_CAPABILITY"),
            "{inject_err}"
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macos_preview_admits_wx_and_native_memory_notifications_together() {
    let pack = build_ordinary_pack("preview", true);
    let config = SimulatorConfig {
        browser_view_enabled: true,
        dev_network: true,
        renderer_override: Some(container_ir::RendererProfile::WebView),
        host_fixtures: serde_json::from_value(json!({
            "$wx": {"wx.getExptInfoSync":{"resolve":{"test":42}}}
        })).unwrap(),
        ..SimulatorConfig::default()
    };
    let mut sim = Simulator::from_pack_dir(pack.path(), config).unwrap();
    sim.apply_dev_pack(pack.path()).unwrap();
    assert!(sim.browser_render_request().is_some());
    assert_eq!(call_app(&mut sim, "inspect", "inspect")["preview"], 42);
    call_app(&mut sim, "subscribe", "subscribeApp");
    sim.inject_memory_warning(MEMORY_WARNING_LEVEL_LOW).unwrap();
    assert_eq!(
        call_app(&mut sim, "events", "inspect")["events"],
        json!([{"source": "app", "level": MEMORY_WARNING_LEVEL_LOW}])
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_ordinary_simulator_supports_on_off_page_exit_app_unload_and_controlled_injection() {
    use container_simulator::MEMORY_WARNING_LEVEL_CRITICAL;
    for declare in [true, false] {
        let pack = build_ordinary_pack(
            if declare {
                "macos-declared"
            } else {
                "macos-legacy"
            },
            declare,
        );
        let mut sim = Simulator::from_pack_dir(pack.path(), SimulatorConfig::default()).unwrap();
        assert!(sim.memory_warning_provider_available());
        sim.run().unwrap();

        let initial = call_app(&mut sim, "inspect-0", "inspect");
        assert_eq!(initial["canUseOn"], true);
        assert_eq!(initial["canUseOff"], true);
        assert_eq!(initial["offType"], "function");

        // Invalid level 0 must be rejected, never fabricated.
        assert!(sim.inject_memory_warning(0).is_err());

        // Subscribe two listeners, deliver controlled low & critical warnings.
        call_app(&mut sim, "sub-1", "subscribeApp");
        call_app(&mut sim, "sub-2", "subscribeSecond");
        assert_eq!(sim.active_memory_warning_subscriptions(), 2);

        sim.inject_memory_warning(MEMORY_WARNING_LEVEL_LOW).unwrap();
        let after_low = call_app(&mut sim, "inspect-1", "inspect");
        assert_eq!(
            after_low["events"],
            json!([
                {"source": "app", "level": 10},
                {"source": "second", "level": 10},
            ])
        );

        // Selective off removes only appHandler; secondHandler keeps receiving.
        call_app(&mut sim, "off-1", "unsubscribeApp");
        assert_eq!(sim.active_memory_warning_subscriptions(), 1);
        sim.inject_memory_warning(MEMORY_WARNING_LEVEL_CRITICAL)
            .unwrap();
        let after_crit = call_app(&mut sim, "inspect-2", "inspect");
        assert_eq!(
            after_crit["events"],
            json!([
                {"source": "app", "level": 10},
                {"source": "second", "level": 10},
                {"source": "second", "level": 15},
            ])
        );

        // Clear-all removes remaining listener.
        call_app(&mut sim, "off-all", "clearAll");
        assert_eq!(sim.active_memory_warning_subscriptions(), 0);
        sim.inject_memory_warning(MEMORY_WARNING_LEVEL_LOW).unwrap();
        let after_clear = call_app(&mut sim, "inspect-3", "inspect");
        assert_eq!(after_clear["events"], after_crit["events"]);

        // Push detail page (subscribes in onLoad), inject via JSONL simulatorControl, then pop page.
        let push = sim
            .dispatch(BridgeEnvelope::request(
                sim.session_id(),
                "push-detail",
                op::PAGE_PUSH,
                json!({"path": "pages/detail/index", "query": {}, "data": {}}),
            ))
            .unwrap();
        assert_eq!(push.messages[0].payload["ok"], true, "{push:?}");
        assert_eq!(sim.active_memory_warning_subscriptions(), 1);

        let script_out = sim
            .execute_headless_script("{\"simulatorControl\":\"memoryWarning\",\"level\":10}\n")
            .unwrap();
        assert_eq!(script_out.len(), 1);
        assert_eq!(script_out[0]["ok"], true);
        assert_eq!(script_out[0]["level"], 10);

        let after_page_warn = call_app(&mut sim, "inspect-4", "inspect");
        assert_eq!(after_page_warn["pageEvents"], json!([10]));

        // Pop page -> onUnload calls wx.offMemoryWarning(detailHandler).
        let pop = sim
            .dispatch(BridgeEnvelope::request(
                sim.session_id(),
                "pop-detail",
                op::PAGE_POP,
                json!({}),
            ))
            .unwrap();
        assert_eq!(pop.messages[0].payload["ok"], true, "{pop:?}");
        assert_eq!(sim.active_memory_warning_subscriptions(), 0);

        sim.inject_memory_warning(MEMORY_WARNING_LEVEL_CRITICAL)
            .unwrap();
        let after_pop = call_app(&mut sim, "inspect-5", "inspect");
        assert_eq!(after_pop["unloaded"], true);
        assert_eq!(after_pop["pageEvents"], json!([10]));

        // Remaining app subscription is cancelled cleanly on app unload.
        call_app(&mut sim, "sub-unload", "subscribeApp");
        assert_eq!(sim.active_memory_warning_subscriptions(), 1);
        let unload = sim
            .dispatch(BridgeEnvelope::request(
                sim.session_id(),
                "app-unload",
                op::APP_LIFECYCLE,
                json!({"event": "unload"}),
            ))
            .unwrap();
        assert_eq!(unload.messages[0].payload["ok"], true, "{unload:?}");
        assert_eq!(sim.active_memory_warning_subscriptions(), 0);
    }
}

#[test]
fn game_packs_do_not_attach_ordinary_memory_warning_host_service() {
    let pack = TempPack::new("game-independent");
    let game_json = br#"{"deviceOrientation":"portrait"}"#;
    let game_js = br#"
let gameLevel = null;
wx.onMemoryWarning(function(event) { gameLevel = event && event.level; });
exports.readGameLevel = function() { return gameLevel; };
"#;
    let game_json_sha = pack.write_blob(game_json);
    let game_js_sha = pack.write_blob(game_js);

    let mut manifest = ContainerManifestV1 {
        schema_version: container_ir::GAME_MANIFEST_SCHEMA_VERSION,
        modules: vec![
            Module {
                id: "module:game.js".into(),
                sha256: game_js_sha,
                format: ModuleFormat::Commonjs,
                scope: ModuleScope::App,
                dependencies: Vec::new(),
            },
            Module {
                id: "module:game.json".into(),
                sha256: game_json_sha,
                format: ModuleFormat::Json,
                scope: ModuleScope::App,
                dependencies: Vec::new(),
            },
        ],
        ..Default::default()
    };
    manifest.compiler.commit = "memory-warning-game-test".into();
    manifest.app.app_json = "game.json".into();
    manifest.app.entry_module = "game.js".into();
    for name in [
        "wx.createCanvas",
        "wx.createCanvasContext",
        "wx.canvas.draw",
        "wx.getWindowInfo",
        "requestAnimationFrame",
        "cancelAnimationFrame",
        "wx.onMemoryWarning",
        "wx.offMemoryWarning",
    ] {
        manifest
            .capabilities
            .insert(name.into(), CapabilitySupport::Partial);
    }
    manifest.refresh_integrity().unwrap();
    fs::write(
        pack.path().join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let mut sim = Simulator::from_pack_dir(pack.path(), SimulatorConfig::default()).unwrap();
    assert!(!sim.memory_warning_provider_available());
    sim.run().unwrap();
    let batch = sim
        .dispatch(BridgeEnvelope::request(
            sim.session_id(),
            "game-mem-1",
            op::GAME_EVENT,
            json!({"type": "memorywarning", "level": "critical"}),
        ))
        .unwrap();
    assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
    let read = sim
        .dispatch(BridgeEnvelope::request(
            sim.session_id(),
            "game-read-1",
            op::MODULE_CALL,
            json!({"moduleId": "module:game.js", "export": "readGameLevel", "args": []}),
        ))
        .unwrap();
    assert_eq!(read.messages[0].payload["result"][0], "critical");
    assert_eq!(sim.active_memory_warning_subscriptions(), 0);
}

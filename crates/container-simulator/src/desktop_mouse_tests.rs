use super::{DesktopFrame, DesktopMouse, MouseInput, MousePresentation};
use container_bridge::{op, BridgeEnvelope};
use container_ir::{
    hex_digest, parse_wxml, CapabilitySupport, ContainerManifestV1, Module, ModuleFormat,
    ModuleScope, Route, RouteKind, Template,
};
use container_simulator::{Simulator, SimulatorConfig};
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const SCALE: (f64, f64) = (2.0, 3.0);
const PAGE: &str = r#"
<view style="position:relative;width:180px;height:120px">
  <canvas id="canvas" type="2d" style="position:absolute;left:10px;top:10px;width:100px;height:90px"
    bindtouchstart="record" bindtouchmove="record" bindtouchend="record" bindtouchcancel="record"
    bindpointerdown="record" bindpointerup="record" bindtap="record"/>
  <view id="overlay" style="position:absolute;z-index:1;left:80px;top:10px;width:20px;height:90px"
    bindtap="record"/>
  <button id="button" style="position:absolute;left:120px;top:10px;width:50px;height:70px"
    bindpointerdown="record" bindpointerup="record" bindpointermove="record" bindtap="record"/>
  <slider id="seek" style="position:absolute;left:10px;top:102px;width:100px;height:18px"
    min="0" max="100" block-size="16" bindchanging="record" bindchange="record" bindtouchcancel="record"/>
  <slider id="locked" style="position:absolute;left:120px;top:90px;width:50px;height:25px"
    disabled="true" bindchanging="record" bindchange="record" bindtouchstart="record"/>
</view>
"#;

struct PackDir(PathBuf);

impl Drop for PackDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    simulator: Simulator,
    mouse: DesktopMouse,
    frame: Option<DesktopFrame>,
    request_id: u64,
    pack: PackDir,
}

impl Fixture {
    fn new() -> Self {
        static NEXT_PACK: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "weapp-desktop-mouse-{}-{}-{}",
            std::process::id(),
            crate::now_ns(),
            NEXT_PACK.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let pack = PackDir(path);
        let blobs = pack.0.join("blobs/sha256");
        fs::create_dir_all(&blobs).unwrap();
        let blob = |bytes: &[u8]| {
            let hash = hex_digest(bytes);
            fs::write(blobs.join(&hash), bytes).unwrap();
            hash
        };
        let mut manifest = ContainerManifestV1::default();
        manifest.compiler.commit = "desktop-mouse-contract".into();
        manifest.app.app_json = "app.json".into();
        manifest.app.entry_module = "module:app.js".into();
        let route = "pages/index/index";
        manifest.routes.push(Route {
            id: format!("route:{route}"),
            path: route.into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: format!("module:{route}.js"),
        });
        manifest.templates.push(Template {
            id: format!("template:{route}.wxml"),
            wxml_ast: format!(
                "sha256:{}",
                blob(&parse_wxml(PAGE).unwrap().canonical_json().unwrap())
            ),
            bindings: vec![],
            wxs_modules: Default::default(),
        });
        for (id, scope, source) in [
            (
                "module:app.js".to_owned(),
                ModuleScope::App,
                r#"App({events:[]});
                exports.events=function(){return {events:getApp().events};};
                exports.repaint=function(){
                  var node = getApp().canvas;
                  setTimeout(function(){
                    var ctx = node.getContext('2d');
                    ctx.fillStyle = '#ff0000';
                    ctx.fillRect(0, 0, 20, 20);
                  }, 16);
                  return true;
                };"#,
            ),
            (
                format!("module:{route}.js"),
                ModuleScope::Page,
                r#"Page({
                  onReady:function() {
                    wx.createSelectorQuery().select('#canvas').fields({node:true}, function(result){
                      getApp().canvas = result.node;
                    }).exec();
                  },
                  record:function(e) {
                    getApp().events.push({type:e.type,target:e.target.id,detail:e.detail,
                      touches:e.touches,changedTouches:e.changedTouches});
                  }
                });"#,
            ),
        ] {
            manifest.modules.push(Module {
                id,
                sha256: blob(source.as_bytes()),
                format: ModuleFormat::Commonjs,
                scope,
                dependencies: vec![],
            });
        }
        for name in [
            "wx.canvas.draw",
            "wx.createCanvasContext",
            "wx.createSelectorQuery",
            "wx.timer",
        ] {
            manifest
                .capabilities
                .insert(name.into(), CapabilitySupport::Full);
        }
        manifest.refresh_integrity().unwrap();
        fs::write(
            pack.0.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let mut simulator = Simulator::from_pack_dir(&pack.0, SimulatorConfig::default()).unwrap();
        simulator.run().unwrap();
        let frame = Some(DesktopFrame::current(&simulator).unwrap());
        Self {
            simulator,
            mouse: DesktopMouse::default(),
            frame,
            request_id: 0,
            pack,
        }
    }

    fn input(&mut self, input: MouseInput) -> bool {
        let presentation = MousePresentation::new(self.frame.as_ref(), Some(SCALE));
        let batch = self
            .mouse
            .dispatch(
                input,
                Some(&mut self.simulator),
                presentation,
                json!({}),
                &mut self.request_id,
            )
            .unwrap();
        if let Some(batch) = batch {
            assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
            true
        } else {
            false
        }
    }

    fn move_to(&mut self, x: f64, y: f64) -> bool {
        self.input(MouseInput::Move((x * SCALE.0, y * SCALE.1)))
    }

    fn button(&mut self, index: u8, pressed: bool) -> bool {
        self.input(MouseInput::Button { index, pressed })
    }

    fn present(&mut self) -> bool {
        self.frame = Some(DesktopFrame::current(&self.simulator).unwrap());
        self.input(MouseInput::Presented)
    }

    fn call(&mut self, export: &str) -> Value {
        let batch = self
            .simulator
            .dispatch(BridgeEnvelope::request(
                self.simulator.session_id(),
                format!("fixture-{export}"),
                op::MODULE_CALL,
                json!({"moduleId":"module:app.js","export":export,"args":[]}),
            ))
            .unwrap();
        let response = &batch.messages[0].payload;
        assert_eq!(response["ok"], true, "{batch:?}");
        response["result"][0].clone()
    }

    fn events(&mut self) -> Vec<Value> {
        self.call("events")["events"].as_array().unwrap().clone()
    }

    fn move_canvas_in_new_layout(&mut self) {
        let session = self.simulator.host().session().unwrap();
        let lifetime = session.input_lifetime_revision();
        let scene = session.skia_input_scene_revision().unwrap();
        let mut frame = session.accepted_page_observation().unwrap().frame.clone();
        let canvas = frame
            .root
            .children
            .iter_mut()
            .flat_map(|node| &mut node.children)
            .find(|node| node.id == "canvas")
            .unwrap();
        canvas.bounds.y += 50.0;
        let frame_id = frame.frame_id;
        let batch = self
            .simulator
            .dispatch(BridgeEnvelope::request(
                self.simulator.session_id(),
                "fixture-move-canvas",
                op::RENDER_COMMIT,
                json!({"frame":frame}),
            ))
            .unwrap();
        assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
        let session = self.simulator.host().session().unwrap();
        assert_eq!(session.view().last_frame_id, Some(frame_id));
        assert_eq!(session.input_lifetime_revision(), lifetime);
        assert_ne!(session.skia_input_scene_revision(), Some(scene));
    }
}

fn route(events: &[Value]) -> Vec<(&str, &str)> {
    events
        .iter()
        .map(|event| {
            (
                event["type"].as_str().unwrap(),
                event["target"].as_str().unwrap(),
            )
        })
        .collect()
}

#[test]
fn desktop_slider_drag_uses_logical_coordinates_and_releases_on_blur() {
    let mut f = Fixture::new();
    let session = f.simulator.host().session().unwrap();
    let frame = session.accepted_page_observation().unwrap().frame;
    let center = |id| {
        let b = frame.query(id, false).unwrap()[0].bounds;
        (f64::from(b.x + b.width / 2.0), f64::from(b.y + b.height / 2.0))
    };
    let seek = center("#seek");
    let locked = center("#locked");
    f.move_to(seek.0, seek.1);
    assert!(f.button(0, true));
    assert!(f.move_to(140.0, 35.0)); // Release over a different control.
    assert!(f.button(0, false));
    f.move_to(seek.0, seek.1);
    assert!(f.button(0, true));
    assert!(f.input(MouseInput::Blur));
    assert!(!f.button(0, false));
    f.move_to(locked.0, locked.1);
    f.button(0, true);
    f.button(0, false);
    let events = f.events();
    assert_eq!(
        route(&events),
        [
            ("changing", "seek"),
            ("changing", "seek"),
            ("change", "seek"),
            ("changing", "seek"),
            ("touchcancel", "seek"),
        ]
    );
    assert_eq!(events[0]["detail"]["value"].as_f64(), Some(50.0));
    assert_eq!(events[1]["detail"]["value"].as_f64(), Some(100.0));
    assert_eq!(events[2]["detail"]["value"].as_f64(), Some(100.0));
}

#[test]
fn desktop_canvas_touch_uses_logical_coordinates_and_captured_route() {
    let mut f = Fixture::new();
    f.move_to(20.5, 30.25);
    assert!(f.button(0, true));
    assert!(f.move_to(135.5, 40.5));
    assert!(f.button(0, false));
    assert!(!f.button(0, false));
    let events = f.events();
    assert_eq!(
        route(&events),
        [
            ("touchstart", "canvas"),
            ("touchmove", "canvas"),
            ("touchend", "canvas")
        ]
    );
    let id = events[0]["changedTouches"][0]["identifier"]
        .as_i64()
        .unwrap();
    for (i, (x, y)) in [(20.5, 30.25), (135.5, 40.5), (135.5, 40.5)]
        .into_iter()
        .enumerate()
    {
        let point =
            json!({"identifier":id,"x":x - 10.,"y":y - 10.,"clientX":x,"clientY":y,"pageX":x,"pageY":y});
        assert_eq!(events[i]["detail"], json!({"x":x,"y":y}));
        assert_eq!(events[i]["changedTouches"], json!([point]));
        assert_eq!(
            events[i]["touches"],
            if i < 2 { json!([point]) } else { json!([]) }
        );
    }
}

#[test]
fn desktop_canvas_touch_preserves_pointer_buttons_and_topmost_hit() {
    let mut f = Fixture::new();
    f.move_to(135.0, 40.0);
    f.button(0, true);
    f.button(0, false);
    f.move_to(90.0, 40.0); // Overlaid on Canvas in paint order.
    f.button(0, true);
    f.button(0, false);
    f.move_to(20.0, 30.0);
    for button in [2, 1, 4, 9] {
        f.button(button, true);
        f.button(button, false);
    }
    f.button(0, true);
    f.button(2, true);
    f.move_to(135.0, 40.0);
    f.button(2, false);
    f.button(0, false);
    assert_eq!(
        route(&f.events()),
        [
            ("pointermove", "button"),
            ("pointerdown", "button"),
            ("tap", "button"),
            ("tap", "overlay"),
            ("pointerdown", "canvas"),
            ("pointerup", "canvas"),
            ("pointerdown", "canvas"),
            ("pointerup", "canvas"),
            ("pointerdown", "canvas"),
            ("pointerup", "canvas"),
            ("pointerdown", "canvas"),
            ("pointerup", "canvas"),
            ("touchstart", "canvas"),
            ("pointerdown", "canvas"),
            ("touchmove", "canvas"),
            ("pointermove", "button"),
            ("pointerup", "button"),
            ("touchend", "canvas"),
        ]
    );
}

#[test]
fn desktop_canvas_touch_cancels_once_on_leave_blur_or_viewport_exit() {
    for cancel in [
        MouseInput::Leave,
        MouseInput::Blur,
        MouseInput::Move((400.0 * SCALE.0, 30.0 * SCALE.1)),
    ] {
        let mut f = Fixture::new();
        f.move_to(20.0, 30.0);
        f.button(0, true);
        f.input(cancel);
        f.input(MouseInput::Blur);
        f.move_to(20.0, 30.0);
        assert!(!f.button(0, false));
        f.button(0, true);
        f.button(0, false);
        let events = f.events();
        assert_eq!(
            route(&events),
            [
                ("touchstart", "canvas"),
                ("touchcancel", "canvas"),
                ("touchstart", "canvas"),
                ("touchend", "canvas")
            ]
        );
        assert_eq!(events[1]["touches"], json!([]));
        assert_eq!(events[1]["changedTouches"], events[0]["changedTouches"]);
        assert_ne!(
            events[2]["changedTouches"][0]["identifier"],
            events[0]["changedTouches"][0]["identifier"]
        );
    }
}

#[test]
fn desktop_canvas_repaint_keeps_input_before_the_next_presentation() {
    let mut f = Fixture::new();
    let session = f.simulator.host().session().unwrap();
    let scene = session.skia_input_scene_revision().unwrap();
    let before = f.simulator.host().render_snapshot().unwrap();
    let revision = f.simulator.host().render_revision();
    assert_eq!(f.call("repaint"), true);
    let repaint = f.simulator.advance_host_clock(35).unwrap();
    assert!(
        repaint.messages.iter().all(|m| m.op != op::ERROR),
        "{repaint:?}"
    );
    let after = f.simulator.host().render_snapshot().unwrap();
    assert_eq!(before.frame_id, after.frame_id);
    assert!(before.pixels != after.pixels);
    assert!(f.simulator.host().render_revision() > revision);
    assert_eq!(
        f.simulator
            .host()
            .session()
            .unwrap()
            .skia_input_scene_revision(),
        Some(scene)
    );

    assert!(f.move_to(20.0, 30.0));
    assert!(f.button(0, true));
    assert!(f.button(0, false));
    assert_eq!(
        route(&f.events()),
        [("touchstart", "canvas"), ("touchend", "canvas")]
    );
}

#[test]
fn desktop_canvas_touch_waits_for_the_new_layout_and_cancels_old_coordinates() {
    let mut f = Fixture::new();
    assert!(f.move_to(20.0, 30.0));
    assert!(f.button(0, true));
    f.move_canvas_in_new_layout();
    assert!(!f.move_to(135.5, 40.5));
    assert!(!f.button(0, false));
    assert_eq!(route(&f.events()), [("touchstart", "canvas")]);
    assert!(f.present());
    let events = f.events();
    assert_eq!(
        route(&events),
        [("touchstart", "canvas"), ("touchcancel", "canvas")]
    );
    assert_eq!(events[1]["detail"], events[0]["detail"]);
    assert!(!f.input(MouseInput::Presented));

    f.move_canvas_in_new_layout();
    assert!(!f.move_to(20.0, 130.0));
    assert!(!f.button(0, true));
    assert!(!f.present());
    assert!(!f.button(0, false));
    assert!(f.button(0, true));
    assert!(f.button(0, false));
    assert_eq!(
        route(&f.events())[2..],
        [("touchstart", "canvas"), ("touchend", "canvas")]
    );
}

#[test]
fn desktop_canvas_touch_requires_presentation_after_same_session_navigation() {
    let mut f = Fixture::new();
    let session = f.simulator.host().session().unwrap();
    let old_lifetime = session.input_lifetime_revision();
    let session_id = f.simulator.session_id().to_owned();
    let batch = f
        .simulator
        .dispatch(BridgeEnvelope::request(
            &session_id,
            "fixture-push-page",
            op::PAGE_PUSH,
            json!({"path":"pages/index/index"}),
        ))
        .unwrap();
    assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
    f.simulator.advance_host_clock(0).unwrap();
    assert_eq!(f.simulator.session_id(), session_id);
    assert_ne!(
        f.simulator
            .host()
            .session()
            .unwrap()
            .input_lifetime_revision(),
        old_lifetime
    );

    assert!(!f.move_to(20.0, 30.0));
    assert!(!f.button(0, true));
    assert!(!f.present());
    assert!(!f.button(0, false));
    assert!(f.events().is_empty());
    assert!(f.button(0, true));
    assert!(f.button(0, false));
    assert_eq!(
        route(&f.events()),
        [("touchstart", "canvas"), ("touchend", "canvas")]
    );
}

#[test]
fn desktop_canvas_touch_discards_geometry_and_retired_sessions() {
    let mut f = Fixture::new();
    f.frame = None;
    assert!(!f.move_to(20.0, 30.0));
    assert!(!f.button(0, true));
    assert!(!f.present());
    assert!(!f.button(0, false));
    assert!(f.button(0, true));
    f.mouse.invalidate_geometry();
    f.frame = None;
    assert_eq!(route(&f.events()), [("touchstart", "canvas")]);
    assert!(f.present());
    assert_eq!(route(&f.events())[1], ("touchcancel", "canvas"));
    assert!(!f.input(MouseInput::Presented));
    assert!(!f.button(0, false));

    f.move_to(20.0, 30.0);
    assert!(f.button(0, true));
    f.frame = None;
    assert!(!f.input(MouseInput::Leave));
    assert!(f.present());
    assert_eq!(route(&f.events())[3], ("touchcancel", "canvas"));

    f.move_to(20.0, 30.0);
    assert!(f.button(0, true));
    f.frame = None;
    assert!(!f.input(MouseInput::Blur));
    let mut replacement = Simulator::from_pack_dir(
        &f.pack.0,
        SimulatorConfig {
            session_id: "replacement".into(),
            ..Default::default()
        },
    )
    .unwrap();
    replacement.run().unwrap();
    f.simulator = replacement;
    assert!(!f.present());
    assert!(!f.button(0, false));
    assert!(f.events().is_empty());
}

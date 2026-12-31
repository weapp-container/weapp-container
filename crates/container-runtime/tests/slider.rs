//! Native App/Page/Component input against evaluated WXML and committed geometry.
#![cfg(any(feature = "quickjs-native", feature = "v8-native"))]

use container_bridge::{op, BridgeEnvelope};
use container_core::EngineKind;
use container_ir::{
    hex_digest, parse_wxml, Component, ContainerManifestV1, Module, ModuleFormat, ModuleScope,
    Route, RouteKind, Template,
};
use container_render_skia::Renderer;
use container_runtime::{Session, SessionConfig};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const PAGE: &str = "pages/index/index";
const MARKUP: &str = r#"
<view style="position:relative;width:300px;height:180px">
  <view style="position:absolute;left:12px;top:10px;width:160px;height:40px;transform:translateX(40px)">
    <slider id="seek" data-name="track" value="{{current}}" min="10" max="30" step="2" block-size="20"
      style="width:120px;height:30px" bindchanging="seek" bind:change="seek"
      bindtouchcancel="record" bindtap="record"/>
  </view>
  <slider id="locked" disabled="{{true}}" style="position:absolute;left:12px;top:60px;width:120px;height:30px"
    bindchanging="seek" bindchange="seek"/>
  <control style="position:absolute;left:12px;top:110px;width:120px;height:30px"/>
</view>"#;
const CONTROL: &str = r#"<slider id="child" style="width:120px;height:30px" min="0" max="8"
  data-name="inner" bind:changing="seek" bindchange="seek"/>"#;
const APP_JS: &str = r#"
App({log:[], record:function(owner,e){
  this.log.push([owner,e.type,e.target.id,e.currentTarget.dataset.name,
                 typeof e.detail.value,e.detail.value].join(':'));
}});
exports.inspect=function(){return {log:getApp().log};};"#;
const PAGE_JS: &str = r#"
Page({data:{current:10},
  seek:function(e){getApp().record('page',e);this.setData({current:e.detail.value});},
  record:function(e){getApp().log.push(e.type);},
  edit:function(e){getApp().log.push([e.type,e.target.id,e.detail.value]);},
  restore:function(){this.setData({current:10});},
  replace:function(){this.setData({current:32});}
});"#;
const CONTROL_JS: &str = r#"Component({methods:{seek:function(e){getApp().record('component',e);}}});"#;

fn engines() -> Vec<EngineKind> {
    vec![
        #[cfg(feature = "quickjs-native")]
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native")]
        EngineKind::V8,
    ]
}

struct Fixture(Session, u64);

impl Fixture {
    fn new(engine: EngineKind) -> Self {
        Self::page(engine, MARKUP)
    }

    fn page(engine: EngineKind, markup: &str) -> Self {
        let mut manifest = ContainerManifestV1::default();
        manifest.compiler.commit = "slider-input-contract".into();
        manifest.app.app_json = "app.json".into();
        manifest.app.entry_module = "app.js".into();
        manifest.routes.push(Route {
            id: format!("route:{PAGE}"),
            path: PAGE.into(),
            kind: RouteKind::Page,
            config: Some(format!("{PAGE}.json")),
            entry_module: format!("module:{PAGE}.js"),
        });
        manifest.components.push(Component {
            id: format!("components:{PAGE}.json"),
            owner: format!("{PAGE}.json"),
            using_components: BTreeMap::from([("control".into(), "components/control/index".into())]),
            multiple_slots: None,
        });
        let mut modules = Vec::new();
        for (id, source, scope) in [
            ("module:app.js", APP_JS, ModuleScope::App),
            ("module:pages/index/index.js", PAGE_JS, ModuleScope::Page),
            ("module:components/control/index.js", CONTROL_JS, ModuleScope::Component),
        ] {
            manifest.modules.push(Module {
                id: id.into(),
                sha256: hex_digest(source.as_bytes()),
                format: ModuleFormat::Commonjs,
                scope,
                dependencies: vec![],
            });
            modules.push(json!({"id":id,"source":source}));
        }
        let mut blobs = BTreeMap::new();
        for (id, source) in [
            ("template:pages/index/index.wxml", markup),
            ("template:components/control/index.wxml", CONTROL),
        ] {
            let bytes = parse_wxml(source).unwrap().canonical_json().unwrap();
            let pointer = format!("sha256:{}", hex_digest(&bytes));
            manifest.templates.push(Template {
                id: id.into(),
                wxml_ast: pointer.clone(),
                bindings: vec!["current".into()],
                wxs_modules: BTreeMap::new(),
            });
            blobs.insert(pointer, bytes);
        }
        manifest.refresh_integrity().unwrap();
        let config = SessionConfig { engine, ..Default::default() };
        let mut f = Self(Session::new(manifest, config).unwrap(), 0);
        f.ok(op::APP_INIT, json!({"modules":modules,"blobs":blobs}));
        f.ok(op::APP_LIFECYCLE, json!({"event":"launch"}));
        f.ok(op::PAGE_PUSH, json!({"path":PAGE}));
        f.render();
        f
    }

    fn ok(&mut self, operation: &str, payload: Value) -> Value {
        self.1 += 1;
        let batch = self.0.dispatch(BridgeEnvelope::request(
            self.0.config().session_id.clone(),
            format!("slider-{}", self.1),
            operation,
            payload,
        ));
        assert!(batch.messages.iter().all(|m| m.op != op::ERROR), "{batch:?}");
        let response = batch.messages.into_iter().next().unwrap().payload;
        assert_eq!(response["ok"], true, "{operation}: {response}");
        response
    }

    fn render(&mut self) {
        self.ok(op::RENDER_COMMIT, json!({
            "templateId":format!("template:{PAGE}.wxml"),"useSessionResources":true,
            "viewport":{"width":300,"height":180}
        }));
    }

    fn log(&mut self) -> Value {
        self.ok(op::MODULE_CALL, json!({
            "moduleId":"module:app.js","export":"inspect","args":[]
        }))["result"][0]["log"].take()
    }

    fn center(&self, id: &str) -> (f32, f32) {
        let frame = self.0.renderer().last_frame().unwrap();
        let geometry = frame.node_geometries().into_iter().find(|g| g.node.id == id).unwrap();
        let b = geometry.bounds;
        (b.x + b.width / 2.0, b.y + b.height / 2.0)
    }
}

fn touch(kind: &str, (x, y): (f32, f32)) -> Value {
    let point = json!({"identifier":42,"clientX":x,"clientY":y});
    json!({"type":kind,"x":x,"y":y,"changedTouches":[point],
           "touches":if matches!(kind,"touchstart"|"touchmove") {json!([point])} else {json!([])}})
}

#[test]
fn native_input_persists_edits_without_set_data_and_retires_old_bindings() {
    for engine in engines() {
        let mut f = Fixture::page(engine, r#"<view>
          <input id="draft" placeholder="paste JSON" maxlength="5" bindinput="edit" bindconfirm="edit"/>
          <input id="bound" value="{{current}}" password="{{true}}" bindinput="edit"/>
          <input id="denied" disabled="{{true}}" bindinput="edit"/>
          <button id="replace" bindtap="replace">replace</button>
        </view>"#);
        let text = |f: &Fixture, id: &str| {
            let frame = f.0.renderer().last_frame().unwrap();
            frame.query(id, false).unwrap()[0].text.clone()
        };
        assert_eq!(text(&f, "#draft").as_deref(), Some("paste JSON"));
        assert_eq!(text(&f, "#bound").as_deref(), Some("••"));
        let (x, y) = f.center("draft");
        f.ok(op::EVENT_BATCH, json!([
            {"type":"tap","x":x,"y":y},
            {"type":"keydown","key":"a","text":"a"},
            {"type":"keydown","key":"Backspace"},
            {"type":"input","x":x,"y":y,"detail":{"value":"a𠀀bcde"}},
            {"type":"keydown","key":"Enter"}
        ]));
        f.render();
        assert_eq!(text(&f, "#draft").as_deref(), Some("a𠀀bc"));
        assert_eq!(f.log(), json!([
            ["input","draft","a"], ["input","draft",""],
            ["input","draft","a𠀀bc"], ["confirm","draft","a𠀀bc"]
        ]));
        let (x, y) = f.center("bound");
        let (dx, dy) = f.center("denied");
        f.ok(op::EVENT_BATCH, json!([
            {"type":"input","x":x,"y":y,"detail":{"value":"local"}},
            {"type":"input","x":dx,"y":dy,"detail":{"value":"ignored"}}
        ]));
        f.render();
        assert_eq!(text(&f, "#bound").as_deref(), Some("•••••"));
        assert_eq!(f.log().as_array().unwrap().len(), 5);
        let (x, y) = f.center("replace");
        f.ok(op::EVENT_BATCH, json!([{"type":"tap","x":x,"y":y}]));
        f.render();
        assert_eq!(text(&f, "#bound").as_deref(), Some("••"));
        assert_eq!(text(&f, "#draft").as_deref(), Some("a𠀀bc"));
        f.ok(op::PAGE_PUSH, json!({"path":PAGE}));
        f.render();
        assert_eq!(text(&f, "#draft").as_deref(), Some("paste JSON"));
    }
}

#[test]
fn input_draft_tracks_the_declaration_not_the_expanded_sibling_slot() {
    for engine in engines() {
        let mut f = Fixture::page(
            engine,
            r#"<view>
            <input wx:if="{{current === 32}}" placeholder="other" class="other"/>
            <view hidden="{{current === 32}}"><input class="draft" placeholder="blank"/></view>
            <button id="hide" bindtap="replace" style="height:30px">hide</button>
            <button id="show" bindtap="restore" style="height:30px">show</button>
        </view>"#,
        );
        let read = |f: &Fixture, name: &str| {
            f.0.renderer()
                .last_frame()
                .unwrap()
                .query(name, false)
                .unwrap()[0]
                .text
                .clone()
                .unwrap()
        };
        f.ok(
            op::EVENT_BATCH,
            json!([{"type":"input","x":12,"y":10,"detail":{"value":"draft-17"}}]),
        );
        for (button, expected) in [("hide", "other"), ("show", "draft-17")] {
            let (x, y) = f.center(button);
            f.ok(op::EVENT_BATCH, json!([{"type":"tap","x":x,"y":y}]));
            f.render();
            assert_eq!(
                read(&f, if button == "hide" { ".other" } else { ".draft" }),
                expected
            );
        }
    }
}

#[test]
fn a_different_conditional_input_cannot_inherit_a_removed_draft_with_the_same_id() {
    for engine in engines() {
        let mut f = Fixture::page(
            engine,
            r#"<view>
            <input wx:if="{{current === 10}}" id="field" placeholder="one"/>
            <input wx:else id="field" placeholder="two"/>
            <button id="hide" bindtap="replace" style="height:30px">change</button>
            <button id="show" bindtap="restore" style="height:30px">restore</button>
        </view>"#,
        );
        let (x, y) = f.center("field");
        f.ok(
            op::EVENT_BATCH,
            json!([{"type":"input","x":x,"y":y,"detail":{"value":"old field"}}]),
        );
        for (button, expected) in [("hide", "two"), ("show", "one")] {
            let (x, y) = f.center(button);
            f.ok(op::EVENT_BATCH, json!([{"type":"tap","x":x,"y":y}]));
            f.render();
            let frame = f.0.renderer().last_frame().unwrap();
            assert_eq!(
                frame.query("#field", false).unwrap()[0].text.as_deref(),
                Some(expected)
            );
        }
    }
}

#[test]
fn disabled_buttons_block_nested_taps_and_update_when_the_page_enables_them() {
    for engine in engines() {
        let mut f = Fixture::page(
            engine,
            r#"<view>
           <button id="run" disabled="{{current === 10}}" bindtap="record" style="line-height:40px"><text id="inside">run</text></button>
           <button id="allow" disabled="{{false}}" bindtap="replace" style="line-height:40px">allow</button>
         </view>"#,
        );
        let (x, y) = f.center("inside");
        let (ax, ay) = f.center("allow");
        let tap = json!({"type":"tap","x":x,"y":y});
        let color = |f: &Fixture| {
            f.0.renderer()
                .last_frame()
                .unwrap()
                .query("#run", false)
                .unwrap()[0]
                .foreground
        };
        let disabled = color(&f).unwrap();
        assert!(disabled.alpha < 128);
        f.ok(
            op::EVENT_BATCH,
            json!([tap,{"type":"tap","target":"run"},{"type":"tap","x":ax,"y":ay}]),
        );
        assert_eq!(f.log(), json!([]));
        f.render();
        assert_ne!(color(&f), Some(disabled));
        f.ok(op::EVENT_BATCH, json!([tap]));
        assert_eq!(f.log(), json!(["tap"]));
    }
}

#[test]
fn slider_taps_use_local_paint_coordinates_and_declared_receivers() {
    for engine in engines() {
        let mut f = Fixture::new(engine);
        let (x, y) = f.center("seek");
        let (cx, cy) = f.center("child");
        f.ok(op::EVENT_BATCH, json!({"events":[
            {"type":"tap","x":x,"y":y,"detail":{"value":999}},
            {"type":"tap","clientX":cx,"clientY":cy,"handler":"seek","detail":{"value":999}}
        ]}));
        assert_eq!(f.log(), json!([
            "tap", "page:change:seek:track:number:20", "component:change:child:inner:number:4"
        ]));
        f.render();
        let frame = f.0.renderer().last_frame().unwrap();
        let seek = frame.query("#seek", false).unwrap()[0];
        assert_eq!(seek.attributes["value"].parse::<f64>().unwrap(), 20.0);
    }
}

#[test]
fn slider_drag_tracks_one_contact_through_relayout_and_commits_once() {
    for engine in engines() {
        let mut f = Fixture::new(engine);
        let point = f.center("seek");
        f.ok(op::EVENT_BATCH, json!([touch("touchstart", point)]));
        f.render();
        f.ok(op::EVENT_BATCH, json!([
            touch("touchmove", (-50.0, 110.0)),
            touch("touchend", (280.0, 110.0)),
            touch("tap", point)
        ]));
        assert_eq!(f.log(), json!([
            "page:changing:seek:track:number:20", "page:changing:seek:track:number:10",
            "page:change:seek:track:number:30", "tap"
        ]));
    }
}

#[test]
fn slider_disabled_forged_cancelled_and_retired_inputs_cannot_commit() {
    for engine in engines() {
        let mut f = Fixture::new(engine);
        let point = f.center("seek");
        let locked = f.center("locked");
        f.ok(op::EVENT_BATCH, json!([
            {"type":"tap","x":locked.0,"y":locked.1},
            touch("touchstart", locked), touch("touchmove", point), touch("touchend", point),
            {"type":"change","target":"seek","detail":{"value":999}},
            {"type":"changing","x":point.0,"y":point.1,"detail":{"value":999}},
            {"type":"tap","target":"seek","x":locked.0,"y":locked.1},
            touch("touchstart", point), touch("touchcancel", point), touch("touchend", point)
        ]));
        assert_eq!(f.log(), json!(["tap", "page:changing:seek:track:number:20", "touchcancel"]));
        f.ok(op::EVENT_BATCH, json!([touch("touchstart", point)]));
        f.ok(op::PAGE_PUSH, json!({"path":PAGE}));
        f.render();
        let delayed = f.ok(op::EVENT_BATCH, json!([
            touch("touchmove", point), touch("touchend", point), touch("tap", point)
        ]));
        assert_eq!(delayed["events"], 0);
        assert_eq!(f.log(), json!([
            "tap", "page:changing:seek:track:number:20", "touchcancel",
            "page:changing:seek:track:number:20", "touchcancel"
        ]));
    }
}

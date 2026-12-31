//! Real AppService receiver -> Session -> immutable Canvas image -> page paint.
//! ExternalFrame snapshots are explicit software diagnostics. The separately
//! ignored macOS Metal case submits a NativeGpu Session to real offscreen
//! textures. Both native engine providers use the same fixture.
#![cfg(any(feature = "quickjs-native", feature = "v8-native"))]

use container_bridge::{op, BridgeBatch, BridgeEnvelope};
use container_core::EngineKind;
use container_ir::{
    hex_digest, parse_wxml, CapabilitySupport, Component, ContainerManifestV1, Module,
    ModuleFormat, ModuleScope, Route, RouteKind, Template,
};
use container_render_skia::{
    PageRenderMode, Rect, RenderFrame, RenderNode, RenderSnapshot, Renderer,
};
use container_runtime::{Session, SessionConfig};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const ROUTE: &str = "pages/index/index";
const APP: &str = r#"
App({callbacks:[],results:[],errors:[],savedPages:[],savedComponents:[],unloads:0,queueBeforeFirst:false});
globalThis.submitOwnedCanvas=function(ctx,reserve,label){
  try {
    ctx.draw(reserve,value=>getApp().callbacks.push({label:label,canvasId:value.canvasId}))
      .then(value=>getApp().results.push({label:label,width:value.width,height:value.height}),
            error=>getApp().errors.push({label:label,code:error.code}));
  } catch(error) { getApp().errors.push({label:label,code:error.code}); }
  return true;
};
globalThis.fillOwnedCanvas=function(ctx,color,x,width,reserve,label){
  ctx.setFillStyle(color);ctx.fillRect(x,0,width,2);
  return submitOwnedCanvas(ctx,reserve,label);
};
function page(){const pages=getCurrentPages();return pages[pages.length-1];}
exports.queueBeforeFirst=value=>{getApp().queueBeforeFirst=value;return true;};
exports.draw=(color,x,width,reserve,label)=>page().paint(color,x,width,reserve,label);
exports.invalid=()=>page().invalid();
exports.hideCanvas=()=>{page().setData({showCanvas:false});return true;};
exports.hideAndDraw=()=>{const current=page();current.setData({showCanvas:false});return current.paint('blue',0,3,true,'same-turn');};
exports.callbackHideAndDraw=()=>{const current=page(),ctx=current.ctx;
  ctx.setFillStyle('red');ctx.fillRect(0,0,1,2);
  ctx.draw(false,value=>{getApp().callbacks.push({label:'first-callback',canvasId:value.canvasId});current.setData({showCanvas:false});})
    .then(value=>getApp().results.push({label:'first-callback',width:value.width,height:value.height}),error=>getApp().errors.push({label:'first-callback',code:error.code}));
  fillOwnedCanvas(ctx,'blue',1,1,true,'after-callback');return true;
};
exports.showCanvas=()=>{page().setData({showCanvas:true});return true;};
exports.selectCanvasNode=color=>{page().selectCanvasNode(color);return true;};
exports.inspectCanvasNode=()=>page().canvasSelection;
exports.switchCanvasKind=kind=>{page().setData({kind});return true;};
exports.resizeAndClear=()=>[page().resizeAndClear()];
exports.paintRetiredCanvasNode=fromNode=>page().paintRetiredCanvasNode(fromNode);
exports.resetCanvasWithRejectedPaint=()=>page().resetCanvasWithRejectedPaint();
exports.paintOneBackingCell=()=>page().paintOneBackingCell();
exports.hideComponent=()=>{page().setData({showComponent:false});return true;};
exports.showComponent=()=>{page().setData({showComponent:true});return true;};
exports.recreate=()=>{page().createContext();return true;};
exports.savedPageDraw=(index,color,label)=>fillOwnedCanvas(getApp().savedPages[index],color,0,3,false,label);
exports.componentDraw=(color,label)=>page().selectComponent('#panel').paint(color,label);
exports.savedComponentDraw=(index,color,label)=>fillOwnedCanvas(getApp().savedComponents[index],color,0,3,false,label);
exports.noop=()=>true;
exports.startAggregateDraws=()=>{
  const app=getApp();app.aggregate={next:0,rejected:[],callbacks:[],settled:[],errors:[],retry:false};
  app.aggregateDash=Array(50000).fill(1);
  return exports.continueAggregateDraws();
};
exports.continueAggregateDraws=(limit=25)=>{
  const app=getApp(),state=app.aggregate,ctx=page().ctx;
  while(state.next<Math.min(limit,25)){
    const index=state.next;
    if(!state.retry){
      ctx.setLineDash(app.aggregateDash,0);
      ctx.setFillStyle(index===19?'blue':index===24?'green':'red');ctx.fillRect(0,0,3,2);
    }
    try {
      ctx.draw(false,()=>state.callbacks.push(index))
        .then(()=>state.settled.push(index),error=>state.errors.push({index,code:error.code}));
      state.next++;state.retry=false;
    } catch(error) {
      state.rejected.push({index,code:error.code,errMsg:error.errMsg});state.retry=true;break;
    }
  }
  return {next:state.next,rejections:state.rejected.length,retry:state.retry};
};
exports.inspectAggregateDraws=()=>getApp().aggregate;
exports.inspect=()=>({callbacks:getApp().callbacks,results:getApp().results,errors:getApp().errors,
  unloads:getApp().unloads,pageContexts:getApp().savedPages.length,componentContexts:getApp().savedComponents.length});
"#;
const PAGE: &str = r#"
Page({
  data:{showCanvas:true,showComponent:true},
  onLoad(){
    this.createContext();
    if(getApp().queueBeforeFirst)this.paint('red',0,3,false,'queued');
  },
  onUnload(){getApp().unloads++;},
  createContext(){this.ctx=wx.createCanvasContext('shared',this);getApp().savedPages.push(this.ctx);},
  paint(color,x,width,reserve,label){return fillOwnedCanvas(this.ctx,color,x,width,reserve,label);},
  invalid(){
    this.ctx.setFillStyle('blue');this.ctx.fillRect(1,0,1,2);
    // Both commands are finite JS/f32 inputs; their composed f32 CTM is not.
    // Renderer admission rejects the whole reserve batch before any pixels.
    this.ctx.scale(1e30,1e30);this.ctx.scale(1e30,1e30);
    return submitOwnedCanvas(this.ctx,true,'invalid');
  }
});
"#;
const COMPONENT: &str = r#"
Component({methods:{paint(color,label){
  if(!this.ctx){this.ctx=wx.createCanvasContext('shared',this);getApp().savedComponents.push(this.ctx);}
  return fillOwnedCanvas(this.ctx,color,0,3,false,label);
}}});
"#;
const PAGE_WXML: &str = r#"
<view style="position:relative;width:8px;height:4px;background-color:#ffffff">
  <canvas wx:if="{{showCanvas}}" id="page-canvas" canvas-id="shared" width="3" height="2"
    style="position:absolute;left:0px;top:0px;width:3px;height:2px"/>
  <panel wx:if="{{showComponent}}" id="panel"
    style="position:absolute;left:4px;top:0px;width:3px;height:2px"/>
</view>
"#;
const COMPONENT_WXML: &str = r#"
<canvas id="component-canvas" canvas-id="shared" width="3" height="2" style="width:3px;height:2px"/>
"#;

const SELECTOR_CANVAS_PAGE: &str = r#"
Page({
  data:{showCanvas:true},
  selectCanvasNode(color){
    const fail=error=>{this.canvasSelection={error:error.code||String(error)};};
    wx.createSelectorQuery().select('#selector-canvas')
      .fields({node:true,size:true,rect:true}).exec(([rect])=>{
        wx.createSelectorQuery().select('#selector-canvas')
          .node(({node})=>this.paintSelection(rect,node,color)).exec().catch(fail);
      }).catch(fail);
  },
  paintSelection(rect,node,color){
    const canvas=rect.node;
    const ctx=canvas.getContext('2d');
    this.canvasRect=rect;
    this.canvasContext=ctx;
    // Supersample independently of the page's logical and output sizes.
    const scale=wx.getWindowInfo().pixelRatio*4;
    canvas.width=rect.width*scale;
    canvas.height=rect.height*scale;
    this.canvasSelection={
      sameNode:canvas===node,
      sameContext:ctx===node.getContext('2d'),
      replacement:!!this.firstCanvas && canvas!==this.firstCanvas && ctx!==this.firstContext,
      rect:[rect.left,rect.top,rect.right,rect.bottom,rect.width,rect.height],
      backing:[canvas.width,canvas.height]
    };
    if(!this.firstCanvas){this.firstCanvas=canvas;this.firstContext=ctx;}
    ctx.scale(scale,scale);
    ctx.fillStyle=color;
    ctx.fillRect(0,0,rect.width,rect.height);
  },
  touchStart(event){this.paintTouch(event,'blue');},
  touchCancel(event){this.paintTouch(event,'red');},
  paintTouch(event,color){
    const touch=event.changedTouches[0], rect=this.canvasRect, ctx=this.canvasContext;
    ctx.fillStyle=color;
    ctx.fillRect(Math.floor(touch.clientX-rect.left),Math.floor(touch.clientY-rect.top),1,1);
  },
  resetCanvasWithRejectedPaint(){
    this.canvasRect.node.width=this.canvasRect.node.width;
    this.canvasContext.fillStyle='not-a-color';
    this.canvasContext.fillRect(0,0,12,8);
  },
  paintOneBackingCell(){
    this.canvasContext.fillStyle='blue';
    this.canvasContext.fillRect(4,0,4,4);
  },
  paintRetiredCanvasNode(fromNode){
    try {
      const ctx=fromNode?this.firstCanvas.getContext('2d'):this.firstContext;
      if(ctx){ctx.fillStyle='blue';ctx.fillRect(0,0,12,8);}
    } catch(error) {if(error.code!=='ERR_CANCELLED')throw error;}
    return true;
  }
});
"#;
const SELECTOR_CANVAS_WXML: &str = r#"
<view style="position:relative;width:8px;height:4px;background-color:#ffffff">
  <canvas wx:if="{{showCanvas}}" id="selector-canvas" type="2d"
    style="position:absolute;left:2px;top:1px;width:3px;height:2px"
    bindtouchstart="touchStart" bindtouchcancel="touchCancel"/>
</view>
"#;

fn engines() -> Vec<EngineKind> {
    vec![
        #[cfg(feature = "quickjs-native")]
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native")]
        EngineKind::V8,
    ]
}

struct Fixture {
    session: Session,
    sequence: u64,
}

impl Fixture {
    fn new(engine: EngineKind, queue_before_first: bool) -> Self {
        Self::with_mode(engine, queue_before_first, PageRenderMode::ExternalFrame)
    }

    fn with_mode(
        engine: EngineKind,
        queue_before_first: bool,
        page_render_mode: PageRenderMode,
    ) -> Self {
        Self::with_page(
            engine,
            queue_before_first,
            page_render_mode,
            PAGE,
            PAGE_WXML,
        )
    }

    fn with_page(
        engine: EngineKind,
        queue_before_first: bool,
        page_render_mode: PageRenderMode,
        page: &str,
        wxml: &str,
    ) -> Self {
        let mut manifest = ContainerManifestV1::default();
        manifest.compiler.commit = "owned-canvas-real-session-page-contract".into();
        manifest.app.app_json = "app.json".into();
        manifest.app.entry_module = "module:app.js".into();
        manifest.routes.push(Route {
            id: format!("route:{ROUTE}"),
            path: ROUTE.into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: format!("module:{ROUTE}.js"),
        });
        manifest.components.push(Component {
            id: format!("components:{ROUTE}.json"),
            owner: format!("{ROUTE}.json"),
            using_components: BTreeMap::from([("panel".into(), "components/panel/index".into())]),
            multiple_slots: None,
        });
        let mut modules = Vec::new();
        for (id, source, scope) in [
            ("module:app.js", APP, ModuleScope::App),
            ("module:pages/index/index.js", page, ModuleScope::Page),
            (
                "module:components/panel/index.js",
                COMPONENT,
                ModuleScope::Component,
            ),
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
            ("template:pages/index/index.wxml", wxml),
            ("template:components/panel/index.wxml", COMPONENT_WXML),
        ] {
            let bytes = parse_wxml(source).unwrap().canonical_json().unwrap();
            let pointer = format!("sha256:{}", hex_digest(&bytes));
            manifest.templates.push(Template {
                id: id.into(),
                wxml_ast: pointer.clone(),
                bindings: vec![],
                wxs_modules: BTreeMap::new(),
            });
            blobs.insert(pointer, bytes);
        }
        for name in [
            "wx.createCanvasContext",
            "wx.createOffscreenCanvas",
            "wx.canIUse",
            "wx.canvas.draw",
            "wx.pageScrollTo",
            "wx.createSelectorQuery",
            "wx.getWindowInfo",
            "getCurrentPages",
            "Page.selectComponent",
            "wx.reLaunch",
        ] {
            manifest
                .capabilities
                .insert(name.into(), CapabilitySupport::Full);
        }
        manifest.refresh_integrity().unwrap();
        let mut config = SessionConfig {
            engine,
            page_render_mode,
            ..Default::default()
        };
        config.host.window_width = 8;
        config.host.window_height = 4;
        let mut fixture = Self {
            session: Session::new(manifest, config).unwrap(),
            sequence: 0,
        };
        fixture.ok(op::APP_INIT, json!({"modules":modules,"blobs":blobs}));
        fixture.ok(op::APP_LIFECYCLE, json!({"event":"launch"}));
        fixture.call("queueBeforeFirst", json!([queue_before_first]));
        fixture.ok(op::PAGE_PUSH, json!({"path":ROUTE}));
        fixture
    }

    fn ready(engine: EngineKind) -> Self {
        let mut fixture = Self::new(engine, false);
        fixture.render();
        fixture
    }

    fn raw(&mut self, operation: &str, payload: Value) -> BridgeBatch {
        self.sequence += 1;
        self.session.dispatch(BridgeEnvelope::request(
            "session-1",
            format!("owned-page-{}", self.sequence),
            operation,
            payload,
        ))
    }

    fn ok(&mut self, operation: &str, payload: Value) -> Value {
        let batch = self.raw(operation, payload);
        assert!(
            batch
                .messages
                .iter()
                .all(|message| message.op != op::ERROR && message.payload["ok"] != false),
            "{operation}: {batch:?}"
        );
        assert_eq!(batch.messages[0].payload["ok"], true, "{batch:?}");
        batch.messages[0].payload.clone()
    }

    fn call(&mut self, export: &str, args: Value) -> Value {
        self.ok(
            op::MODULE_CALL,
            json!({"moduleId":"module:app.js","export":export,"args":args}),
        )["result"][0]
            .clone()
    }

    fn commit_layout(&mut self) -> u64 {
        self.ok(
            op::RENDER_COMMIT,
            json!({
                "templateId":"template:pages/index/index.wxml","useSessionResources":true,
                "viewport":{"width":8,"height":4}
            }),
        );
        self.session.render_revision()
    }

    fn render(&mut self) {
        // A first-frame queued draw may publish a newer image revision during
        // the commit's effect drain. Acknowledge the actual current revision.
        let revision = self.commit_layout();
        self.session.acknowledge_presentation(revision).unwrap();
        self.call("noop", json!([]));
    }

    fn inspect(&mut self) -> Value {
        self.call("noop", json!([]));
        self.call("inspect", json!([]))
    }

    fn accepted(&self) -> RenderFrame {
        self.session.renderer().last_frame().unwrap().clone()
    }

    fn snapshot(&self) -> RenderSnapshot {
        self.session.render_snapshot().unwrap()
    }

    fn draw(&mut self, color: &str, x: u32, width: u32, reserve: bool, label: &str) {
        assert_eq!(
            self.call("draw", json!([color, x, width, reserve, label])),
            true
        );
    }

    fn touch_selector_canvas(&mut self, kind: &str) {
        let contact = json!({"identifier":7,"clientX":3.5,"clientY":1.5,"pageX":3.5,"pageY":1.5});
        let touches = if kind == "touchstart" {
            json!([&contact])
        } else {
            json!([])
        };
        let event = self.ok(
            op::EVENT_BATCH,
            json!({"events":[{"type":kind,"x":3.5,"y":1.5,"timeStamp":100,
                "touches":touches,"changedTouches":[contact]}]}),
        );
        assert_eq!(event["events"], 1, "{kind}: {event}");
    }
}

fn pixel(snapshot: &RenderSnapshot, x: usize, y: usize) -> [u8; 4] {
    let index = y * snapshot.stride as usize + x * 4;
    snapshot.pixels[index..index + 4].try_into().unwrap()
}

fn canvas(node: &RenderNode, scoped: bool) -> Option<&RenderNode> {
    if node.tag.as_deref() == Some("canvas") && node.event_owner_scope_id.is_some() == scoped {
        return Some(node);
    }
    node.children.iter().find_map(|child| canvas(child, scoped))
}

fn geometry(frame: &RenderFrame) -> Vec<(Option<String>, Rect)> {
    fn visit(node: &RenderNode, output: &mut Vec<(Option<String>, Rect)>) {
        output.push((node.event_identity.clone(), node.bounds));
        for child in &node.children {
            visit(child, output);
        }
    }
    let mut output = Vec::new();
    visit(&frame.root, &mut output);
    output
}

fn labels(state: &Value, field: &str) -> Vec<String> {
    state[field]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["label"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn real_page_draw_publishes_pixels_without_relayout_or_page_frame_id_change() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        let before = f.accepted();
        let revision = f.session.render_revision();
        let input = f.session.last_frame_input(revision).cloned();
        let target = f.session.accepted_page_observation().unwrap().target;
        assert_eq!(
            canvas(&before.root, false).unwrap().bounds,
            Rect {
                x: 0.,
                y: 0.,
                width: 3.,
                height: 2.
            }
        );
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        f.draw("red", 0, 3, false, "first");
        let after = f.accepted();
        assert!(f.session.render_revision() > revision, "{engine:?}");
        assert_eq!(after.frame_id, before.frame_id);
        assert_eq!(f.snapshot().frame_id, before.frame_id);
        assert_eq!(geometry(&after), geometry(&before));
        assert_eq!(
            f.session.last_frame_input(f.session.render_revision()),
            input.as_ref()
        );
        assert_eq!(
            f.session.accepted_page_observation().unwrap().target,
            target
        );
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&f.snapshot(), 2, 1), [255, 0, 0, 255]);
        assert_eq!(pixel(&f.snapshot(), 3, 0), [255, 255, 255, 255]);
        assert!(canvas(&after.root, false).unwrap().image.is_some());
        let state = f.inspect();
        assert_eq!(labels(&state, "callbacks"), ["first"]);
        assert_eq!(
            state["results"],
            json!([{"label":"first","width":3,"height":2}])
        );
        assert_eq!(state["errors"], json!([]));
        assert!(
            f.session.canvas_snapshot("shared").is_none(),
            "owned surfaces do not share the legacy canvasId map"
        );
        assert!(f.session.execution_fault().is_none());
    }
}

#[test]
fn selector_canvas_image_load_and_replacement_are_async_and_keep_source_pixels() {
    const PAGE: &str = r#"
Page({data:{showCanvas:true},selectCanvasNode(){
  wx.createSelectorQuery().select('#selector-canvas').node(({node})=>{
    node.width=3;node.height=2;
    const ctx=node.getContext('2d'), image=node.createImage(), bad=node.createImage();
    const log=[];this.canvasSelection={log};
    image.onerror=()=>log.push('stale');bad.onerror=()=>log.push('error');
    image.onload=function(){
      log.push(this===image && image.complete && image.width===1 && image.height===1 ? 'loaded':'invalid');
      ctx.drawImage(image,0,0);
      image.onload=()=>{ctx.drawImage(image,1,0); log.push('replaced');};
      image.src='data:image/rgba8;width=1;height=1;base64,AAD//w==';
    };
    bad.src=image.src='data:image/png;base64,AAAA';
    image.src='data:image/rgba8;width=1;height=1;base64,/wAA/w==';
    log.push('set');
  }).exec();
}});
"#;
    for engine in engines() {
        let mut f = Fixture::with_page(engine, false, PageRenderMode::Raster, PAGE, SELECTOR_CANVAS_WXML);
        f.render();
        f.call("selectCanvasNode", json!([]));
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as u64 + 60_000_000_000;
        for tick in 1..=3 {
            f.session.poll_timers(now + tick * 16_000_000);
            f.render();
        }
        assert_eq!(
            f.call("inspectCanvasNode", json!([]))["log"],
            json!(["set", "error", "loaded", "replaced"]),
            "{engine:?}"
        );
        let snapshot = f.snapshot();
        assert_eq!(pixel(&snapshot, 2, 1), [255,0,0,255]);
        assert_eq!(pixel(&snapshot, 3, 1), [0,0,255,255]);
    }
}
#[test]
fn selector_canvas_gradients_reach_page_pixels_through_live_brush_state() {
    const PAGE: &str = r#"
Page({data:{showCanvas:true},selectCanvasNode(){
  wx.createSelectorQuery().select('#selector-canvas').node(({node})=>{
    node.width=12;node.height=8;
    const ctx=node.getContext('2d');
    const linear=ctx.createLinearGradient(0.5,0,2.5,0);
    linear.addColorStop(0,'red');
    ctx.fillStyle=linear;
    ctx.scale(4,4);
    ctx.beginPath();ctx.rect(0,0,3,1);
    ctx.save();ctx.translate(1,1);ctx.fillStyle='green';
    linear.addColorStop(1,'blue');
    ctx.restore();ctx.fill();
    const radial=ctx.createRadialGradient(1.5,1.5,0.4,1.5,1.5,0.8);
    radial.addColorStop(1,'#000');radial.addColorStop(0,'#0f0');
    ctx.strokeStyle=radial;ctx.lineWidth=1;
    ctx.beginPath();ctx.moveTo(0,1.5);ctx.lineTo(3,1.5);ctx.stroke();
    let rejected=0;
    for(const invalid of [()=>linear.addColorStop(1.1,'red'),()=>linear.addColorStop(0,'bad'),
      ()=>ctx.createLinearGradient(0,0,Infinity,0),()=>ctx.createRadialGradient(0,0,-1,1,1,1)]){
      try{invalid();}catch(error){if(error.code==='ERR_INVALID_REQUEST')rejected++;}
    }
    this.canvasSelection={same:ctx.fillStyle===linear && ctx.strokeStyle===radial,rejected};
  }).exec();
}});
"#;
    for engine in engines() {
        let mut f = Fixture::with_page(
            engine,
            false,
            PageRenderMode::Raster,
            PAGE,
            SELECTOR_CANVAS_WXML,
        );
        f.render();
        f.call("selectCanvasNode", json!([]));
        assert_eq!(
            f.call("inspectCanvasNode", json!([])),
            json!({"same":true,"rejected":4}),
            "{engine:?}"
        );
        let snapshot = f.snapshot();
        let left = pixel(&snapshot, 2, 1);
        let right = pixel(&snapshot, 4, 1);
        assert!(left[0] > 200 && left[2] < 55, "{engine:?} {left:?}");
        assert!(right[2] > 200 && right[0] < 55, "{engine:?} {right:?}");
        assert!(pixel(&snapshot, 3, 2)[1] > 220, "{engine:?}");
        assert!(pixel(&snapshot, 2, 2)[1] < 55, "{engine:?}");
        assert_eq!(pixel(&snapshot, 5, 2), [255; 4], "{engine:?}");
    }
}

#[test]
fn native_selector_canvas_2d_paints_and_rejects_retired_nodes() {
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const GREEN: [u8; 4] = [0, 128, 0, 255];

    for engine in engines() {
        let mut f = Fixture::with_page(
            engine,
            false,
            PageRenderMode::Raster,
            SELECTOR_CANVAS_PAGE,
            SELECTOR_CANVAS_WXML,
        );
        f.render();
        let initial_layout = f.accepted();
        assert_eq!(pixel(&f.snapshot(), 3, 1), WHITE, "{engine:?}");

        let assert_paint = |f: &Fixture, layout: &RenderFrame, expected| {
            let frame = f.accepted();
            let snapshot = f.snapshot();
            assert_eq!(frame.frame_id, layout.frame_id, "{engine:?}");
            assert_eq!(snapshot.frame_id, layout.frame_id, "{engine:?}");
            assert_eq!(geometry(&frame), geometry(layout), "{engine:?}");
            let image = canvas(&frame.root, false)
                .unwrap()
                .image
                .as_ref()
                .expect("painted canvas must carry an image");
            let backing = &frame.images[&image.resource];
            assert_eq!((backing.width, backing.height), (12, 8), "{engine:?}");
            assert_eq!(
                [
                    pixel(&snapshot, 2, 1), // unchanged left column
                    pixel(&snapshot, 3, 1), // touched cell
                    pixel(&snapshot, 3, 2), // unchanged bottom row
                    pixel(&snapshot, 5, 1), // outside the canvas
                ],
                expected,
                "{engine:?}"
            );
        };
        let selection = |replacement| {
            json!({"sameNode":true,"sameContext":true,"replacement":replacement,
                "rect":[2,1,5,3,3,2],"backing":[12,8]})
        };

        f.call("selectCanvasNode", json!(["red"]));
        assert_eq!(
            f.call("inspectCanvasNode", json!([])),
            selection(false),
            "{engine:?}"
        );
        assert_paint(&f, &initial_layout, [RED, RED, RED, WHITE]);

        f.touch_selector_canvas("touchstart");
        assert_paint(&f, &initial_layout, [RED, BLUE, RED, WHITE]);
        f.touch_selector_canvas("touchcancel");
        assert_paint(&f, &initial_layout, [RED, RED, RED, WHITE]);

        let rejected = f.raw(
            op::MODULE_CALL,
            json!({"moduleId":"module:app.js","export":"resetCanvasWithRejectedPaint","args":[]}),
        );
        assert!(
            rejected
                .messages
                .iter()
                .any(|message| message.op == op::ERROR || message.payload["ok"] == false),
            "invalid paint must be rejected: {rejected:?}",
        );
        assert_paint(&f, &initial_layout, [RED, RED, RED, WHITE]);
        f.call("paintOneBackingCell", json!([]));
        assert_paint(&f, &initial_layout, [WHITE, BLUE, WHITE, WHITE]);

        f.call("hideCanvas", json!([]));
        f.render();
        assert!(canvas(&f.accepted().root, false).is_none(), "{engine:?}");
        f.call("showCanvas", json!([]));
        f.render();
        let replacement_layout = f.accepted();
        assert_eq!(pixel(&f.snapshot(), 3, 1), WHITE, "{engine:?}");
        f.call("selectCanvasNode", json!(["green"]));
        assert_eq!(
            f.call("inspectCanvasNode", json!([])),
            selection(true),
            "{engine:?}"
        );
        assert_paint(&f, &replacement_layout, [GREEN, GREEN, GREEN, WHITE]);

        let fresh_pixels = f.snapshot();
        let fresh_revision = f.session.render_revision();
        // Test both a retained context and one requested again from the old node.
        for from_node in [false, true] {
            assert_eq!(f.call("paintRetiredCanvasNode", json!([from_node])), true);
            f.call("noop", json!([]));
            assert_eq!(f.session.render_revision(), fresh_revision, "{engine:?}");
            assert_eq!(f.snapshot(), fresh_pixels, "{engine:?}");
        }
        assert!(f.session.execution_fault().is_none(), "{engine:?}");
    }
}

#[test]
fn page_canvas_deadlines_do_not_include_callback_time_or_leave_an_idle_timer() {
    let page = r#"
Page({selectCanvasNode(){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const times=[];this.canvasSelection={times};
    const record=t=>{
      times.push(t-times[0]);
      if (times.length < 6) node.requestAnimationFrame(record);
    };
    node.requestAnimationFrame(t=>{
      times.push(t);
      node.cancelAnimationFrame(cancelled);
      // Re-register with a wall clock later than this poll. Only the host's
      // frame cadence matters; normal one-shot timers still use wall time.
      const stamp=Date.now;
      Date.now=()=>stamp()+120000;
      try {
        node.requestAnimationFrame(record);
        setTimeout(()=>times.push(-1),0);
      } finally {Date.now=stamp;}
    });
    const cancelled=node.requestAnimationFrame(()=>times.push(-2));
  }).exec();
}});
"#;
    let markup =
        r#"<canvas type="webgl" id="gpu" width="8" height="4" style="width:8px;height:4px"/>"#;
    for engine in engines() {
        let mut f = Fixture::with_page(engine, false, PageRenderMode::Raster, page, markup);
        f.render();
        f.call("selectCanvasNode", json!([]));
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as u64 + 60_000_000_000;
        let calls = |f: &mut Fixture| {
            f.call("inspectCanvasNode", json!([]))["times"]
                .as_array()
                .expect("canvas timestamps")
                .clone()
        };
        f.session.poll_timers(now);
        let first = calls(&mut f);
        assert_eq!(first.len(), 1, "{engine:?}: {first:?}");
        f.session.poll_timers(now + 15_000_000);
        assert_eq!(calls(&mut f), first);
        f.session.poll_timers(now + 16_000_000);
        let second = calls(&mut f);
        assert_eq!(second.len(), 2, "{engine:?}: {second:?}");
        assert!((second[1].as_f64().unwrap() - 16.).abs() < 1e-6);
        // Poll 3 ms late. The next callback is still due on the original grid.
        f.session.poll_timers(now + 35_000_000);
        f.session.poll_timers(now + 47_000_000);
        assert_eq!(calls(&mut f).len(), 3);
        f.session.poll_timers(now + 48_000_000);
        assert_eq!(calls(&mut f).len(), 4);
        // Missed intervals coalesce; the final callback retires the timer.
        f.session.poll_timers(now + 95_000_000);
        f.session.poll_timers(now + 110_000_000);
        assert_eq!(calls(&mut f).len(), 5);
        f.session.poll_timers(now + 111_000_000);
        let stream = calls(&mut f);
        assert_eq!(stream.len(), 6);
        for (time, expected) in stream.iter().skip(1).zip([16., 35., 48., 95., 111.]) {
            assert!(
                (time.as_f64().unwrap() - expected).abs() < 1e-6,
                "{engine:?}: {stream:?}"
            );
        }
        let idle = f.session.poll_timers(now + 135_000_000);
        assert!(
            !idle.messages.iter().any(|m| m.payload["timers"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty())),
            "{engine:?}: {idle:?}"
        );
        f.session.poll_timers(now + 120_000_000_000);
        assert_eq!(calls(&mut f).last(), Some(&json!(-1)));
    }
}

#[test]
fn page_canvas_frames_share_a_timestamp_and_obey_cancel_visibility_and_retirement() {
    let page = r#"
Page({selectCanvasNode(){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const result=this.canvasSelection={calls:[],gaps:[],leakedClock:'__container_canvas_frame_clock' in globalThis};
    let previous;
    function record(id,t){
      result.calls.push(id);
      if(previous===undefined)result.first=t;
      else result.gaps.push(t-previous);
      previous=t;
    }
    function resumed(t){
      record(5,t);
      node.requestAnimationFrame(recovered=>{
        record(6,recovered);
        node.requestAnimationFrame(()=>getApp().callbacks.push({label:'stale'}));
      });
    }
    node.requestAnimationFrame(t=>{
      record(1,t);
      node.cancelAnimationFrame(other);
      setTimeout(function(){result.timerArgs=Array.from(arguments);},0,'ordinary',7);
      node.requestAnimationFrame(later=>{
        record(3,later);
        const gl=node.getContext('webgl');gl.clearColor(1,0,0,1);gl.clear(gl.COLOR_BUFFER_BIT);
        node.requestAnimationFrame(loaded=>{record(4,loaded);node.requestAnimationFrame(resumed);});
      });
    });
    const other=node.requestAnimationFrame(()=>result.calls.push(-1));
    node.requestAnimationFrame(t=>record(2,t));
    const cancelled=node.requestAnimationFrame(()=>result.calls.push(-2));
    node.cancelAnimationFrame(cancelled);
  }).exec();
}});
"#;
    let markup = r#"<canvas type="webgl" id="gpu" width="8" height="4" style="width:8px;height:4px"/>"#;
    for engine in engines() {
        let mut f = Fixture::with_page(engine, false, PageRenderMode::Raster, page, markup);
        f.render();
        f.call("selectCanvasNode", json!([]));
        // Leave ample headroom for timers rearmed from wall time on show.
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as u64 + 60_000_000_000;
        f.ok(op::APP_LIFECYCLE, json!({"event":"hide"}));
        f.session.poll_timers(now);
        f.ok(op::APP_LIFECYCLE, json!({"event":"show"}));
        // 前台宿主重新提交布局并确认呈现后才有当前画布的绘制权限。
        f.render();
        assert_eq!(f.call("inspectCanvasNode", json!([]))["calls"], json!([]));
        f.session.poll_timers(now + 20_000_000);
        let first = f.call("inspectCanvasNode", json!([]));
        assert_eq!(first["calls"], json!([1, 2]), "{engine:?} {first}");
        assert_eq!(first["leakedClock"], false);
        assert!((0.0..86_400_000.0).contains(&first["first"].as_f64().unwrap()));
        assert_eq!(first["gaps"], json!([0]), "{engine:?} {first}");
        let batch = f.session.poll_timers(now + 40_000_000);
        assert!(batch.messages.iter().all(|m| m.op != op::ERROR), "{batch:?}");
        let next = f.call("inspectCanvasNode", json!([]));
        assert_eq!(next["calls"], json!([1, 2, 3]), "{engine:?} {next}");
        assert_eq!(next["timerArgs"], json!(["ordinary", 7]));
        assert_eq!(next["gaps"], json!([0, 20]), "{engine:?} {next}");
        assert_eq!(pixel(&f.snapshot(), 4, 2), [255, 0, 0, 255], "{batch:?}");

        f.session.poll_timers(now + 80_000_000);
        let loaded = f.call("inspectCanvasNode", json!([]));
        assert_eq!(loaded["calls"], json!([1, 2, 3, 4]), "{engine:?} {loaded}");
        assert_eq!(loaded["gaps"], json!([0, 20, 40]), "{engine:?} {loaded}");

        // A resumed timer can become eligible after a backwards host clock change.
        f.ok(op::APP_LIFECYCLE, json!({"event":"hide"}));
        f.session.poll_timers(now + 120_000_000);
        f.ok(op::APP_LIFECYCLE, json!({"event":"show"}));
        f.render();
        assert_eq!(f.call("inspectCanvasNode", json!([])), loaded);
        f.session.poll_timers(now + 60_000_000);
        f.session.poll_timers(now + 80_000_000);
        let resumed = f.call("inspectCanvasNode", json!([]));
        assert_eq!(
            resumed["gaps"],
            json!([0, 20, 40, 0, 20]),
            "{engine:?} {resumed}"
        );
        f.ok(
            op::API_CALL,
            json!({"name":"wx.reLaunch","url":format!("/{ROUTE}")}),
        );
        f.render();
        f.session.poll_timers(now + 100_000_000);
        assert_eq!(f.inspect()["callbacks"], json!([]));
    }
}

#[test]
fn native_selector_canvas_webgl_clears_resizes_and_retires_on_kind_switch() {
    const WXML: &str = r#"
<view style="position:relative;width:8px;height:4px;background-color:#ffffff">
  <canvas id="gl" type="{{kind}}" width="3" height="2"
    style="position:absolute;left:2px;top:1px;width:3px;height:2px"/>
</view>
"#;
    const GL_PAGE: &str = r#"
Page({
  data:{kind:'webgl'},
  selectCanvasNode(kind){
    wx.createSelectorQuery().select('#gl').node(({node})=>{
      const excluded=node.getContext(kind==='2d'?'webgl':'2d')===null;
      const ctx=node.getContext(kind);
      this.canvasSelection={excluded,offscreen:wx.canIUse('createOffscreenCanvas.object.type'),same:ctx===node.getContext(kind),
        fresh:node!==this.node && ctx!==this.ctx};
      this.node=node;
      this.ctx=ctx;
      if(kind==='2d'){
        ctx.fillStyle='blue';
        ctx.fillRect(0,0,3,2);
      }else{
        if(!this.first)this.first=ctx;
        ctx.clearColor(1,0,0,1);
        ctx.clear(ctx.COLOR_BUFFER_BIT);
      }
    }).exec().catch(error=>{this.canvasSelection={error:error.code||String(error)};});
  },
  resizeAndClear(){
    this.node.width=6;
    this.node.height=4;
    this.ctx.clearColor(0,1,0,1);
    this.ctx.clear(this.ctx.COLOR_BUFFER_BIT);
    return [this.ctx.drawingBufferWidth,this.ctx.drawingBufferHeight];
  },
  paintRetiredCanvasNode(){
    try {
      this.first.clearColor(0,0,0,1);
      this.first.clear(this.first.COLOR_BUFFER_BIT);
    } catch(error) {if(error.code!=='ERR_CANCELLED')throw error;}
    return true;
  }
});
"#;
    for engine in engines() {
        let mut f = Fixture::with_page(engine, false, PageRenderMode::Raster, GL_PAGE, WXML);
        for kind in ["webgl", "webgl2", "2d"] {
            if kind != "webgl" {
                f.call("switchCanvasKind", json!([kind]));
            }
            f.render();
            let layout = f.accepted();
            assert_eq!(pixel(&f.snapshot(), 3, 1), [255; 4], "{engine:?} {kind}");
            f.call("selectCanvasNode", json!([kind]));
            assert_eq!(
                f.call("inspectCanvasNode", json!([])),
                json!({"excluded":true,"offscreen":true,"same":true,"fresh":true}),
                "{engine:?} {kind}"
            );
            let expected = if kind == "2d" {
                [0, 0, 255, 255]
            } else {
                [255, 0, 0, 255]
            };
            let snapshot = f.snapshot();
            assert_eq!(snapshot.frame_id, layout.frame_id);
            assert_eq!(pixel(&snapshot, 3, 1), expected, "{engine:?} {kind}");
            assert_eq!(pixel(&snapshot, 5, 1), [255; 4]);
            if kind != "webgl" {
                let revision = f.session.render_revision();
                f.call("paintRetiredCanvasNode", json!([]));
                f.call("noop", json!([]));
                assert_eq!(f.session.render_revision(), revision);
                assert_eq!(f.snapshot(), snapshot);
            }
            if kind != "2d" {
                assert_eq!(f.call("resizeAndClear", json!([])), json!([6, 4]));
                let frame = f.accepted();
                let node = canvas(&frame.root, false).unwrap();
                if f.session.accepted_page_observation().unwrap().snapshot.is_none() {
                    // 外部纹理只在显式截图时读回，不允许把旧 CPU 图像作为当前帧。
                    assert_eq!(kind, "webgl");
                    assert!(matches!(engine, EngineKind::Quickjs | EngineKind::V8));
                    assert_eq!(std::env::var("WEAPP_CONTAINER_WEBGL_COMPOSITE").as_deref(), Ok("1"));
                    assert!(node.image.is_none());
                } else {
                    let backing = &frame.images[&node.image.as_ref().unwrap().resource];
                    assert_eq!((backing.width, backing.height), (6, 4));
                }
                assert_eq!(geometry(&frame), geometry(&layout));
                assert_eq!(pixel(&f.snapshot(), 4, 2), [0, 255, 0, 255]);
            }
        }
        assert!(f.session.execution_fault().is_none(), "{engine:?}");
    }
}

#[test]
fn public_api_canvas_id_and_owner_fields_cannot_repaint_the_page_canvas() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 3, false, "owned");
        let accepted = f.accepted();
        let pixels = f.snapshot();
        let revision = f.session.render_revision();
        f.ok(op::API_CALL, json!({
            "name":"wx.canvas.draw","canvasId":"shared","width":3,"height":2,"reserve":false,
            "owner":{"pageId":"1","scopeId":null},"context":"1","nodeGeneration":1,
            "commands":[{"op":"setFillStyle","args":["blue"]},{"op":"fillRect","args":[0,0,3,2]}]
        }));
        assert_eq!(f.session.render_revision(), revision, "{engine:?}");
        assert_eq!(f.accepted(), accepted);
        assert_eq!(f.snapshot(), pixels);
        assert_eq!(
            pixel(&f.session.canvas_snapshot("shared").unwrap(), 0, 0),
            [0, 0, 255, 255]
        );
    }
}

#[test]
fn rejected_owned_reserve_batch_preserves_pixels_and_the_next_reserve_base() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 1, false, "first");
        let pixels = f.snapshot();
        let frame = f.accepted();
        let revision = f.session.render_revision();
        assert_eq!(f.call("invalid", json!([])), true);
        assert_eq!(f.session.render_revision(), revision, "{engine:?}");
        assert_eq!(f.snapshot(), pixels);
        assert_eq!(f.accepted(), frame);
        let state = f.inspect();
        assert_eq!(labels(&state, "callbacks"), ["first"]);
        assert_eq!(labels(&state, "errors"), ["invalid"]);
        f.draw("green", 2, 1, true, "reserve");
        let next = f.snapshot();
        assert_eq!(pixel(&next, 0, 0), [255, 0, 0, 255]);
        assert_eq!(
            pixel(&next, 1, 0),
            [255, 255, 255, 255],
            "failed blue pixels and commands must not enter replay"
        );
        assert_eq!(pixel(&next, 2, 0), [0, 128, 0, 255]);
        assert_eq!(next.frame_id, frame.frame_id);
        assert_eq!(labels(&f.inspect(), "callbacks"), ["first", "reserve"]);
        assert!(f.session.execution_fault().is_none());
    }
}

#[test]
fn onload_draw_waits_for_the_first_accepted_canvas_declaration() {
    for engine in engines() {
        let mut f = Fixture::new(engine, true);
        assert!(f.session.render_snapshot().is_none());
        let waiting = f.inspect();
        assert_eq!(waiting["pageContexts"], 1);
        assert_eq!(waiting["callbacks"], json!([]));
        assert_eq!(waiting["results"], json!([]));
        assert_eq!(waiting["errors"], json!([]));
        f.render();
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255], "{engine:?}");
        let state = f.inspect();
        assert_eq!(labels(&state, "callbacks"), ["queued"]);
        assert_eq!(labels(&state, "results"), ["queued"]);
        assert_eq!(state["errors"], json!([]));
        f.call("noop", json!([]));
        assert_eq!(
            labels(&f.inspect(), "callbacks"),
            ["queued"],
            "first-frame completion is delivered once"
        );
    }
}

#[test]
fn removed_and_recreated_canvas_never_rebinds_the_old_context() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 3, false, "first");
        f.call("hideCanvas", json!([]));
        f.render();
        assert!(canvas(&f.accepted().root, false).is_none());
        f.call("showCanvas", json!([]));
        f.render();
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        let revision = f.session.render_revision();
        f.draw("blue", 0, 3, true, "stale");
        assert_eq!(f.session.render_revision(), revision, "{engine:?}");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        let state = f.inspect();
        assert_eq!(labels(&state, "callbacks"), ["first"]);
        assert_eq!(
            state["errors"],
            json!([{"label":"stale","code":"ERR_CANCELLED"}])
        );
        f.call("recreate", json!([]));
        f.draw("green", 0, 3, true, "fresh");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [0, 128, 0, 255]);
        assert_eq!(labels(&f.inspect(), "callbacks"), ["first", "fresh"]);
    }
}

#[test]
fn component_same_canvas_id_is_isolated_and_detached_receiver_cannot_repaint() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 3, false, "page");
        f.call("componentDraw", json!(["blue", "component"]));
        let frame = f.accepted();
        let component = canvas(&frame.root, true).unwrap();
        assert_eq!((component.bounds.width, component.bounds.height), (3., 2.));
        let x = component.bounds.x as usize;
        let y = component.bounds.y as usize;
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&f.snapshot(), x, y), [0, 0, 255, 255], "{engine:?}");
        f.call("hideComponent", json!([]));
        f.render();
        assert!(canvas(&f.accepted().root, true).is_none());
        f.call("showComponent", json!([]));
        f.render();
        let revision = f.session.render_revision();
        f.call("savedComponentDraw", json!([0, "green", "detached"]));
        assert_eq!(f.session.render_revision(), revision);
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&f.snapshot(), x, y), [255, 255, 255, 255]);
        let state = f.inspect();
        assert_eq!(
            state["errors"],
            json!([{"label":"detached","code":"ERR_CANCELLED"}])
        );
        f.call("componentDraw", json!(["green", "replacement"]));
        assert_eq!(pixel(&f.snapshot(), x, y), [0, 128, 0, 255]);
        assert_eq!(
            labels(&f.inspect(), "callbacks"),
            ["page", "component", "replacement"]
        );
    }
}

#[test]
fn relaunch_unloads_the_old_page_and_rejects_its_saved_context() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 3, false, "old-page");
        let old_page = f.session.app_service().pages().current().unwrap().id;
        f.ok(
            op::API_CALL,
            json!({"name":"wx.reLaunch","url":format!("/{ROUTE}")}),
        );
        f.render();
        assert_ne!(
            f.session.app_service().pages().current().unwrap().id,
            old_page
        );
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        let revision = f.session.render_revision();
        f.call("savedPageDraw", json!([0, "blue", "unloaded"]));
        assert_eq!(f.session.render_revision(), revision, "{engine:?}");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        let state = f.inspect();
        assert_eq!(state["unloads"], 1);
        assert_eq!(state["pageContexts"], 2);
        assert_eq!(
            state["errors"],
            json!([{"label":"unloaded","code":"ERR_CANCELLED"}])
        );
        f.draw("green", 0, 3, false, "new-page");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [0, 128, 0, 255]);
        assert_eq!(labels(&f.inspect(), "callbacks"), ["old-page", "new-page"]);
    }
}

#[test]
fn unrestricted_renderer_borrow_retires_owned_context_even_after_new_manifest_frame() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 3, false, "before-borrow");
        let old_pixels = f.snapshot();
        let revision = f.session.render_revision();
        let _ = f.session.renderer_mut();
        assert!(!f.session.has_current_skia_scene());
        f.draw("blue", 0, 3, true, "after-borrow");
        assert_eq!(f.session.render_revision(), revision, "{engine:?}");
        assert_eq!(f.snapshot(), old_pixels);
        f.render();
        assert!(f.session.has_current_skia_scene());
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        let restored_revision = f.session.render_revision();
        f.draw("blue", 0, 3, true, "after-frame");
        assert_eq!(f.session.render_revision(), restored_revision);
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        assert_eq!(
            f.inspect()["errors"],
            json!([
                {"label":"after-borrow","code":"ERR_CANCELLED"},
                {"label":"after-frame","code":"ERR_CANCELLED"}
            ])
        );
        f.call("recreate", json!([]));
        f.draw("green", 0, 3, false, "fresh");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [0, 128, 0, 255]);
        assert!(f.session.execution_fault().is_none());
    }
}

#[test]
fn draw_queued_behind_declaration_removal_never_paints_the_retired_occurrence() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 3, false, "first");
        let old_frame = f.accepted();
        let old_revision = f.session.render_revision();
        f.call("hideCanvas", json!([]));
        f.draw("blue", 0, 3, true, "queued-stale");
        assert_eq!(f.session.render_revision(), old_revision, "{engine:?}");
        assert_eq!(f.accepted(), old_frame);
        let pending = f.inspect();
        assert_eq!(labels(&pending, "callbacks"), ["first"]);
        assert_eq!(pending["errors"], json!([]));
        f.render();
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        assert_eq!(
            f.inspect()["errors"],
            json!([{"label":"queued-stale","code":"ERR_CANCELLED"}])
        );
        f.call("showCanvas", json!([]));
        f.render();
        f.draw("blue", 0, 3, true, "still-stale");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        assert_eq!(labels(&f.inspect(), "callbacks"), ["first"]);
    }
}

#[test]
fn logical_resize_candidate_keeps_canvas_history_transactional_and_rebinds_the_same_occurrence() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 1, false, "first");
        let old_frame = f.accepted();
        let old_pixels = f.snapshot();
        let old_revision = f.session.render_revision();
        let viewport = Rect {
            x: 0.,
            y: 0.,
            width: 10.,
            height: 4.,
        };
        let candidate = f.session.prepare_dev_logical_resize(viewport, 1.).unwrap();
        assert!(candidate.picture().is_some());
        drop(candidate);
        assert_eq!(f.session.render_revision(), old_revision, "{engine:?}");
        assert_eq!(f.accepted(), old_frame);
        assert_eq!(f.snapshot(), old_pixels);
        // Geometry abort retires input authority, so a normal current-size
        // manifest frame is required before any further owned publication.
        f.render();
        f.draw("green", 2, 1, true, "after-abort");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&f.snapshot(), 2, 0), [0, 128, 0, 255]);
        let candidate = f.session.prepare_dev_logical_resize(viewport, 1.).unwrap();
        let mut accepted = candidate.accept_with_retirement();
        assert!(accepted
            .take_effects()
            .messages
            .iter()
            .all(|message| message.op != op::ERROR));
        drop(accepted);
        f.session
            .acknowledge_presentation(f.session.render_revision())
            .unwrap();
        assert_eq!(f.snapshot().width, 10);
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&f.snapshot(), 2, 0), [0, 128, 0, 255]);
        f.draw("blue", 1, 1, true, "after-resize");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&f.snapshot(), 1, 0), [0, 0, 255, 255]);
        assert_eq!(pixel(&f.snapshot(), 2, 0), [0, 128, 0, 255]);
        assert_eq!(f.inspect()["errors"], json!([]));
    }
}

#[test]
fn same_call_setdata_removal_is_applied_before_the_owned_draw_can_publish() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        f.draw("red", 0, 3, false, "first");
        let frame = f.accepted();
        let pixels = f.snapshot();
        let revision = f.session.render_revision();
        assert_eq!(f.call("hideAndDraw", json!([])), true);
        assert_eq!(
            f.session.render_revision(),
            revision,
            "same-call write must precede private draw: {engine:?}"
        );
        assert_eq!(f.accepted(), frame);
        assert_eq!(f.snapshot(), pixels);
        let waiting = f.inspect();
        assert_eq!(labels(&waiting, "callbacks"), ["first"]);
        assert_eq!(waiting["errors"], json!([]));
        f.render();
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        assert_eq!(
            f.inspect()["errors"],
            json!([{"label":"same-turn","code":"ERR_CANCELLED"}])
        );
    }
}

#[test]
fn draw_callback_setdata_is_applied_before_the_next_already_queued_draw() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        let revision = f.session.render_revision();
        assert_eq!(f.call("callbackHideAndDraw", json!([])), true);
        assert_eq!(
            f.session.render_revision(),
            revision + 1,
            "only the first candidate may publish before its callback: {engine:?}"
        );
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&f.snapshot(), 1, 0), [255, 255, 255, 255]);
        let waiting = f.inspect();
        assert_eq!(labels(&waiting, "callbacks"), ["first-callback"]);
        assert_eq!(waiting["errors"], json!([]));
        f.render();
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 255, 255, 255]);
        assert_eq!(
            f.inspect()["errors"],
            json!([{"label":"after-callback","code":"ERR_CANCELLED"}])
        );
    }
}

#[test]
fn aggregate_capture_admission_rejects_synchronously_and_all_twenty_five_native_draws_settle() {
    for engine in engines() {
        let mut f = Fixture::ready(engine);
        let first = f.call("startAggregateDraws", json!([]));
        assert_eq!(
            first,
            json!({"next":19,"rejections":1,"retry":true}),
            "{engine:?}"
        );
        f.call("noop", json!([]));
        let initial = f.call("inspectAggregateDraws", json!([]));
        assert_eq!(pixel(&f.snapshot(), 0, 0), [255, 0, 0, 255]);
        assert_eq!(
            initial["callbacks"],
            json!((0..19).collect::<Vec<_>>()),
            "{engine:?}"
        );
        assert_eq!(
            initial["settled"],
            json!((0..19).collect::<Vec<_>>()),
            "{engine:?}"
        );
        assert_eq!(initial["errors"], json!([]));
        assert_eq!(initial["rejected"][0]["index"], 19);
        assert_eq!(initial["rejected"][0]["code"], "ERR_RESOURCE_LIMIT");
        assert!(initial["rejected"][0]["errMsg"]
            .as_str()
            .unwrap()
            .contains("item budget"));
        // Retry draw itself before adding another command: synchronous rejection
        // must leave that exact 50,000-scalar batch available to the next turn.
        let retry = f.call("continueAggregateDraws", json!([20]));
        assert_eq!(
            retry,
            json!({"next":20,"rejections":1,"retry":false}),
            "{engine:?}"
        );
        assert_eq!(
            pixel(&f.snapshot(), 0, 0),
            [0, 0, 255, 255],
            "the rejected original commands must publish blue on retry"
        );
        let retry = f.call("continueAggregateDraws", json!([]));
        assert_eq!(
            retry,
            json!({"next":25,"rejections":1,"retry":false}),
            "{engine:?}"
        );
        f.call("noop", json!([]));
        let state = f.call("inspectAggregateDraws", json!([]));
        assert_eq!(
            state["callbacks"],
            json!((0..25).collect::<Vec<_>>()),
            "{engine:?}"
        );
        assert_eq!(
            state["settled"],
            json!((0..25).collect::<Vec<_>>()),
            "{engine:?}"
        );
        assert_eq!(state["errors"], json!([]));
        f.call("noop", json!([]));
        assert_eq!(
            f.call("inspectAggregateDraws", json!([])),
            state,
            "no duplicate completion after ACK"
        );
        assert!(f.session.execution_fault().is_none(), "{engine:?}");
        assert_eq!(pixel(&f.snapshot(), 0, 0), [0, 128, 0, 255]);
    }
}

#[cfg(all(target_os = "macos", feature = "skia-gpu-metal"))]
mod metal_session {
    use super::*;
    use container_bridge::BridgeErrorCode;
    use objc2::{rc::Retained, runtime::ProtocolObject};
    use objc2_metal::{
        MTLBlitCommandEncoder, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder,
        MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLOrigin, MTLPixelFormat,
        MTLRegion, MTLResource, MTLSize, MTLStorageMode, MTLTexture, MTLTextureDescriptor,
        MTLTextureUsage,
    };
    use std::{ptr::NonNull, sync::Arc};

    const WIDTH: u32 = 8;
    const HEIGHT: u32 = 4;

    fn texture(device: &ProtocolObject<dyn MTLDevice>) -> Retained<ProtocolObject<dyn MTLTexture>> {
        let descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                WIDTH as usize,
                HEIGHT as usize,
                false,
            )
        };
        descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        // Shared storage is CPU-coherent on unified-memory GPUs. Managed
        // storage needs the explicit GPU-to-CPU synchronization below.
        descriptor.setStorageMode(if device.hasUnifiedMemory() {
            MTLStorageMode::Shared
        } else {
            MTLStorageMode::Managed
        });
        device
            .newTextureWithDescriptor(&descriptor)
            .expect("Metal texture")
    }

    fn wait_and_read(
        queue: &ProtocolObject<dyn MTLCommandQueue>,
        texture: &ProtocolObject<dyn MTLTexture>,
    ) -> Vec<u8> {
        // This command buffer uses the exact queue attached to Session, so
        // completion follows Skia's flush-and-submit. Keep all handles alive.
        let barrier = queue.commandBuffer().expect("same-queue Metal barrier");
        if texture.storageMode() == MTLStorageMode::Managed {
            let blit = barrier.blitCommandEncoder().expect("Metal readback blit");
            unsafe { blit.synchronizeTexture_slice_level(texture, 0, 0) };
            blit.endEncoding();
        }
        barrier.commit();
        barrier.waitUntilCompleted();
        assert_eq!(barrier.status(), MTLCommandBufferStatus::Completed);
        assert!(barrier.error().is_none(), "Metal barrier failed");
        let mut bytes = vec![0; (WIDTH * HEIGHT * 4) as usize];
        unsafe {
            texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::new(bytes.as_mut_ptr().cast()).unwrap(),
                (WIDTH * 4) as usize,
                MTLRegion {
                    origin: MTLOrigin { x: 0, y: 0, z: 0 },
                    size: MTLSize {
                        width: WIDTH as usize,
                        height: HEIGHT as usize,
                        depth: 1,
                    },
                },
                0,
            );
        }
        bytes
    }

    fn submit_and_read(
        session: &mut Session,
        queue: &ProtocolObject<dyn MTLCommandQueue>,
        texture: &Retained<ProtocolObject<dyn MTLTexture>>,
    ) -> Vec<u8> {
        let revision = session.render_revision();
        unsafe {
            session
                .render_last_frame_to_metal_texture(Retained::as_ptr(texture).cast(), WIDTH, HEIGHT)
                .unwrap();
        }
        let pixels = wait_and_read(queue, texture);
        assert_eq!(session.render_revision(), revision);
        pixels
    }

    fn bgra(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
        let index = (y * WIDTH as usize + x) * 4;
        bytes[index..index + 4].try_into().unwrap()
    }

    fn assert_page_pixels(bytes: &[u8], canvas_bgra: [u8; 4]) {
        assert_eq!(bytes.len(), (WIDTH * HEIGHT * 4) as usize);
        for y in 0..HEIGHT as usize {
            for x in 0..WIDTH as usize {
                let expected = if x < 3 && y < 2 {
                    canvas_bgra
                } else {
                    [255, 255, 255, 255]
                };
                assert_eq!(bgra(bytes, x, y), expected, "Metal page pixel ({x}, {y})");
            }
        }
    }

    #[test]
    #[ignore = "requires a real macOS Metal device; run explicitly for Session GPU validation"]
    fn real_page_canvas_repaint_submits_to_metal_and_acks_exact_revision() {
        let device = MTLCreateSystemDefaultDevice().expect("real Metal device");
        let queue = device.newCommandQueue().expect("Metal queue");
        for engine in engines() {
            let mut f = Fixture::with_mode(engine, false, PageRenderMode::NativeGpu);
            assert_eq!(f.session.page_render_mode(), PageRenderMode::NativeGpu);
            unsafe {
                f.session
                    .attach_metal_context(
                        Retained::as_ptr(&device).cast(),
                        Retained::as_ptr(&queue).cast(),
                    )
                    .unwrap();
            }
            assert!(f.session.has_metal_context());
            let first_revision = f.commit_layout();
            let layout = f.accepted();
            let input = f.session.last_frame_input(first_revision).cloned();
            let target = f
                .session
                .render_target_for_revision(first_revision)
                .unwrap();
            assert_eq!((target.width, target.height), (WIDTH, HEIGHT));
            assert!(input.is_some(), "{engine:?}");
            assert!(f.session.render_snapshot().is_none());
            assert!(f
                .session
                .accepted_page_observation()
                .unwrap()
                .snapshot
                .is_none());

            let first_texture = texture(&device);
            let first_pixels = submit_and_read(&mut f.session, &queue, &first_texture);
            assert_page_pixels(&first_pixels, [255, 255, 255, 255]);
            assert!(f.session.page_render_status().gpu_surface);
            // ACK is a host sequencing contract, not a GPU completion token.
            // This test only sends it after the real queue has completed.
            f.session.acknowledge_presentation(first_revision).unwrap();
            f.call("noop", json!([]));

            f.draw("red", 0, 3, false, "metal-red");
            let red_revision = f.session.render_revision();
            let red_frame = f.accepted();
            assert!(red_revision > first_revision, "{engine:?}");
            assert_eq!(red_frame.frame_id, layout.frame_id);
            assert_eq!(geometry(&red_frame), geometry(&layout));
            assert_eq!(f.session.last_frame_input(red_revision), input.as_ref());
            assert_eq!(
                f.session.render_target_for_revision(red_revision).unwrap(),
                target
            );
            let red_image_id = &canvas(&red_frame.root, false)
                .unwrap()
                .image
                .as_ref()
                .unwrap()
                .resource;
            let red_image = red_frame.images[red_image_id].clone();
            let retained_red_pixels = red_image.pixels.clone();
            assert_eq!((red_image.width, red_image.height), (3, 2));
            assert_eq!(retained_red_pixels, [255, 0, 0, 255].repeat(6));
            let red_texture = texture(&device);
            let red_pixels = submit_and_read(&mut f.session, &queue, &red_texture);
            assert_page_pixels(&red_pixels, [0, 0, 255, 255]);
            f.session.acknowledge_presentation(red_revision).unwrap();

            f.draw("blue", 0, 3, false, "metal-blue");
            let blue_revision = f.session.render_revision();
            let blue_frame = f.accepted();
            assert!(blue_revision > red_revision, "{engine:?}");
            assert_eq!(blue_frame.frame_id, layout.frame_id);
            assert_eq!(geometry(&blue_frame), geometry(&layout));
            assert_eq!(f.session.last_frame_input(blue_revision), input.as_ref());
            assert_eq!(
                f.session.render_target_for_revision(blue_revision).unwrap(),
                target
            );
            let stale = f
                .session
                .acknowledge_presentation(red_revision)
                .unwrap_err();
            assert_eq!(stale.code, BridgeErrorCode::Cancelled);
            assert_eq!(stale.message, "stale presentation revision");
            let blue_image_id = &canvas(&blue_frame.root, false)
                .unwrap()
                .image
                .as_ref()
                .unwrap()
                .resource;
            let blue_image = &blue_frame.images[blue_image_id];
            assert!(!Arc::ptr_eq(&red_image, blue_image));
            assert_eq!(blue_image.pixels, [0, 0, 255, 255].repeat(6));
            assert!(Arc::ptr_eq(&red_frame.images[red_image_id], &red_image));
            assert_eq!(red_image.pixels, retained_red_pixels);
            let blue_texture = texture(&device);
            let blue_pixels = submit_and_read(&mut f.session, &queue, &blue_texture);
            assert_page_pixels(&blue_pixels, [255, 0, 0, 255]);
            assert_eq!(wait_and_read(&queue, &red_texture), red_pixels);
            assert_eq!(wait_and_read(&queue, &first_texture), first_pixels);
            assert_eq!(red_image.pixels, retained_red_pixels);
            assert!(f.session.render_snapshot().is_none());
            assert!(f
                .session
                .accepted_page_observation()
                .unwrap()
                .snapshot
                .is_none());
            assert_eq!(
                f.session.accepted_page_observation().unwrap().target,
                target
            );
            f.session.acknowledge_presentation(blue_revision).unwrap();
            assert!(f
                .session
                .acknowledge_presentation(blue_revision)
                .unwrap()
                .messages
                .is_empty());
            let state = f.inspect();
            assert_eq!(labels(&state, "callbacks"), ["metal-red", "metal-blue"]);
            assert_eq!(labels(&state, "results"), ["metal-red", "metal-blue"]);
            assert_eq!(state["errors"], json!([]));
            assert!(f.session.execution_fault().is_none());
            eprintln!("Metal Session Canvas passed engine={engine:?} revisions={first_revision},{red_revision},{blue_revision}");
        }
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL with WEAPP_CONTAINER_WEBGL_GPU=1 and WEAPP_CONTAINER_WEBGL_COMPOSITE=1"]
fn native_webgl_retains_pixels_across_dynamic_layers_and_visibility() {
    if std::env::var("WEAPP_CONTAINER_WEBGL_COMPOSITE").as_deref() != Ok("1") {
        return;
    }
    let page = r#"
Page({data:{kind:'hidden'}, selectCanvasNode(mode){
  wx.createSelectorQuery().select(mode==='hud'?'#hud':'#gpu').node(({node})=>{
    if(mode==='hud') {
      const c=node.getContext('2d');c.fillStyle='#ff8800';c.fillRect(0,0,2,2);return;
    }
    const gl=this.gl=node.getContext('webgl',{premultipliedAlpha:false});
    gl.clearColor(0,0,1,1);gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.SCISSOR_TEST);gl.scissor(0,0,2,2);
    gl.clearColor(1,0,0,0.5);gl.clear(gl.COLOR_BUFFER_BIT);
    this.canvasSelection=gl.getParameter(gl.RENDERER);
  }).exec();
},paintOneBackingCell(){
  const g=this.gl;g.disable(g.SCISSOR_TEST);g.clearColor(0,1,0,1);g.clear(g.COLOR_BUFFER_BIT);return g.getError();
}});
"#;
    let markup = r#"<view style="position:relative;width:8px;height:4px;background-color:#000000">
      <canvas id="gpu" type="webgl" hidden="{{kind === 'hidden'}}" width="4" height="4" style="width:4px;height:4px"/>
      <view wx:if="{{kind === 'modal' || kind === 'mix'}}" style="position:absolute;top:0;left:0;width:2px;height:2px;background-color:#ff8800;z-index:2"/>
      <canvas wx:if="{{kind === 'mix'}}" id="hud" type="2d" width="2" height="2" style="position:absolute;left:2px;top:0;width:2px;height:2px;z-index:2"/>
    </view><view style="height:12px"/>"#;
    for engine in [
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native-webgl")]
        EngineKind::V8,
    ] {
        let mut f = Fixture::with_page(engine, false, PageRenderMode::Raster, page, markup);
        f.render();
        f.call("selectCanvasNode", json!(["gpu"]));
        let driver = f.call("inspectCanvasNode", json!([]));
        assert!(
            driver.is_string() && driver != "software-canvas",
            "{engine:?} {driver}"
        );
        let switch = |f: &mut Fixture, kind: &str| {
            f.call("switchCanvasKind", json!([kind]));
            f.render();
            f.snapshot()
        };
        let blue = [0, 0, 255, 255];
        let green = [0, 255, 0, 255];
        assert_eq!(pixel(&f.snapshot(), 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&switch(&mut f, "modal"), 0, 0), blue);
        assert!(f
            .session
            .accepted_page_observation()
            .unwrap()
            .snapshot
            .is_none());
        let revision = f.session.render_revision();
        assert_eq!(
            f.session.capture_render_snapshot().unwrap().unwrap(),
            f.snapshot()
        );
        let scaled = f.session.capture_render_snapshot_at_size(16, 8).unwrap();
        assert_eq!(scaled.pixels.len(), 16 * 8 * 4);
        assert_eq!(pixel(&scaled, 6, 6), blue);
        assert_eq!(pixel(&scaled, 13, 6), [0, 0, 0, 255]);
        assert_eq!(f.session.render_revision(), revision);
        let normal = f.session.capture_render_snapshot().unwrap().unwrap();
        assert_eq!(normal.pixels.len(), 8 * 4 * 4);
        assert_eq!(pixel(&normal, 3, 3), blue);
        let mixed = switch(&mut f, "mix");
        assert_eq!(pixel(&mixed, 1, 0), blue);
        assert_eq!(pixel(&mixed, 0, 3), [128, 0, 0, 255]);
        f.call("selectCanvasNode", json!(["hud"]));
        assert_eq!(pixel(&f.snapshot(), 3, 1), [255, 136, 0, 255]);
        assert_eq!(f.call("paintOneBackingCell", json!([])), 0);
        let mixed = f.snapshot();
        assert_eq!(pixel(&mixed, 3, 1), [255, 136, 0, 255]);
        assert_eq!(pixel(&mixed, 0, 3), green);
        assert_eq!(pixel(&switch(&mut f, "open"), 3, 1), green);
        assert!(f
            .session
            .accepted_page_observation()
            .unwrap()
            .snapshot
            .is_none());
        assert_eq!(pixel(&switch(&mut f, "hidden"), 0, 0), [0, 0, 0, 255]);
        assert_eq!(pixel(&switch(&mut f, "open"), 0, 0), green);
        f.ok(
            op::API_CALL,
            json!({"name":"wx.pageScrollTo","scrollTop":2,"duration":0}),
        );
        let moved = f.session.capture_render_snapshot().unwrap().unwrap();
        assert_eq!(pixel(&moved, 2, 0), green);
        assert_ne!(pixel(&moved, 2, 3), green);
        assert_eq!(f.call("paintOneBackingCell", json!([])), 0);
        f.ok(
            op::API_CALL,
            json!({"name":"wx.pageScrollTo","scrollTop":0,"duration":0}),
        );
        assert_eq!(pixel(&f.snapshot(), 2, 3), green);
        assert!(f
            .session
            .accepted_page_observation()
            .unwrap()
            .snapshot
            .is_none());
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL with WEAPP_CONTAINER_WEBGL_GPU=1 and WEAPP_CONTAINER_WEBGL_COMPOSITE=1"]
fn native_webgl_pair_publishes_visibility_and_keeps_pixels_across_scroll() {
    if std::env::var("WEAPP_CONTAINER_WEBGL_COMPOSITE").as_deref() != Ok("1") {
        return;
    }
    let page = r#"
Page({data:{kind:'open'}, selectCanvasNode(id){
  wx.createSelectorQuery().select('#'+id).node(({node})=>{
    const gl=this[id]=node.getContext('webgl',{premultipliedAlpha:false});
    if(id==='lower')gl.clearColor(0,0,1,1);else gl.clearColor(1,0,0,0.5);
    gl.clear(gl.COLOR_BUFFER_BIT);
    this.canvasSelection=gl.getParameter(gl.RENDERER);
  }).exec();
},paintOneBackingCell(){
  const gl=this.lower;gl.clearColor(0,1,0,1);gl.clear(gl.COLOR_BUFFER_BIT);return gl.getError();
}});
"#;
    let markup = r#"<view style="position:relative;width:8px;height:4px;background-color:#000000">
      <canvas id="lower" type="webgl" hidden="{{kind === 'both' || kind === 'lower'}}" width="4" height="4" style="width:4px;height:4px;display:block;opacity:{{kind === 'faded' ? 0.5 : 1}}"/>
      <canvas id="upper" type="webgl" wx:if="{{kind !== 'only'}}" hidden="{{kind === 'both' || kind === 'upper'}}" width="4" height="4" style="position:absolute;left:2px;top:0;display:block;width:4px;height:4px;z-index:2;opacity:{{kind === 'faded' ? 0.35 : 1}}"/>
    </view><view style="height:12px"/>"#;
    for engine in [
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native-webgl")]
        EngineKind::V8,
    ] {
        let mut f = Fixture::with_page(engine, false, PageRenderMode::Raster, page, markup);
        f.render();
        for name in ["lower", "upper"] {
            f.call("selectCanvasNode", json!([name]));
            let driver = f.call("inspectCanvasNode", json!([]));
            assert!(
                driver.is_string() && driver != "software-canvas",
                "{engine:?} {driver}"
            );
        }
        let switch = |f: &mut Fixture, kind: &str| {
            f.call("switchCanvasKind", json!([kind]));
            f.render();
            let s = f.snapshot();
            [pixel(&s, 0, 0), pixel(&s, 3, 0), pixel(&s, 5, 0)]
        };
        let blue = [0, 0, 255, 255];
        let green = [0, 255, 0, 255];
        let black = [0, 0, 0, 255];
        let red = [128, 0, 0, 255];
        let mix = switch(&mut f, "open");
        assert_eq!(mix[0], blue);
        assert_eq!(mix[2], red);
        assert!(mix[1][0] == 128 && (126..=128).contains(&mix[1][2]));
        assert_eq!(switch(&mut f, "faded"), mix);
        assert_eq!(switch(&mut f, "upper"), [blue, blue, black]);
        assert_eq!(switch(&mut f, "lower"), [black, red, red]);
        assert_eq!(switch(&mut f, "open"), mix);
        assert_eq!(switch(&mut f, "both"), [black; 3]);
        assert_eq!(f.call("paintOneBackingCell", json!([])), 0);
        assert_eq!(pixel(&f.snapshot(), 0, 0), black);
        let restored = switch(&mut f, "open");
        assert_eq!(restored[0], green);
        assert_eq!(restored[2], red);
        assert_eq!(restored[1], [128, mix[1][2], 0, 255]);
        f.ok(
            op::API_CALL,
            json!({"name":"wx.pageScrollTo","scrollTop":2,"duration":0}),
        );
        let scrolled = f.session.capture_render_snapshot().unwrap().unwrap();
        assert_eq!(pixel(&scrolled, 3, 0), restored[1]);
        assert_ne!(pixel(&scrolled, 3, 3), restored[1]);
        f.ok(
            op::API_CALL,
            json!({"name":"wx.pageScrollTo","scrollTop":0,"duration":0}),
        );
        assert_eq!(switch(&mut f, "only"), [green, green, black]);
        assert!(f
            .session
            .accepted_page_observation()
            .unwrap()
            .snapshot
            .is_none());
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_resolves_coverage_without_clipping_or_mutating_the_draw_target() {
    const PAGE: &str = r#"
Page({selectCanvasNode(){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const g=node.getContext('webgl'OPTIONS);
    const p=g.createProgram();
    for(const [kind,src] of [
      [g.VERTEX_SHADER,'attribute vec2 a;void main(){gl_Position=vec4(a,0.,1.);}'],
      [g.FRAGMENT_SHADER,'precision mediump float;void main(){gl_FragColor=vec4(1.);}']
    ]){
      const s=g.createShader(kind);g.shaderSource(s,src);g.compileShader(s);g.attachShader(p,s);g.deleteShader(s);
    }
    g.linkProgram(p);g.useProgram(p);
    g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
    g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,1,-1,-1,1]),g.STATIC_DRAW);
    const a=g.getAttribLocation(p,'a');g.enableVertexAttribArray(a);g.vertexAttribPointer(a,2,g.FLOAT,false,0,0);
    function render(n){
      node.width=n;node.height=n;g.viewport(0,0,n,n);g.disable(g.SCISSOR_TEST);
      g.clearColor(0,0,0,1);g.clear(g.COLOR_BUFFER_BIT);
      g.drawArrays(g.TRIANGLES,0,3);
      g.enable(g.SCISSOR_TEST);g.scissor(0,0,1,1);
      g.clearColor(0,1,0,1);g.clear(g.COLOR_BUFFER_BIT);
      const out=new Uint8Array(4);g.readPixels(1,n-2,1,1,g.RGBA,g.UNSIGNED_BYTE,out);
      const edge=out[0];g.readPixels(1,n-2,1,1,g.RGBA,g.UNSIGNED_BYTE,out);
      if(out[0]!==edge)throw Error('inconsistent repeated read');
      return edge;
    }
    const edges=[render(4),render(8),render(4)];
    g.clearColor(1,0,0,1);g.clear(g.COLOR_BUFFER_BIT);
    this.canvasSelection={driver:g.getParameter(g.RENDERER),aa:g.getContextAttributes().antialias,
      buffers:g.getParameter(g.SAMPLE_BUFFERS),samples:g.getParameter(g.SAMPLES),edges,error:g.getError()};
  }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
}});
"#;
    for (attrs, aa) in [("", true), (",{antialias:true}", true), (",{antialias:false}", false)] {
        for_each_hardware_webgl_page(&PAGE.replace("OPTIONS", attrs), |engine, fixture, info| {
            assert_eq!(info["error"], 0, "{engine:?} {info}");
            assert_eq!(info["aa"], aa);
            assert_eq!(info["samples"], if aa { 4 } else { 0 });
            assert_eq!(info["buffers"], if aa { 1 } else { 0 });
            let shot = fixture.snapshot();
            assert_eq!(pixel(&shot, 0, 3), [255, 0, 0, 255]);
            assert_eq!(pixel(&shot, 1, 3), [255; 4]);
            let edge = pixel(&shot, 1, 1)[0];
            assert_eq!((1..255).contains(&edge), aa, "{engine:?} {info}");
            assert_eq!(info["edges"], json!([edge, edge, edge]));
        });
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_depth_instancing_and_page_pixels() {
    let mut f = Fixture::with_page(
        EngineKind::Quickjs,
        false,
        PageRenderMode::Raster,
        r#"
Page({
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const g=node.getContext('webgl'), ext=g.getExtension('ANGLE_instanced_arrays');
      const p=g.createProgram();
      for(const [kind,src] of [
        [g.VERTEX_SHADER,'attribute vec2 a;attribute vec4 i;varying mediump vec3 c;void main(){gl_Position=vec4(a,i.w,1.0);c=i.xyz;}'],
        [g.FRAGMENT_SHADER,'precision mediump float;varying mediump vec3 c;void main(){gl_FragColor=vec4(c,1.0);}']
      ]){
        const s=g.createShader(kind);g.shaderSource(s,src);g.compileShader(s);g.attachShader(p,s);g.deleteShader(s);
      }
      g.linkProgram(p);g.useProgram(p);
      function input(name,data,width,divisor){
        const slot=g.getAttribLocation(p,name);
        g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());g.bufferData(g.ARRAY_BUFFER,new Float32Array(data),g.STATIC_DRAW);
        g.vertexAttribPointer(slot,width,g.FLOAT,false,0,0);g.enableVertexAttribArray(slot);ext.vertexAttribDivisorANGLE(slot,divisor);
      }
      input('a',[-1,-1,3,-1,-1,3],2,0);
      input('i',[1,0,0,-0.5,0,1,0,0.5],4,1);
      g.enable(g.DEPTH_TEST);g.clearDepth(1);g.clearColor(0,0,1,1);g.clear(g.COLOR_BUFFER_BIT|g.DEPTH_BUFFER_BIT);
      g.enable(g.SCISSOR_TEST);g.scissor(0,0,4,2);
      ext.drawArraysInstancedANGLE(g.TRIANGLES,0,3,2);
      const px=new Uint8Array(4);g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
      const error=g.getError();
      ext.drawArraysInstancedANGLE(g.TRIANGLES,0,3,3);
      this.canvasSelection={driver:g.getParameter(g.RENDERER),depth:g.getParameter(g.DEPTH_BITS),error,overrun:g.getError(),pixel:Array.from(px),private:typeof globalThis.__container_host_webgl==='undefined' && typeof globalThis.__container_host_encode==='undefined'};
    }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
  }
});
"#,
        r#"<canvas id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/>"#,
    );
    f.render();
    f.call("selectCanvasNode", json!([]));
    let info = f.call("inspectCanvasNode", json!([]));
    eprintln!("GPU page: {info}");
    assert_ne!(info["driver"], "software-canvas");
    assert_eq!(info["depth"], 24);
    assert_eq!(info["error"], 0);
    assert_eq!(info["overrun"], 1282);
    assert_eq!(info["private"], true);
    assert_eq!(info["pixel"], json!([255, 0, 0, 255]));
    let shot = f.snapshot();
    assert_eq!(pixel(&shot, 1, 0), [0, 0, 255, 255]);
    assert_eq!(pixel(&shot, 1, 3), [255, 0, 0, 255]);
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_mip_levels_follow_explicit_generation_not_base_updates() {
    const PAGE: &str = r#"
Page({
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const g=node.getContext('webgl',{antialias:false,depth:false});
      const p=g.createProgram();
      function shader(type,src){const sh=g.createShader(type);g.shaderSource(sh,src);g.compileShader(sh);g.attachShader(p,sh);}
      shader(g.VERTEX_SHADER,'attribute vec2 a; varying vec2 uv; void main(){uv=(a+1.)*0.5;gl_Position=vec4(a,0.,1.);}');
      shader(g.FRAGMENT_SHADER,'precision mediump float; varying vec2 uv; uniform sampler2D image; void main(){gl_FragColor=texture2D(image,uv);}');
      g.linkProgram(p);g.useProgram(p);
      const loc=g.getAttribLocation(p,'a');g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
      g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);
      g.vertexAttribPointer(loc,2,g.FLOAT,false,0,0);g.enableVertexAttribArray(loc);
      const target=g.TEXTURE_2D,tex=g.createTexture();g.bindTexture(target,tex);
      const data=new Uint8Array(16*16*4);
      for(let i=0;i<256;i++){data[i*4]=(i&2)?0:255;data[i*4+3]=255;}
      g.texImage2D(target,0,g.RGBA,16,16,0,g.RGBA,g.UNSIGNED_BYTE,data);
      g.viewport(0,0,4,4);
      const samples=[];
      function read(filter){
        g.texParameteri(target,g.TEXTURE_MIN_FILTER,filter);g.drawArrays(g.TRIANGLES,0,3);
        const px=new Uint8Array(4);g.readPixels(1,1,1,1,g.RGBA,g.UNSIGNED_BYTE,px);samples.push(px[0]);
      }
      read(g.NEAREST_MIPMAP_NEAREST);
      g.generateMipmap(target);
      for (const mode of [g.NEAREST_MIPMAP_NEAREST,g.LINEAR_MIPMAP_NEAREST,g.NEAREST_MIPMAP_LINEAR,g.LINEAR_MIPMAP_LINEAR]) read(mode);
      data.fill(232);g.texSubImage2D(target,0,0,0,16,16,g.RGBA,g.UNSIGNED_BYTE,data);
      read(g.NEAREST_MIPMAP_NEAREST);read(g.NEAREST);
      g.generateMipmap(target);read(g.NEAREST_MIPMAP_NEAREST);
      const fb=g.createFramebuffer();g.bindFramebuffer(g.FRAMEBUFFER,fb);
      g.framebufferTexture2D(g.FRAMEBUFFER,g.COLOR_ATTACHMENT0,target,tex,0);
      g.clearColor(0.25,0,0,1);g.clear(g.COLOR_BUFFER_BIT);g.bindFramebuffer(g.FRAMEBUFFER,null);
      g.generateMipmap(target);read(g.LINEAR_MIPMAP_LINEAR);
      const before=g.getError();
      g.texImage2D(target,0,g.RGBA,3,5,0,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array(60).fill(95));
      g.generateMipmap(target);
      const npot=g.getError();read(g.LINEAR_MIPMAP_LINEAR);
      g.deleteFramebuffer(fb);g.deleteTexture(tex);g.deleteProgram(p);
      this.canvasSelection={driver:g.getParameter(g.RENDERER),samples,before,npot,error:g.getError()};
    }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
  }
});
"#;
    for (api, npot, last) in [("webgl", 0x0502, 0), ("webgl2", 0, 95)] {
        for_each_hardware_webgl_page(
            &PAGE.replace("'webgl'", &format!("'{api}'")),
            |engine, _, observed| {
                assert_eq!(observed["before"], 0, "{engine:?}: {observed}");
                assert_eq!(observed["npot"], npot, "{api} {engine:?}: {observed}");
                assert_eq!(observed["error"], 0, "{engine:?}: {observed}");
                let red = observed["samples"].as_array().unwrap();
                assert_eq!(red[0], 0);
                // 四种缩小过滤都应读到条纹均值；只更新基级仍保留旧链，重新生成才能读到新值。
                for value in &red[1..=5] {
                    assert!((127..=128).contains(&value.as_u64().unwrap()), "{observed}");
                }
                assert_eq!(&red[6..], &[json!(232), json!(232), json!(64), json!(last)]);
            },
        );
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_indexed_texture_and_resize() {
    let mut f = Fixture::with_page(
        EngineKind::Quickjs,
        false,
        PageRenderMode::Raster,
        r#"
Page({
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const g=node.getContext('webgl',{depth:false});
      const p=g.createProgram();
      function shader(type,src){const sh=g.createShader(type);g.shaderSource(sh,src);g.compileShader(sh);return sh;}
      const bad=shader(g.VERTEX_SHADER,'void main(){while(true){}}');
      const v=shader(g.VERTEX_SHADER,'attribute vec2 a;void main(){gl_Position=vec4(a,0.,1.);}');
      const frag=shader(g.FRAGMENT_SHADER,'precision mediump float; uniform sampler2D image; uniform vec3 tint[2];void main(){vec3 c=vec3(0.); for(int j=0;j<2;++j){ c+=tint[j]; } gl_FragColor=texture2D(image,vec2(0.5))*vec4(c,1.0);}');
      g.attachShader(p,v);g.attachShader(p,frag);g.linkProgram(p);g.useProgram(p);
      g.detachShader(p,v);g.detachShader(p,frag);
      g.uniform3fv(g.getUniformLocation(p,'tint[0]'),new Float32Array([1,0,0,0,1,0]));
      const loc=g.getAttribLocation(p,'a');const buf=g.createBuffer();
      g.bindBuffer(g.ARRAY_BUFFER,buf);g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);
      g.vertexAttribPointer(loc,2,g.FLOAT,false,0,0);g.enableVertexAttribArray(loc);
      g.bindBuffer(g.ELEMENT_ARRAY_BUFFER,g.createBuffer());g.bufferData(g.ELEMENT_ARRAY_BUFFER,new Uint16Array([0,1,2]),g.STATIC_DRAW);
      const tex=g.createTexture();g.bindTexture(g.TEXTURE_2D,tex);g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MIN_FILTER,g.NEAREST);
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,1,1,0,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array([0,255,255,255]));
      g.drawElements(g.TRIANGLES,3,g.UNSIGNED_SHORT,0);
      const a=new Uint8Array(4);g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,a);
      node.width=4;
      const b=new Uint8Array(4);g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,b);
      g.deleteTexture(tex);g.deleteBuffer(buf);g.deleteProgram(p);
      this.canvasSelection={a:Array.from(a),b:Array.from(b),error:g.getError(),depth:g.getParameter(g.DEPTH_BITS),bad:g.getShaderParameter(bad,g.COMPILE_STATUS),alive:g.isProgram(p)||g.isBuffer(buf)||g.isTexture(tex)};
    }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
  }
});
"#,
        r#"<canvas id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/>"#,
    );
    f.render();
    f.call("selectCanvasNode", json!([]));
    assert_eq!(
        f.call("inspectCanvasNode", json!([])),
        json!({"a":[0,255,0,255],"b":[0,0,0,0],"error":0,"depth":0,"bad":false,"alive":false})
    );
}

#[test]
fn webgl_scissored_straight_alpha_is_filtered_after_premultiplication() {
    // Width 2 -> 4: samples are clamped at the two ends and 75%/25% inside.
    // The transparent texel retains its blue channel for guest readPixels only.
    let page = r#"
Page({selectCanvasNode(){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    node.width=2;node.height=2;
    const gl=node.getContext('webgl',{premultipliedAlpha:false});
    gl.clearColor(0,0,1,0);gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.SCISSOR_TEST);gl.scissor(0,0,1,2);
    gl.clearColor(1,0,0,1);gl.clear(gl.COLOR_BUFFER_BIT);
    gl.disable(gl.SCISSOR_TEST);
    const pixels=new Uint8Array(8);gl.readPixels(0,0,2,1,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
    this.canvasSelection={pixels:Array.from(pixels),error:gl.getError()};
  }).exec();
}});
"#;
    let markup = r#"<view style="width:4px;height:4px;background-color:#000000"><canvas id="gpu" type="webgl" style="width:4px;height:4px"/></view>"#;
    for engine in engines() {
        let mut f = Fixture::with_page(engine, false, PageRenderMode::Raster, page, markup);
        f.render();
        f.call("selectCanvasNode", json!([]));
        let info = f.call("inspectCanvasNode", json!([]));
        assert_eq!(info["error"], 0, "{engine:?} {info}");
        assert_eq!(info["pixels"], json!([255, 0, 0, 255, 0, 0, 255, 0]));
        let shot = f.snapshot();
        for (x, expected) in [255u8, 191, 64, 0].into_iter().enumerate() {
            let [red, green, blue, alpha] = pixel(&shot, x, 1);
            assert_eq!([green, blue, alpha], [0, 0, 255], "{engine:?} x={x}");
            assert!(red.abs_diff(expected) <= 1, "{engine:?} x={x}: {red}");
        }
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_canvas_radius_only_clips_its_background() {
    let page = r#"
Page({selectCanvasNode(){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const g=node.getContext('webgl');
    g.clearColor(1,0,0,1);g.clear(g.COLOR_BUFFER_BIT);
    this.canvasSelection={driver:g.getParameter(g.RENDERER),error:g.getError()};
  }).exec();
}});
"#;
    let markup = r#"<view style="width:8px;height:4px;background-color:#0000ff"><canvas id="gpu" type="webgl" width="8" height="4" style="width:8px;height:4px;border-radius:2px;background-color:#00ff00"/></view>"#;
    for engine in [
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native-webgl")]
        EngineKind::V8,
    ] {
        let mut f = Fixture::with_page(engine, false, PageRenderMode::Raster, page, markup);
        f.render();
        let underlay = f.snapshot();
        assert_eq!(pixel(&underlay, 4, 2), [0, 255, 0, 255]);
        // Skia 对圆弧抗锯齿，角落可混入一部分绿色；软件栅格化按中心采样。
        let [red, green, blue, alpha] = pixel(&underlay, 0, 0);
        assert_eq!([red, alpha], [0, 255]);
        assert!(blue > green && u16::from(blue) + u16::from(green) >= 254);
        f.call("selectCanvasNode", json!([]));
        let info = f.call("inspectCanvasNode", json!([]));
        assert_eq!(info["error"], 0, "{info}");
        assert_ne!(info["driver"], "software-canvas");
        if std::env::var("WEAPP_CONTAINER_WEBGL_COMPOSITE").as_deref() == Ok("1") {
            assert!(f
                .session
                .accepted_page_observation()
                .unwrap()
                .snapshot
                .is_none());
        }
        let shot = f.snapshot();
        assert_eq!(pixel(&shot, 4, 2), [255, 0, 0, 255]);
        assert_eq!(pixel(&shot, 0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&shot, 0, 0), pixel(&shot, 7, 3));
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
fn for_each_hardware_webgl_page(page: &str, check: impl Fn(EngineKind, &mut Fixture, &Value)) {
    for engine in [
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native-webgl")]
        EngineKind::V8,
    ] {
        let mut f = Fixture::with_page(
            engine,
            false,
            PageRenderMode::Raster,
            page,
            r#"<canvas id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/>"#,
        );
        f.render();
        f.call("selectCanvasNode", json!([]));
        let info = f.call("inspectCanvasNode", json!([]));
        assert!(
            matches!(info["driver"].as_str(), Some(name) if !name.is_empty() && name != "software-canvas"),
            "{engine:?}: {info}"
        );
        check(engine, &mut f, &info);
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_releases_removed_nodes_even_with_live_guest_handles() {
    const PAGE: &str = r#"
Page({
  data:{showCanvas:true}, held:[],
  selectCanvasNode(kind){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const gl=node.getContext(kind);
      this.held.push(gl);
      gl.clearColor(0,1,0,1);gl.clear(gl.COLOR_BUFFER_BIT);
      this.canvasSelection={driver:gl.getParameter(gl.RENDERER),held:this.held.length};
    }).exec();
  },
  paintRetiredCanvasNode(){
    const gl=this.held[0];
    try{gl.clearColor(1,0,0,1);gl.clear(gl.COLOR_BUFFER_BIT);}
    catch(error){if(error.code!=='ERR_CANCELLED')throw error;}
    return true;
  }
});
"#;
    for engine in [
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native-webgl")]
        EngineKind::V8,
    ] {
        let mut f = Fixture::with_page(
            engine,
            false,
            PageRenderMode::Raster,
            PAGE,
            r#"<canvas wx:if="{{showCanvas}}" id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/>"#,
        );
        for i in 0..9 {
            if i > 0 {
                f.call("hideCanvas", json!([]));
                f.render();
                f.call("showCanvas", json!([]));
            }
            f.render();
            let kind = if i % 2 == 0 { "webgl" } else { "webgl2" };
            f.call("selectCanvasNode", json!([kind]));
            let info = f.call("inspectCanvasNode", json!([]));
            assert_eq!(info["held"], i + 1, "{engine:?}");
            assert!(
                matches!(info["driver"].as_str(), Some(name) if !name.is_empty() && name != "software-canvas"),
                "{engine:?} {info}"
            );
            if i > 0 {
                f.call("paintRetiredCanvasNode", json!([]));
            }
            assert_eq!(pixel(&f.snapshot(), 1, 1), [0, 255, 0, 255]);
        }
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn registration_and_removal_in_one_turn_does_not_exhaust_native_slots() {
    const PAGE: &str = r#"
Page({
  data:{showCanvas:true}, held:[],
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const gl=node.getContext('webgl2');
      this.held.push(gl);
      this.canvasSelection={driver:gl.getParameter(gl.RENDERER),held:this.held.length};
      this.setData({showCanvas:false});
    }).exec();
  }
});
"#;
    for engine in [
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native-webgl")]
        EngineKind::V8,
    ] {
        let mut f = Fixture::with_page(
            engine,
            false,
            PageRenderMode::Raster,
            PAGE,
            r#"<canvas wx:if="{{showCanvas}}" id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/>"#,
        );
        for count in 1..=6 {
            f.render();
            f.call("selectCanvasNode", json!([]));
            let info = f.call("inspectCanvasNode", json!([]));
            assert_eq!(info["held"], count, "{engine:?}");
            assert!(
                matches!(info["driver"].as_str(), Some(name) if !name.is_empty() && name != "software-canvas"),
                "{engine:?} {info}"
            );
            f.render();
            f.call("showCanvas", json!([]));
        }
    }
}

#[test]
fn software_filter_pages_keep_pixels_when_switching_sampling_and_blending() {
    const PAGE: &str = r#"
Page({selectCanvasNode(kind){
  if(this.savedGL){
    const g=this.savedGL, value=new Uint8Array(4);
    g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,value);
    this.canvasSelection={pixel:Array.from(value),error:g.getError()};return;
  }
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const g=node.getContext(kind,{antialias:false}),p=g.createProgram();
    const vs='attribute vec2 pos; varying vec2 uv; void main(){uv=pos*.5+.5;gl_Position=vec4(pos,0.,1.);}';
    const fs=`precision highp float; varying vec2 uv;uniform sampler2D page;uniform vec2 delta;
      vec4 tap(vec2 at){if(at.x<0. || at.x>1.)return vec4(0.,0.,1.,1.);return texture2D(page,at);}
      void main(){gl_FragColor=tap(uv+delta);}`;
    for(const [type,text] of [[g.VERTEX_SHADER,vs],[g.FRAGMENT_SHADER,fs]]){
      const sh=g.createShader(type);g.shaderSource(sh,text);g.compileShader(sh);
      if(!g.getShaderParameter(sh,g.COMPILE_STATUS))throw Error(g.getShaderInfoLog(sh));g.attachShader(p,sh);
    }
    g.bindAttribLocation(p,0,'pos');g.linkProgram(p);g.useProgram(p);
    g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
    g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);
    g.enableVertexAttribArray(0);g.vertexAttribPointer(0,2,g.FLOAT,false,0,0);
    const T=g.TEXTURE_2D,delta=g.getUniformLocation(p,'delta');
    g.bindTexture(T,g.createTexture());g.texParameteri(T,g.TEXTURE_MIN_FILTER,g.NEAREST);
    g.texParameteri(T,g.TEXTURE_MAG_FILTER,g.NEAREST);
    g.texImage2D(T,0,g.RGBA,2,1,0,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array([255,0,0,255,0,255,0,255]));
    g.viewport(0,0,4,4);g.uniform2f(delta,-.25,0);g.drawArrays(g.TRIANGLES,0,3);
    // Differing filters require derivative lanes. Keep the first two columns intact.
    g.texParameteri(T,g.TEXTURE_MIN_FILTER,g.LINEAR);g.enable(g.SCISSOR_TEST);g.scissor(2,0,2,4);
    g.uniform2f(delta,0,0);g.drawArrays(g.TRIANGLES,0,3);
    // Change the same texture before resuming the single-lane path.
    g.texParameteri(T,g.TEXTURE_MIN_FILTER,g.NEAREST);
    g.texSubImage2D(T,0,1,0,1,1,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array([128,0,0,128]));
    g.enable(g.BLEND);g.blendFunc(g.ONE,g.ONE_MINUS_SRC_ALPHA);g.scissor(3,0,1,4);
    g.drawArrays(g.TRIANGLES,0,3);
    const row=new Uint8Array(16);g.readPixels(0,1,4,1,g.RGBA,g.UNSIGNED_BYTE,row);
    const F=g.FRAMEBUFFER, src=g.getParameter(g.TEXTURE_BINDING_2D);
    function image(){
      const t=g.createTexture();g.bindTexture(T,t);
      g.texParameteri(T,g.TEXTURE_MIN_FILTER,g.NEAREST);g.texParameteri(T,g.TEXTURE_MAG_FILTER,g.NEAREST);
      g.texImage2D(T,0,g.RGBA,4,4,0,g.RGBA,g.UNSIGNED_BYTE,null);return t;
    }
    function attach(t){
      const f=g.createFramebuffer();g.bindFramebuffer(F,f);g.framebufferTexture2D(F,g.COLOR_ATTACHMENT0,T,t,0);
      if(g.checkFramebufferStatus(F)!==g.FRAMEBUFFER_COMPLETE)throw Error('framebuffer');return f;
    }
    const mid=image(),first=attach(mid),alias=attach(mid),last=attach(image());
    g.disable(g.SCISSOR_TEST);g.disable(g.BLEND);g.bindTexture(T,src);g.bindFramebuffer(F,first);
    g.drawArrays(g.TRIANGLES,0,3);
    g.bindFramebuffer(F,alias);g.enable(g.SCISSOR_TEST);g.scissor(1,1,1,2);
    g.uniform2f(delta,1,0);g.drawArrays(g.TRIANGLES,0,3);
    g.deleteFramebuffer(alias);g.bindFramebuffer(F,first);g.disable(g.SCISSOR_TEST);
    const patched=new Uint8Array(16);g.readPixels(1,0,1,4,g.RGBA,g.UNSIGNED_BYTE,patched);
    g.bindFramebuffer(F,last);g.bindTexture(T,mid);g.uniform2f(delta,0,0);
    g.texSubImage2D(T,0,2,1,1,1,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array([3,5,7,255]));
    g.drawArrays(g.TRIANGLES,0,3);
    const chain=new Uint8Array(16);g.readPixels(0,1,4,1,g.RGBA,g.UNSIGNED_BYTE,chain);
    g.bindFramebuffer(F,null);
    g.enable(g.SCISSOR_TEST);g.scissor(0,0,4,1);
    g.clearColor(64/255,32/255,0,128/255);g.clear(g.COLOR_BUFFER_BIT);
    this.savedGL=g;
    this.canvasSelection={row:Array.from(row),patched:Array.from(patched),chain:Array.from(chain),error:g.getError(),hidden:typeof globalThis.__container_host_cpu_filter==='undefined' && typeof globalThis.__container_host_encode==='undefined'};
  }).exec().catch(e=>{this.canvasSelection={error:String(e)}});
}});
"#;
    for engine in engines() {
        for kind in ["webgl", "webgl2"] {
            let mut f = Fixture::with_page(
                engine,
                false,
                PageRenderMode::Raster,
                PAGE,
                r#"<view style="width:4px;height:4px;background-color:#000000"><canvas id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/></view>"#,
            );
            f.render();
            f.call("selectCanvasNode", json!([kind]));
            let info = f.call("inspectCanvasNode", json!([]));
            assert_eq!(info["error"], 0, "{engine:?} {kind}: {info}");
            assert_eq!(info["hidden"], true);
            assert_eq!(
                info["patched"],
                json!([255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255, 255, 0, 0, 255]),
                "{engine:?} {kind}"
            );
            assert_eq!(
                info["chain"],
                json!([255, 0, 0, 255, 0, 0, 255, 255, 3, 5, 7, 255, 128, 0, 0, 128]),
                "{engine:?} {kind}"
            );
            let image = f.snapshot();
            let [r, g, b, a] = pixel(&image, 0, 3);
            assert!(
                r.abs_diff(64) <= 1 && g.abs_diff(32) <= 1 && b == 0 && a == 255,
                "{engine:?} {kind}: {:?}",
                [r, g, b, a]
            );
            // 快照可以反预乘，但不能改写下一次 readPixels 看到的颜色。
            f.call("selectCanvasNode", json!([kind]));
            assert_eq!(
                f.call("inspectCanvasNode", json!([])),
                json!({"pixel":[64,32,0,128],"error":0})
            );
            let colors: [[u8; 4]; 4] = [
                [0, 0, 255, 255],
                [255, 0, 0, 255],
                [0, 255, 0, 255],
                [128, 127, 0, 255],
            ];
            assert_eq!(info["row"], json!(colors.concat()), "{engine:?} {kind}");
            for (x, expected) in colors.into_iter().enumerate() {
                assert_eq!(pixel(&image, x, 1), expected, "{engine:?} {kind}");
            }
        }
    }
}

const INDEXED_WEBGL2_PAGE: &str = r#"
Page({selectCanvasNode(stencil){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const g=node.getContext('webgl2',{stencil:!!stencil}),p=g.createProgram();
    const vs=`#version 300 es
      in vec2 pos;layout(location=4) in highp vec3 normal;in float shift;
      uniform mat4 projection;out vec3 n;out float instance;
      void main(){
        gl_Position=projection*vec4(pos.x+shift,pos.y,0.0,1.0);
        n=normal;
        instance=float(gl_InstanceID);
      }`;
    const fs=`#version 300 es
      precision highp float;
      in vec3 n;in float instance;uniform vec4 tint;out vec4 color;
      void main(){
        float light=max(dot(normalize(n),vec3(0.0,0.0,1.0)),0.0);
        color=vec4(tint.r*light,tint.g*instance*light,tint.b,tint.a);
      }`;
    for(const [kind,source] of [[g.VERTEX_SHADER,vs],[g.FRAGMENT_SHADER,fs]]){
      const s=g.createShader(kind);g.shaderSource(s,source);g.compileShader(s);
      if(!g.getShaderParameter(s,g.COMPILE_STATUS))throw Error(g.getShaderInfoLog(s));
      g.attachShader(p,s);
    }
    g.bindAttribLocation(p,2,'pos');g.bindAttribLocation(p,3,'shift');
    g.linkProgram(p);
    if(!g.getProgramParameter(p,g.LINK_STATUS))throw Error(g.getProgramInfoLog(p));
    g.useProgram(p);
    const vao=g.createVertexArray(),indices=g.createBuffer();
    g.bindVertexArray(vao);
    g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
    g.bufferData(g.ARRAY_BUFFER,new Float32Array([
      -1,-1,0,0,2, 0,-1,0,0,2, 0,1,0,0,2, -1,1,0,0,2
    ]),g.STATIC_DRAW);
    g.vertexAttribPointer(2,2,g.FLOAT,false,20,0);g.enableVertexAttribArray(2);
    g.vertexAttribPointer(4,3,g.FLOAT,false,20,8);g.enableVertexAttribArray(4);
    g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
    g.bufferData(g.ARRAY_BUFFER,new Float32Array([0,1]),g.STATIC_DRAW);
    g.vertexAttribPointer(3,1,g.FLOAT,false,0,0);g.enableVertexAttribArray(3);
    g.vertexAttribDivisor(3,1);
    g.bindBuffer(g.ELEMENT_ARRAY_BUFFER,indices);
    g.bufferData(g.ELEMENT_ARRAY_BUFFER,new Uint16Array([0,1,2,0,2,3]),g.STATIC_DRAW);
    g.bindVertexArray(null);g.bindBuffer(g.ARRAY_BUFFER,null);
    const unbound=g.getParameter(g.ELEMENT_ARRAY_BUFFER_BINDING)===null;
    g.bindVertexArray(vao);
    const restored=unbound && g.getParameter(g.VERTEX_ARRAY_BINDING)===vao &&
      g.getParameter(g.ELEMENT_ARRAY_BUFFER_BINDING)===indices && g.getParameter(g.ARRAY_BUFFER_BINDING)===null &&
      g.getVertexAttrib(3,g.VERTEX_ATTRIB_ARRAY_DIVISOR)===1;
    g.viewport(0,0,4,4);g.enable(g.DEPTH_TEST);g.depthFunc(g.LESS);
    g.clearColor(0,0,1,1);g.clearDepth(1);g.clear(g.COLOR_BUFFER_BIT|g.DEPTH_BUFFER_BIT);
    const m=g.getUniformLocation(p,'projection'),c=g.getUniformLocation(p,'tint');
    function depth(z){g.uniformMatrix4fv(m,false,new Float32Array([1,0,0,0,0,1,0,0,0,0,1,0,0,0,z,1]));}
    depth(-0.5);g.uniform4f(c,1,0,0,1);g.drawElements(g.TRIANGLES,6,g.UNSIGNED_SHORT,0);
    g.bufferData(g.ELEMENT_ARRAY_BUFFER,new Uint32Array([65536,0,1,2,0,2,3]),g.STATIC_DRAW);
    depth(0);g.uniform4fv(c,new Float32Array([0,1,0,1]));
    g.drawElementsInstanced(g.TRIANGLES,6,g.UNSIGNED_INT,4,2);
    depth(0.5);g.uniform4f(c,0,0,1,1);g.drawElements(g.TRIANGLES,6,g.UNSIGNED_INT,4);
    const px=new Uint8Array(4);g.readPixels(3,1,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
    const error=g.getError();
    g.drawElements(g.TRIANGLES,3,g.UNSIGNED_INT,0);const overrun=g.getError();
    g.drawElements(g.TRIANGLES,3,g.UNSIGNED_INT,2);const alignment=g.getError();
    g.drawElementsInstanced(g.TRIANGLES,6,g.UNSIGNED_INT,4,3);const instances=g.getError();
    g.texImage3D();const unsupported=g.getError();
    const bad=g.createShader(g.FRAGMENT_SHADER);
    g.shaderSource(bad,'#version 300 es\nout vec4 a;out vec4 b;void main(){a=vec4(1.0);b=a;}');
    g.compileShader(bad);
    g.deleteVertexArray(vao);
    this.canvasSelection={driver:g.getParameter(g.RENDERER),version:g.getParameter(g.VERSION),
      restored,error,overrun,alignment,instances,unsupported,pixel:Array.from(px),
      rejected:!g.getShaderParameter(bad,g.COMPILE_STATUS),
      deleted:!g.isVertexArray(vao) && g.getParameter(g.VERTEX_ARRAY_BINDING)===null};
  }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
}});
"#;

fn check_indexed_webgl2(engine: EngineKind, fixture: &mut Fixture, info: &Value) {
    assert_eq!(info["error"], 0, "{engine:?}: {info}");
    assert_eq!(info["restored"], true);
    assert_eq!(info["deleted"], true);
    assert_eq!(info["rejected"], true);
    for name in ["overrun", "alignment", "instances", "unsupported"] {
        assert_eq!(info[name], 1282, "{engine:?}: {name} {info}");
    }
    assert_eq!(info["pixel"], json!([0, 255, 0, 255]));
    let shot = fixture.snapshot();
    assert_eq!(pixel(&shot, 0, 1), [255, 0, 0, 255], "{engine:?}");
    assert_eq!(pixel(&shot, 3, 1), [0, 255, 0, 255], "{engine:?}");
}

#[test]
fn webgl2_indexed_mesh_on_owned_webgl_node() {
    let native = cfg!(all(target_os = "macos", feature = "native-webgl"))
        && std::env::var("WEAPP_CONTAINER_WEBGL_GPU").as_deref() == Ok("1");
    for engine in engines() {
        let mut f = Fixture::with_page(
            engine,
            false,
            PageRenderMode::Raster,
            INDEXED_WEBGL2_PAGE,
            r#"<canvas id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/>"#,
        );
        f.render();
        // Requesting stencil must not switch an opted-in native context to software.
        f.call("selectCanvasNode", json!([native]));
        let info = f.call("inspectCanvasNode", json!([]));
        let driver = info["driver"].as_str().expect("WebGL renderer");
        assert!(!driver.is_empty(), "{engine:?}: {info}");
        assert_eq!(driver != "software-canvas", native, "{engine:?}: {info}");
        check_indexed_webgl2(engine, &mut f, &info);
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl2_indexed_mesh_on_owned_webgl_node() {
    for_each_hardware_webgl_page(INDEXED_WEBGL2_PAGE, |engine, fixture, info| {
        assert_eq!(info["version"], "WebGL 2.0 (weapp-container native)");
        check_indexed_webgl2(engine, fixture, info);
    });
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_stencil_alpha_mask_survives_msaa_resize() {
    const PAGE: &str = r#"
Page({selectCanvasNode(){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const g=node.getContext('webgl',{stencil:true,antialias:true,depth:false});
    const p=g.createProgram();
    for(const [kind,source] of [
      [g.VERTEX_SHADER,'attribute vec2 a;varying mediump vec2 uv;void main(){gl_Position=vec4(a,0.,1.);uv=a*0.5+0.5;}'],
      [g.FRAGMENT_SHADER,`precision mediump float;varying mediump vec2 uv;uniform sampler2D image;
        void main(){vec4 c=texture2D(image,uv);if(c.a<0.5) discard;gl_FragColor=c;}`]
    ]){
      const s=g.createShader(kind);g.shaderSource(s,source);g.compileShader(s);
      if(!g.getShaderParameter(s,g.COMPILE_STATUS))throw Error(g.getShaderInfoLog(s));
      g.attachShader(p,s);
    }
    g.linkProgram(p);g.useProgram(p);
    const a=g.getAttribLocation(p,'a');g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
    g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);
    g.enableVertexAttribArray(a);g.vertexAttribPointer(a,2,g.FLOAT,false,0,0);
    g.bindTexture(g.TEXTURE_2D,g.createTexture());
    g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MIN_FILTER,g.NEAREST);
    g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MAG_FILTER,g.NEAREST);
    function draw(data){
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,data.length/4,1,0,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array(data));
      g.drawArrays(g.TRIANGLES,0,3);
    }
    function read(x,y){
      const px=new Uint8Array(4);g.readPixels(x,y,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
      return Array.from(px);
    }
    function render(n){
      node.width=n;node.height=n;g.viewport(0,0,n,n);
      g.stencilMask(255);g.clearStencil(0);g.clearColor(0,0,1,1);
      g.clear(g.COLOR_BUFFER_BIT|g.STENCIL_BUFFER_BIT);
      g.enable(g.STENCIL_TEST);g.colorMask(false,false,false,false);
      g.stencilFunc(g.ALWAYS,0xa5,255);g.stencilOp(g.KEEP,g.KEEP,g.REPLACE);
      draw([255,255,255,255, 0,0,0,0]);
      // Only the opaque left half has high bits; replace just the bottom low bits.
      g.enable(g.SCISSOR_TEST);g.scissor(0,0,n,n/2);
      g.stencilMask(15);g.clearStencil(3);g.clear(g.STENCIL_BUFFER_BIT);
      g.disable(g.SCISSOR_TEST);g.colorMask(true,true,true,true);
      g.stencilFunc(g.EQUAL,0xa3,255);g.stencilOp(g.KEEP,g.KEEP,g.KEEP);
      draw([255,0,0,255]);
      return [read(0,0),read(n-1,0),read(0,n-1)];
    }
    const frames=[render(4),render(8),render(4)];
    this.canvasSelection={driver:g.getParameter(g.RENDERER),frames,stencil:g.getContextAttributes().stencil,
      bits:g.getParameter(g.STENCIL_BITS),samples:g.getParameter(g.SAMPLES),error:g.getError()};
  }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
}});
"#;
    for_each_hardware_webgl_page(PAGE, |engine, fixture, info| {
        assert_eq!(info["error"], 0, "{engine:?}: {info}");
        assert_eq!(info["stencil"], true);
        assert_eq!(info["bits"], 8);
        assert!(info["samples"].as_u64().is_some_and(|n| n > 0), "{info}");
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let expected = [[red, blue, blue]; 3];
        assert_eq!(info["frames"], json!(expected), "{engine:?}");
        let shot = fixture.snapshot();
        assert_eq!(pixel(&shot, 0, 3), red);
        assert_eq!(pixel(&shot, 3, 3), blue);
        assert_eq!(pixel(&shot, 0, 0), blue);
    });
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_stencil_renderbuffers_are_target_local() {
    const PAGE: &str = r#"
Page({selectCanvasNode(){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const version='VERSION',g=node.getContext(version,{stencil:false,depth:false,antialias:false});
    const p=g.createProgram();
    for(const [kind,source] of [
      [g.VERTEX_SHADER,'attribute vec2 a;varying mediump vec2 uv;void main(){gl_Position=vec4(a,0.,1.);uv=a*0.5+0.5;}'],
      [g.FRAGMENT_SHADER,'precision mediump float;varying mediump vec2 uv;uniform sampler2D image;void main(){gl_FragColor=texture2D(image,uv);}']
    ]){
      const s=g.createShader(kind);g.shaderSource(s,source);g.compileShader(s);
      if(!g.getShaderParameter(s,g.COMPILE_STATUS))throw Error(g.getShaderInfoLog(s));
      g.attachShader(p,s);
    }
    g.linkProgram(p);g.useProgram(p);
    const a=g.getAttribLocation(p,'a');g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
    g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);
    g.enableVertexAttribArray(a);g.vertexAttribPointer(a,2,g.FLOAT,false,0,0);
    function texture(n,data){
      const t=g.createTexture();g.bindTexture(g.TEXTURE_2D,t);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MIN_FILTER,g.NEAREST);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MAG_FILTER,g.NEAREST);
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,n,n,0,g.RGBA,g.UNSIGNED_BYTE,data);
      return t;
    }
    function attach(slot,format){
      const rb=g.createRenderbuffer();g.bindRenderbuffer(g.RENDERBUFFER,rb);
      g.renderbufferStorage(g.RENDERBUFFER,format,4,4);
      g.framebufferRenderbuffer(g.FRAMEBUFFER,slot,g.RENDERBUFFER,rb);
      if(g.checkFramebufferStatus(g.FRAMEBUFFER)!==g.FRAMEBUFFER_COMPLETE)throw Error('incomplete '+format);
    }
    function draw(t){g.bindTexture(g.TEXTURE_2D,t);g.drawArrays(g.TRIANGLES,0,3);}
    function read(x,y){
      const px=new Uint8Array(4);g.readPixels(x,y,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
      return Array.from(px);
    }
    const bits=()=>[g.getParameter(g.DEPTH_BITS),g.getParameter(g.STENCIL_BITS)];
    const red=texture(1,new Uint8Array([255,0,0,255])),green=texture(1,new Uint8Array([0,255,0,255]));
    const color=texture(4,null);
    g.bindFramebuffer(g.FRAMEBUFFER,g.createFramebuffer());
    g.framebufferTexture2D(g.FRAMEBUFFER,g.COLOR_ATTACHMENT0,g.TEXTURE_2D,color,0);
    attach(g.DEPTH_STENCIL_ATTACHMENT,version==='webgl2'?g.DEPTH24_STENCIL8:g.DEPTH_STENCIL);
    const packed=bits();
    g.clearColor(0,0,1,1);g.clearDepth(0);g.clearStencil(5);
    g.clear(g.COLOR_BUFFER_BIT|g.DEPTH_BUFFER_BIT|g.STENCIL_BUFFER_BIT);
    g.enable(g.SCISSOR_TEST);g.scissor(0,0,2,4);
    if(version==='webgl2')g.clearBufferfi(g.DEPTH_STENCIL,0,1,6);
    else {g.clearDepth(1);g.clearStencil(6);g.clear(g.DEPTH_BUFFER_BIT|g.STENCIL_BUFFER_BIT);}
    g.disable(g.SCISSOR_TEST);g.enable(g.DEPTH_TEST);g.enable(g.STENCIL_TEST);
    // Red fails stencil on the left and depth on the right; green passes only on the left.
    g.stencilFunc(g.EQUAL,5,255);draw(red);
    g.stencilFunc(g.EQUAL,6,255);draw(green);
    const filtered=[read(0,0),read(3,0)];
    g.framebufferRenderbuffer(g.FRAMEBUFFER,g.DEPTH_STENCIL_ATTACHMENT,g.RENDERBUFFER,null);
    attach(g.STENCIL_ATTACHMENT,g.STENCIL_INDEX8);
    const stencilOnly=bits();
    g.clearStencil(0);g.clear(g.STENCIL_BUFFER_BIT);
    g.enable(g.SCISSOR_TEST);g.scissor(0,0,4,2);g.clearStencil(1);g.clear(g.STENCIL_BUFFER_BIT);
    g.disable(g.SCISSOR_TEST);g.depthFunc(g.NEVER);g.stencilFunc(g.EQUAL,1,255);draw(red);
    g.bindFramebuffer(g.FRAMEBUFFER,null);
    // Neither test can block a draw on the unadorned default buffer.
    g.stencilFunc(g.NEVER,0,255);draw(color);
    const visible=[read(0,3),read(3,3),read(3,0)];
    this.canvasSelection={driver:g.getParameter(g.RENDERER),packed,stencilOnly,canvas:bits(),
      filtered,visible,error:g.getError()};
  }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
}});
"#;
    for version in ["webgl", "webgl2"] {
        for_each_hardware_webgl_page(&PAGE.replace("VERSION", version), |engine, fixture, info| {
            assert_eq!(info["error"], 0, "{version} {engine:?}: {info}");
            assert_eq!(info["packed"], json!([24, 8]));
            assert_eq!(info["stencilOnly"], json!([0, 8]));
            assert_eq!(info["canvas"], json!([0, 0]));
            let green = [0, 255, 0, 255];
            let blue = [0, 0, 255, 255];
            let red = [255, 0, 0, 255];
            assert_eq!(
                info["filtered"],
                json!([green, blue]),
                "{version} {engine:?}"
            );
            assert_eq!(
                info["visible"],
                json!([green, blue, red]),
                "{version} {engine:?}"
            );
            let shot = fixture.snapshot();
            assert_eq!(pixel(&shot, 0, 0), green);
            assert_eq!(pixel(&shot, 3, 0), blue);
            assert_eq!(pixel(&shot, 3, 3), red);
        });
    }
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_point_coords_and_nested_filter_kernel() {
    let page = r#"
Page({selectCanvasNode(){
  wx.createSelectorQuery().select('#gpu').node(({node})=>{
    const g=node.getContext('webgl'),p=g.createProgram();
    const vs='attribute vec2 a;void main(){gl_Position=vec4(a,0.,1.);gl_PointSize=4.;}';
    const fs=`precision highp float;
      void main(){
#ifdef GL_FRAGMENT_PRECISION_HIGH
        float sum=0.;
        for(int j=-1;j<=1;++j){for(int i=-1;i<=1;++i){sum+=1.;}}
        gl_FragColor=vec4(gl_PointCoord.x,sum/9.,0.,1.);
#else
        gl_FragColor=vec4(0.);
#endif
      }`;
    for(const [type,source] of [[g.VERTEX_SHADER,vs],[g.FRAGMENT_SHADER,fs]]){
      const s=g.createShader(type);g.shaderSource(s,source);g.compileShader(s);
      if(!g.getShaderParameter(s,g.COMPILE_STATUS))throw Error(g.getShaderInfoLog(s));g.attachShader(p,s);
    }
    g.linkProgram(p);g.useProgram(p);
    const a=g.getAttribLocation(p,'a');g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
    g.bufferData(g.ARRAY_BUFFER,new Float32Array([0,0]),g.STATIC_DRAW);
    g.enableVertexAttribArray(a);g.vertexAttribPointer(a,2,g.FLOAT,false,0,0);g.drawArrays(g.POINTS,0,1);
    this.canvasSelection={driver:g.getParameter(g.RENDERER),error:g.getError()};
  }).exec();
}});
"#;
    for_each_hardware_webgl_page(page, |engine, fixture, info| {
        assert_eq!(info["error"], 0, "{engine:?}: {info}");
        let shot = fixture.snapshot();
        let left = pixel(&shot, 0, 1);
        let right = pixel(&shot, 3, 1);
        assert_eq!(left[1], 255);
        assert_eq!(right[1], 255);
        assert!(left[0] < 64 && right[0] > 192, "{left:?} {right:?}");
    });
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_framebuffer_passes_patch_and_page_resize() {
    const FBO_PAGE: &str = r#"
Page({
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const g=node.getContext('webgl',{depth:false});
      const px=new Uint8Array(4);
      function read(x,y){
        g.readPixels(x,y,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
        return Array.from(px);
      }
      function texture(w,h,data){
        const tex=g.createTexture();
        g.bindTexture(g.TEXTURE_2D,tex);
        g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MIN_FILTER,g.NEAREST);
        g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MAG_FILTER,g.NEAREST);
        g.texParameteri(g.TEXTURE_2D,g.TEXTURE_WRAP_S,g.CLAMP_TO_EDGE);
        g.texParameteri(g.TEXTURE_2D,g.TEXTURE_WRAP_T,g.CLAMP_TO_EDGE);
        g.texImage2D(g.TEXTURE_2D,0,g.RGBA,w,h,0,g.RGBA,g.UNSIGNED_BYTE,data);
        return tex;
      }
      function target(){
        const fb=g.createFramebuffer(), color=texture(5,3,null);
        g.bindFramebuffer(g.FRAMEBUFFER,fb);
        g.framebufferTexture2D(g.FRAMEBUFFER,g.COLOR_ATTACHMENT0,g.TEXTURE_2D,color,0);
        return {fb,color};
      }
      const p=g.createProgram();
      for(const [kind,src] of [
        [g.VERTEX_SHADER,'attribute vec2 a; varying mediump vec2 uv; void main(){gl_Position=vec4(a,0.0,1.0);uv=a*0.5+0.5;}'],
        [g.FRAGMENT_SHADER,'precision mediump float; varying mediump vec2 uv; uniform sampler2D image; void main(){gl_FragColor=texture2D(image,uv).gbra;}']
      ]){
        const s=g.createShader(kind);g.shaderSource(s,src);g.compileShader(s);g.attachShader(p,s);g.deleteShader(s);
      }
      g.linkProgram(p);g.useProgram(p);
      const loc=g.getAttribLocation(p,'a');
      g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
      g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);
      g.vertexAttribPointer(loc,2,g.FLOAT,false,0,0);g.enableVertexAttribArray(loc);
      const draw=()=>g.drawArrays(g.TRIANGLES,0,3);

      g.clearColor(1,1,0,1);g.clear(g.COLOR_BUFFER_BIT);
      const a=target(), depth=g.createRenderbuffer();
      g.bindRenderbuffer(g.RENDERBUFFER,depth);
      g.renderbufferStorage(g.RENDERBUFFER,g.DEPTH_COMPONENT16,5,3);
      g.framebufferRenderbuffer(g.FRAMEBUFFER,g.DEPTH_ATTACHMENT,g.RENDERBUFFER,depth);
      g.viewport(0,0,5,3);
      g.enable(g.DEPTH_TEST);
      texture(1,1,new Uint8Array([255,0,0,255]));
      g.clearColor(0,0,0,1);g.clearDepth(0);g.clear(g.COLOR_BUFFER_BIT|g.DEPTH_BUFFER_BIT);
      draw();
      const blocked=read(4,2);
      g.clearDepth(1);g.clear(g.DEPTH_BUFFER_BIT);
      draw();
      g.disable(g.DEPTH_TEST);

      // Two channel rotations: red seed -> blue in A -> green in B. Do not
      // read A back to the CPU before sampling it or patching a single texel.
      const b=target();
      g.bindTexture(g.TEXTURE_2D,a.color);
      draw();
      const before=read(1,0);
      g.texSubImage2D(g.TEXTURE_2D,0,1,0,1,1,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array([0,255,0,255]));
      draw();
      const patched=read(1,0), neighbor=read(1,1), far=read(4,2);
      const span=new Uint8Array(17);span[16]=123;
      g.readPixels(1,0,2,2,g.RGBA,g.UNSIGNED_BYTE,span);
      g.bindTexture(g.TEXTURE_2D,b.color);
      const error=g.getError();
      draw();
      const feedback=g.getError();
      g.bindTexture(g.TEXTURE_2D,a.color);
      g.framebufferTexture2D(g.FRAMEBUFFER,g.COLOR_ATTACHMENT0,g.TEXTURE_2D,null,0);
      draw();
      const incomplete=g.getError();
      g.framebufferTexture2D(g.FRAMEBUFFER,g.COLOR_ATTACHMENT0,g.TEXTURE_2D,b.color,0);
      this.canvasSelection={driver:g.getParameter(g.RENDERER),blocked,before,patched,neighbor,far,span:Array.from(span),error,feedback,incomplete};

      // Keep B bound across page publication, an offscreen-only turn and resize.
      this.paintOneBackingCell=()=>{
        draw();
        g.enable(g.SCISSOR_TEST);g.scissor(4,2,1,1);
        g.clearColor(0,0,1,1);g.clear(g.COLOR_BUFFER_BIT);
        g.disable(g.SCISSOR_TEST);
        return {corner:read(4,2),error:g.getError()};
      };
      this.resizeAndClear=()=>{
        node.width=6;node.height=2;
        const size=[g.drawingBufferWidth,g.drawingBufferHeight];
        const bound=g.getParameter(g.FRAMEBUFFER_BINDING)===b.fb;
        return {size,bound,patched:read(1,0),corner:read(4,2),error:g.getError()};
      };
    }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
  }
});
"#;
    for_each_hardware_webgl_page(FBO_PAGE, |engine, f, info| {
        assert_eq!(info["error"], 0, "{engine:?}: {info}");
        assert_eq!(info["blocked"], json!([0, 0, 0, 255]), "{engine:?}");
        assert_eq!(info["before"], json!([0, 255, 0, 255]), "{engine:?}");
        assert_eq!(info["patched"], json!([255, 0, 0, 255]), "{engine:?}");
        assert_eq!(info["neighbor"], info["before"], "{engine:?}");
        assert_eq!(info["far"], info["before"], "{engine:?}");
        assert_eq!(
            info["span"],
            json!([255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 123]),
            "{engine:?}"
        );
        assert_eq!(info["feedback"], 1282, "{engine:?}");
        assert_eq!(info["incomplete"], 1286, "{engine:?}");
        let page = f.snapshot();
        assert_eq!(pixel(&page, 1, 1), [255, 255, 0, 255], "{engine:?}");
        let revision = f.session.render_revision();
        assert_eq!(
            f.call("paintOneBackingCell", json!([])),
            json!({"corner":[0,0,255,255],"error":0}),
            "{engine:?}"
        );
        assert_eq!(f.session.render_revision(), revision, "{engine:?}");
        assert_eq!(f.snapshot(), page, "{engine:?}");
        assert_eq!(
            f.call("resizeAndClear", json!([])),
            json!({"size":[6,2],"bound":true,"patched":[255,0,0,255],"corner":[0,0,255,255],"error":0}),
            "{engine:?}"
        );
        // 本页只有画布，没有其他用例里的白色父节点。resize 清空的是默认颜色附件。
        assert_eq!(pixel(&f.snapshot(), 1, 1), [0; 4], "{engine:?}");
    });
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl2_framebuffer_read_draw_and_pixel_layout_are_independent() {
    const PAGE: &str = r#"
Page({
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const g=node.getContext('webgl2');
      function color(r,b){
        const fb=g.createFramebuffer(), texture=g.createTexture();
        g.bindTexture(g.TEXTURE_2D,texture);
        g.texImage2D(g.TEXTURE_2D,0,g.RGBA,3,2,0,g.RGBA,g.UNSIGNED_BYTE,null);
        g.bindFramebuffer(g.FRAMEBUFFER,fb);
        g.framebufferTexture2D(g.FRAMEBUFFER,g.COLOR_ATTACHMENT0,g.TEXTURE_2D,texture,0);
        g.clearColor(r,0,b,1);g.clear(g.COLOR_BUFFER_BIT);
        return {fb,texture};
      }
      const a=color(1,0), b=color(0,1);
      const samples=g.getParameter(g.SAMPLES), buffers=g.getParameter(g.SAMPLE_BUFFERS);
      g.bindFramebuffer(g.READ_FRAMEBUFFER,a.fb);
      const separate=g.getParameter(g.READ_FRAMEBUFFER_BINDING)===a.fb &&
        g.getParameter(g.DRAW_FRAMEBUFFER_BINDING)===b.fb && g.getParameter(g.FRAMEBUFFER_BINDING)===b.fb;
      const attached=g.getFramebufferAttachmentParameter(g.READ_FRAMEBUFFER,g.COLOR_ATTACHMENT0,g.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME)===a.texture;
      g.clearColor(0,1,0,1);g.clear(g.COLOR_BUFFER_BIT);
      const dst=new Uint8Array(14).fill(19);
      g.pixelStorei(g.PACK_ALIGNMENT,8);
      g.readPixels(1,0,1,2,g.RGBA,g.UNSIGNED_BYTE,dst,1);
      const red=Array.from(dst);
      g.deleteFramebuffer(a.fb);
      const unbound=g.getParameter(g.READ_FRAMEBUFFER_BINDING)===null && g.getParameter(g.DRAW_FRAMEBUFFER_BINDING)===b.fb;
      g.bindFramebuffer(g.READ_FRAMEBUFFER,b.fb);
      g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,dst);
      const green=Array.from(dst.slice(0,4));
      g.deleteTexture(b.texture);
      const missing=g.checkFramebufferStatus(g.READ_FRAMEBUFFER)===g.FRAMEBUFFER_INCOMPLETE_MISSING_ATTACHMENT;
      this.canvasSelection={driver:g.getParameter(g.RENDERER),error:g.getError(),separate,attached,unbound,red,green,missing,samples,buffers};
    }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
  }
});
"#;
    for_each_hardware_webgl_page(PAGE, |engine, _, info| {
        assert_eq!(info["error"], 0, "{engine:?}: {info}");
        assert_eq!(info["samples"], 0);
        assert_eq!(info["buffers"], 0);
        for key in ["separate", "attached", "unbound", "missing"] {
            assert_eq!(info[key], true, "{engine:?}: {info}");
        }
        assert_eq!(info["red"], json!([19, 255, 0, 0, 255, 19, 19, 19, 19, 255, 0, 0, 255, 19]));
        assert_eq!(info["green"], json!([0, 255, 0, 255]));
    });
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_framebuffer_attachments_and_deletion() {
    const FBO_PAGE: &str = r#"
Page({
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const g=node.getContext('webgl'), px=new Uint8Array(4);
      const fb=g.createFramebuffer(), color=g.createTexture(), depth=g.createRenderbuffer();
      const status=()=>g.checkFramebufferStatus(g.FRAMEBUFFER);
      const attachment=(slot,name)=>g.getFramebufferAttachmentParameter(g.FRAMEBUFFER,slot,name);
      g.clearColor(0,0,1,1);g.clear(g.COLOR_BUFFER_BIT);
      g.bindFramebuffer(g.FRAMEBUFFER,fb);
      const missing=status();
      g.clear(g.COLOR_BUFFER_BIT);
      const clearError=g.getError();
      g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
      const readError=g.getError();

      g.bindTexture(g.TEXTURE_2D,color);
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,3,2,0,g.RGBA,g.UNSIGNED_BYTE,null);
      g.framebufferTexture2D(g.FRAMEBUFFER,g.COLOR_ATTACHMENT0,g.TEXTURE_2D,color,0);
      g.bindRenderbuffer(g.RENDERBUFFER,depth);
      g.renderbufferStorage(g.RENDERBUFFER,g.DEPTH_COMPONENT16,3,3);
      g.framebufferRenderbuffer(g.FRAMEBUFFER,g.DEPTH_ATTACHMENT,g.RENDERBUFFER,depth);
      const mismatch=status();
      g.clear(g.DEPTH_BUFFER_BIT);
      const depthError=g.getError();
      g.renderbufferStorage(g.RENDERBUFFER,g.DEPTH_COMPONENT16,3,2);
      const attached={
        status:status(),bound:g.getParameter(g.FRAMEBUFFER_BINDING)===fb,
        color:attachment(g.COLOR_ATTACHMENT0,g.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME)===color,
        texture:attachment(g.COLOR_ATTACHMENT0,g.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE)===g.TEXTURE,
        level:attachment(g.COLOR_ATTACHMENT0,g.FRAMEBUFFER_ATTACHMENT_TEXTURE_LEVEL),
        depth:attachment(g.DEPTH_ATTACHMENT,g.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME)===depth,
        renderbuffer:attachment(g.DEPTH_ATTACHMENT,g.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE)===g.RENDERBUFFER,
        bits:g.getParameter(g.DEPTH_BITS)
      };
      g.clearColor(1,0,0,1);g.clear(g.COLOR_BUFFER_BIT|g.DEPTH_BUFFER_BIT);
      g.deleteRenderbuffer(depth);
      const colorOnly=status(), depthType=attachment(g.DEPTH_ATTACHMENT,g.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE);
      // 同一张 GPU 纹理挂到另一帧缓冲时不能重新上传最初的空图。
      const alias=g.createFramebuffer();g.bindFramebuffer(g.FRAMEBUFFER,alias);
      g.framebufferTexture2D(g.FRAMEBUFFER,g.COLOR_ATTACHMENT0,g.TEXTURE_2D,color,0);
      g.readPixels(2,1,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
      const retained=Array.from(px);
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,2,1,0,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array([0,0,0,0,0,255,0,255]));
      g.readPixels(1,0,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
      const replaced=Array.from(px);
      g.bindFramebuffer(g.FRAMEBUFFER,fb);
      g.readPixels(1,0,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
      const shared=Array.from(px);
      g.deleteFramebuffer(alias);
      g.deleteTexture(color);
      const empty=status();
      g.deleteFramebuffer(fb);
      const deleted={
        alive:g.isFramebuffer(fb)||g.isTexture(color)||g.isRenderbuffer(depth),
        unbound:g.getParameter(g.FRAMEBUFFER_BINDING)===null,status:status()
      };
      g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,px);
      const error=g.getError();
      g.bindFramebuffer(g.FRAMEBUFFER,fb);
      this.canvasSelection={driver:g.getParameter(g.RENDERER),missing,clearError,readError,mismatch,depthError,
        attached,colorOnly,depthType,retained,replaced,shared,empty,deleted,page:Array.from(px),error,rebind:g.getError()};
    }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
  }
});
"#;
    for_each_hardware_webgl_page(FBO_PAGE, |engine, f, info| {
        assert_eq!(info["missing"], 0x8cd7, "{engine:?}");
        assert_eq!(info["clearError"], 1286, "{engine:?}");
        assert_eq!(info["readError"], 1286, "{engine:?}");
        assert_eq!(info["mismatch"], 0x8cd9, "{engine:?}");
        assert_eq!(info["depthError"], 1286, "{engine:?}");
        assert_eq!(
            info["attached"],
            json!({"status":0x8cd5,"bound":true,"color":true,"texture":true,
                "level":0,"depth":true,"renderbuffer":true,"bits":16}),
            "{engine:?}"
        );
        assert_eq!(info["colorOnly"], 0x8cd5, "{engine:?}");
        assert_eq!(info["depthType"], 0, "{engine:?}");
        assert_eq!(info["retained"], json!([255, 0, 0, 255]), "{engine:?}");
        assert_eq!(info["replaced"], json!([0, 255, 0, 255]), "{engine:?}");
        assert_eq!(info["shared"], info["replaced"], "{engine:?}");
        assert_eq!(info["empty"], info["missing"], "{engine:?}");
        assert_eq!(
            info["deleted"],
            json!({"alive":false,"unbound":true,"status":0x8cd5}),
            "{engine:?}"
        );
        assert_eq!(info["error"], 0, "{engine:?}: {info}");
        assert_eq!(info["rebind"], 1282, "{engine:?}");
        assert_eq!(info["page"], json!([0, 0, 255, 255]), "{engine:?}");
        assert_eq!(pixel(&f.snapshot(), 0, 3), [0, 0, 255, 255], "{engine:?}");
    });
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_samplers_above_seven_and_limit() {
    const PAGE: &str = r#"
Page({
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      let g;
      Object.defineProperty(Array.prototype,'8',{configurable:true,set(){throw Error('unexpected array setter');}});
      try{g=node.getContext('webgl',{depth:false});}finally{delete Array.prototype[8];}
      const units=g.getParameter(g.MAX_TEXTURE_IMAGE_UNITS);
      const combined=g.getParameter(g.MAX_COMBINED_TEXTURE_IMAGE_UNITS);
      const p=g.createProgram();
      function shader(type,src){const s=g.createShader(type);g.shaderSource(s,src);g.compileShader(s);g.attachShader(p,s);}
      const declarations='uniform sampler2D s['+units+'];', terms=[], samplers=[];
      for(let i=0;i<units;i++){
        samplers.push(i);terms.push('texture2D(s['+i+'],vec2(.5))');
      }
      shader(g.VERTEX_SHADER,'attribute vec2 a;void main(){gl_Position=vec4(a,0.,1.);}');
      shader(g.FRAGMENT_SHADER,'precision mediump float;'+declarations+'void main(){gl_FragColor=('+terms.join('+')+')/'+units+'.;}');
      g.linkProgram(p);g.useProgram(p);
      g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());
      g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);
      const a=g.getAttribLocation(p,'a');g.vertexAttribPointer(a,2,g.FLOAT,false,0,0);g.enableVertexAttribArray(a);
      for(let i=0;i<units;i++){
        g.activeTexture(g['TEXTURE'+i]);g.bindTexture(g.TEXTURE_2D,g.createTexture());
        g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MIN_FILTER,g.NEAREST);
        const bytes=i<8?[255,0,0,255]:[0,0,255,255];
        g.texImage2D(g.TEXTURE_2D,0,g.RGBA,1,1,0,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array(bytes));
      }
      g.uniform1iv(g.getUniformLocation(p,'s[0]'),new Int32Array(samplers));
      const last=g.getUniformLocation(p,'s['+(units-1)+']');
      g.uniform1i(last,units-1);
      g.drawArrays(g.TRIANGLES,0,3);
      const bytes=new Uint8Array(4);g.readPixels(1,1,1,1,g.RGBA,g.UNSIGNED_BYTE,bytes);
      const err=g.getError();
      g.activeTexture(g.TEXTURE0+combined);const badActive=g.getError();
      g.uniform1iv(g.getUniformLocation(p,'s[0]'),[1,units]);const badSampler=g.getError();
      g.uniform2i(g.getUniformLocation(p,'s[0]'),1,0);const wrongWidth=g.getError();
      g.uniform4iv(g.getUniformLocation(p,'s[0]'),[1,0,2,3]);const wrongVector=g.getError();
      this.canvasSelection={driver:g.getParameter(g.RENDERER),units,combined,err,badActive,badSampler,wrongWidth,wrongVector,first:g.getUniform(p,g.getUniformLocation(p,'s')),last:g.getUniform(p,last),rgba:Array.from(bytes)};
    }).exec();
  },
  inspectCanvasNode(){return this.canvasSelection;}
});"#;
    for_each_hardware_webgl_page(PAGE, |engine, _, info| {
        assert_eq!(info["units"], 16, "{engine:?}: {info}");
        assert_eq!(info["combined"], 16);
        assert_eq!(info["err"], 0);
        assert_eq!(info["badActive"], 0x0500);
        assert_eq!(info["badSampler"], 0x0501);
        assert_eq!(info["wrongWidth"], 0x0502);
        assert_eq!(info["wrongVector"], 0x0502);
        assert_eq!(info["first"], 0);
        assert_eq!(info["last"], 15);
        for i in [0, 2] {
            assert!(
                (127..=128).contains(&info["rgba"][i].as_u64().unwrap()),
                "{engine:?}: {info}"
            );
        }
        assert_eq!(info["rgba"][1], 0);
        assert_eq!(info["rgba"][3], 255);
    });
}

#[cfg(all(target_os = "macos", feature = "native-webgl"))]
#[test]
#[ignore = "requires hardware CGL and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_hardware_float_vtf_bone_texture_and_vbo_reuse() {
    let mut f = Fixture::with_page(
        EngineKind::Quickjs,
        false,
        PageRenderMode::Raster,
        r#"
Page({
  selectCanvasNode(){
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const g=node.getContext('webgl',{depth:false});
      const ext=g.getExtension('OES_texture_float');
      const vtfUnits=g.getParameter(g.MAX_VERTEX_TEXTURE_IMAGE_UNITS);
      const maxTex=g.getParameter(g.MAX_TEXTURE_SIZE);
      const p=g.createProgram();
      function shader(type,src){const sh=g.createShader(type);g.shaderSource(sh,src);g.compileShader(sh);return sh;}
      const v=shader(g.VERTEX_SHADER,
        'attribute vec2 a; uniform sampler2D uBones; varying mediump vec2 vUv; ' +
        'void main(){ vec4 row=texture2D(uBones, vec2(7.5/8.0, 2047.5/2048.0)); gl_Position=vec4(a + row.xy, 0.0, 1.0); vUv=vec2(0.5, 0.5); }');
      const frag=shader(g.FRAGMENT_SHADER,
        'precision mediump float; uniform sampler2D uAlbedo; varying mediump vec2 vUv; ' +
        'void main(){ gl_FragColor=texture2D(uAlbedo, vUv); }');
      g.attachShader(p,v);g.attachShader(p,frag);g.linkProgram(p);g.useProgram(p);
      const loc=g.getAttribLocation(p,'a');
      const vbo=g.createBuffer();
      g.bindBuffer(g.ARRAY_BUFFER,vbo);
      g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1, 0,-1, -1,0]),g.STATIC_DRAW);
      g.vertexAttribPointer(loc,2,g.FLOAT,false,0,0);g.enableVertexAttribArray(loc);
      const ibo=g.createBuffer();
      g.bindBuffer(g.ELEMENT_ARRAY_BUFFER,ibo);
      g.bufferData(g.ELEMENT_ARRAY_BUFFER,new Uint16Array([0,1,2]),g.STATIC_DRAW);

      // Unit 0: RGBA8 albedo texture (coexists with unit 1 float bone texture)
      g.activeTexture(g.TEXTURE0);
      const albedo=g.createTexture();g.bindTexture(g.TEXTURE_2D,albedo);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MIN_FILTER,g.NEAREST);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MAG_FILTER,g.NEAREST);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_WRAP_S,g.CLAMP_TO_EDGE);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_WRAP_T,g.CLAMP_TO_EDGE);
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,1,1,0,g.RGBA,g.UNSIGNED_BYTE,new Uint8Array([0,255,0,255]));
      g.uniform1i(g.getUniformLocation(p,'uAlbedo'),0);

      // Unit 1: RGBA FLOAT bone texture (8 cols x 2048 rows), NEAREST + CLAMP_TO_EDGE
      g.activeTexture(g.TEXTURE1);
      const bonesTex=g.createTexture();g.bindTexture(g.TEXTURE_2D,bonesTex);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MIN_FILTER,g.NEAREST);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MAG_FILTER,g.NEAREST);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_WRAP_S,g.CLAMP_TO_EDGE);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_WRAP_T,g.CLAMP_TO_EDGE);
      const w=8, h=2048;
      const bones=new Float32Array(w*h*4);
      // Sampled at (col=7, row=2047) -> offset (0, 0) paints bottom-left quadrant (0,0)
      bones[((h-1)*w + 7)*4 + 0]=0.0;
      bones[((h-1)*w + 7)*4 + 1]=0.0;
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,w,h,0,g.RGBA,g.FLOAT,bones);
      g.uniform1i(g.getUniformLocation(p,'uBones'),1);

      g.clearColor(0,0,0,1);g.clear(g.COLOR_BUFFER_BIT);
      g.drawElements(g.TRIANGLES,3,g.UNSIGNED_SHORT,0);
      const p1=new Uint8Array(4);g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,p1);

      // Update bone texture via texSubImage2D (shift triangle to top-right quadrant +1,+1)
      // Static VBO & IBO unchanged -> reused on GPU without gl.bufferData.
      const patch=new Float32Array(w*4);
      patch[7*4 + 0]=1.0;
      patch[7*4 + 1]=1.0;
      g.texSubImage2D(g.TEXTURE_2D,0,0,h-1,w,1,g.RGBA,g.FLOAT,patch);
      g.clear(g.COLOR_BUFFER_BIT);
      g.drawElements(g.TRIANGLES,3,g.UNSIGNED_SHORT,0);
      const p2bl=new Uint8Array(4);g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,p2bl);
      const p2tr=new Uint8Array(4);g.readPixels(2,2,1,1,g.RGBA,g.UNSIGNED_BYTE,p2tr);

      // Also verify 4x4096 allocation succeeds
      const tall=g.createTexture();g.bindTexture(g.TEXTURE_2D,tall);
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,4,4096,0,g.RGBA,g.FLOAT,null);
      const err=g.getError();

      g.deleteTexture(tall);g.deleteTexture(bonesTex);g.deleteTexture(albedo);
      g.deleteBuffer(vbo);g.deleteBuffer(ibo);g.deleteProgram(p);
      this.canvasSelection={ext:!!ext,vtfUnits,maxTex,p1:Array.from(p1),p2bl:Array.from(p2bl),p2tr:Array.from(p2tr),err};
    }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
  }
});
"#,
        r#"<canvas id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/>"#,
    );
    f.render();
    f.call("selectCanvasNode", json!([]));
    let info = f.call("inspectCanvasNode", json!([]));
    eprintln!("GPU VTF/VBO page: {info}");
    assert_eq!(info["ext"], true);
    assert!(info["vtfUnits"].as_u64().unwrap_or(0) > 0);
    assert!(info["maxTex"].as_u64().unwrap_or(0) >= 4096);
    assert_eq!(info["p1"], json!([0, 255, 0, 255]));
    assert_eq!(info["p2bl"], json!([0, 0, 0, 255]));
    assert_eq!(info["p2tr"], json!([0, 255, 0, 255]));
    assert_eq!(info["err"], 0);
}

#[cfg(all(target_os = "macos", feature = "v8-native-webgl"))]
#[test]
#[ignore = "requires hardware CGL, v8-native-webgl, and WEAPP_CONTAINER_WEBGL_GPU=1"]
fn native_webgl_v8_hardware_vtf_vbo_and_native_wasm() {
    let mut f = Fixture::with_page(
        EngineKind::V8,
        false,
        PageRenderMode::Raster,
        r#"
Page({
  selectCanvasNode(){
    // Minimal valid wasm module exporting add(i32, i32) -> i32
    const wasmBytes = new Uint8Array([
      0x00,0x61,0x73,0x6d,0x01,0x00,0x00,0x00,
      0x01,0x07,0x01,0x60,0x02,0x7f,0x7f,0x01,0x7f,
      0x03,0x02,0x01,0x00,
      0x07,0x07,0x01,0x03,0x61,0x64,0x64,0x00,0x00,
      0x0a,0x09,0x01,0x07,0x00,0x20,0x00,0x20,0x01,0x6a,0x0b
    ]);
    const mod = new WXWebAssembly.Module(wasmBytes);
    const inst = new WXWebAssembly.Instance(mod);
    const sum = inst.exports.add(20, 22);
    const nativeWasm = WXWebAssembly.Instance === WebAssembly.Instance;
    wx.createSelectorQuery().select('#gpu').node(({node})=>{
      const g=node.getContext('webgl',{depth:false});
      const ext=g.getExtension('OES_texture_float');
      const vtfUnits=g.getParameter(g.MAX_VERTEX_TEXTURE_IMAGE_UNITS);
      const p=g.createProgram();
      function shader(type,src){const sh=g.createShader(type);g.shaderSource(sh,src);g.compileShader(sh);return sh;}
      const v=shader(g.VERTEX_SHADER,
        'attribute vec2 a; uniform sampler2D uBones; void main(){ vec4 b=texture2D(uBones, vec2(0.5,0.5)); gl_Position=vec4(a+b.xy,0.0,1.0); }');
      const frag=shader(g.FRAGMENT_SHADER,
        'precision mediump float; void main(){ gl_FragColor=vec4(1.0,0.0,0.0,1.0); }');
      g.attachShader(p,v);g.attachShader(p,frag);g.linkProgram(p);g.useProgram(p);
      const loc=g.getAttribLocation(p,'a');
      const vbo=g.createBuffer();
      g.bindBuffer(g.ARRAY_BUFFER,vbo);
      g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1, 0,-1, -1,0]),g.STATIC_DRAW);
      g.vertexAttribPointer(loc,2,g.FLOAT,false,0,0);g.enableVertexAttribArray(loc);
      g.activeTexture(g.TEXTURE1);
      const tex=g.createTexture();g.bindTexture(g.TEXTURE_2D,tex);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MIN_FILTER,g.NEAREST);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_MAG_FILTER,g.NEAREST);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_WRAP_S,g.CLAMP_TO_EDGE);
      g.texParameteri(g.TEXTURE_2D,g.TEXTURE_WRAP_T,g.CLAMP_TO_EDGE);
      g.texImage2D(g.TEXTURE_2D,0,g.RGBA,1,1,0,g.RGBA,g.FLOAT,new Float32Array([0,0,0,1]));
      g.uniform1i(g.getUniformLocation(p,'uBones'),1);
      g.clearColor(0,0,1,1);g.clear(g.COLOR_BUFFER_BIT);
      g.drawArrays(g.TRIANGLES,0,3);
      const p1=new Uint8Array(4);g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,p1);
      g.texSubImage2D(g.TEXTURE_2D,0,0,0,1,1,g.RGBA,g.FLOAT,new Float32Array([1,1,0,1]));
      g.clear(g.COLOR_BUFFER_BIT);
      g.drawArrays(g.TRIANGLES,0,3);
      const p2=new Uint8Array(4);g.readPixels(2,2,1,1,g.RGBA,g.UNSIGNED_BYTE,p2);
      this.canvasSelection={driver:g.getParameter(g.RENDERER),ext:!!ext,vtfUnits,sum,nativeWasm,p1:Array.from(p1),p2:Array.from(p2),err:g.getError()};
    }).exec().catch(e=>{this.canvasSelection={error:String(e)};});
  }
});
"#,
        r#"<canvas id="gpu" type="webgl" width="4" height="4" style="width:4px;height:4px"/>"#,
    );
    f.render();
    f.call("selectCanvasNode", json!([]));
    let info = f.call("inspectCanvasNode", json!([]));
    eprintln!("V8 GPU + WASM page: {info}");
    assert_ne!(info["driver"], "software-canvas");
    assert_eq!(info["ext"], true);
    assert!(info["vtfUnits"].as_u64().unwrap_or(0) > 0);
    assert_eq!(info["sum"], 42);
    assert_eq!(info["nativeWasm"], true);
    assert_eq!(info["p1"], json!([255, 0, 0, 255]));
    assert_eq!(info["p2"], json!([255, 0, 0, 255]));
    assert_eq!(info["err"], 0);
    let shot = f.snapshot();
    assert_eq!(pixel(&shot, 0, 3), [0, 0, 255, 255]);
    assert_eq!(pixel(&shot, 2, 1), [255, 0, 0, 255]);
}

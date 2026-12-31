use super::*;
use crate::{op, BridgeEnvelope, ContainerManifestV1, EngineKind, SessionConfig};
use container_ir::{hex_digest, Module, ModuleFormat, ModuleScope, Route, RouteKind};

fn dispatch(session: &mut Session, op: &str, payload: Value) -> Value {
    let batch = session.dispatch(BridgeEnvelope::request("session-1", "chrome", op, payload));
    batch.messages.into_iter().next().unwrap().payload
}

fn ok(session: &mut Session, op: &str, payload: Value) {
    let response = dispatch(session, op, payload);
    assert_eq!(response["ok"], true, "{response}");
}

fn fixture(engine: EngineKind, page: Option<&str>) -> Session {
    let mut manifest = ContainerManifestV1::default();
    manifest.compiler.commit = "preview-chrome".into();
    manifest.app.app_json = "app.json".into();
    manifest.app.entry_module = "app.js".into();
    manifest.routes.push(Route {
        id: "route:home".into(),
        path: "home".into(),
        kind: RouteKind::Page,
        config: None,
        entry_module: "home.js".into(),
    });
    let mut init = json!({});
    if let Some(source) = page {
        let mut modules = Vec::new();
        for (id, source, scope) in [
            ("module:app.js", "App({});", ModuleScope::App),
            ("module:home.js", source, ModuleScope::Page),
        ] {
            manifest.modules.push(Module {
                id: id.into(),
                sha256: hex_digest(source.as_bytes()),
                format: ModuleFormat::Commonjs,
                scope,
                dependencies: Vec::new(),
            });
            modules.push(json!({"id":id,"source":source}));
        }
        init["modules"] = Value::Array(modules);
    }
    for name in APIS {
        manifest
            .capabilities
            .insert(name.into(), CapabilitySupport::Partial);
    }
    manifest.refresh_integrity().unwrap();
    let config = SessionConfig {
        engine,
        capabilities: manifest.capabilities.clone(),
        ..Default::default()
    };
    let mut session = Session::new(manifest, config).unwrap();
    ok(&mut session, op::APP_INIT, init);
    ok(&mut session, op::APP_LIFECYCLE, json!({"event":"launch"}));
    ok(&mut session, op::PAGE_PUSH, json!({"path":"home"}));
    session
}

#[test]
fn background_updates_are_atomic_and_denial_cannot_change_the_page() {
    let mut session = fixture(EngineKind::Quickjs, None);
    ok(
        &mut session,
        op::API_CALL,
        json!({"name":SET_BACKGROUND,"backgroundColor":"#abcdef","backgroundColorTop":"#123"}),
    );
    ok(
        &mut session,
        op::API_CALL,
        json!({"name":SET_BACKGROUND,"backgroundColorBottom":"#987654"}),
    );
    let before = session.preview_chrome_snapshot();
    assert_eq!(before["backgroundColor"], "#abcdef");
    assert_eq!(before["backgroundColorTop"], "#123");
    assert_eq!(before["backgroundColorBottom"], "#987654");
    for invalid in [
        json!({"name":SET_BACKGROUND,"backgroundColor":"#000","backgroundColorTop":"url(x)"}),
        json!({"name":SET_BACKGROUND,"backgroundColorBottom":false}),
        json!({"name":SET_BACKGROUND}),
        json!({"name":SET_TEXT_STYLE,"textStyle":"gray"}),
    ] {
        let response = dispatch(&mut session, op::API_CALL, invalid);
        assert_eq!(response["error"]["code"], "ERR_INVALID_REQUEST");
        assert_eq!(session.preview_chrome_snapshot(), before);
    }
    session
        .config
        .capabilities
        .insert(SET_BACKGROUND.into(), CapabilitySupport::Unsupported);
    let denied = dispatch(
        &mut session,
        op::API_CALL,
        json!({"name":SET_BACKGROUND,"backgroundColor":"#000"}),
    );
    assert_eq!(denied["error"]["code"], "ERR_UNSUPPORTED_CAPABILITY");
    assert_eq!(session.preview_chrome_snapshot(), before);
}

#[test]
fn duplicate_routes_restore_only_the_surviving_pages_persistent_styles() {
    let mut session = fixture(EngineKind::Quickjs, None);
    for request in [
        json!({"name":SET_BACKGROUND,"backgroundColor":"#001122"}),
        json!({"name":SET_TEXT_STYLE,"textStyle":"light"}),
        json!({"name":SHOW_LOADING}),
        json!({"name":START_REFRESH}),
    ] {
        ok(&mut session, op::API_CALL, request);
    }
    let first = session.preview_chrome_snapshot();
    assert_eq!(first["navigationBarLoading"], true);
    assert_eq!(first["pullDownRefreshing"], true);
    ok(&mut session, op::PAGE_PUSH, json!({"path":"home"}));
    let second = session.preview_chrome_snapshot();
    assert_ne!(second["pageId"], first["pageId"]);
    assert_eq!(second["navigationBarLoading"], false);
    assert_eq!(second["pullDownRefreshing"], false);
    assert_eq!(second["backgroundColor"], Value::Null);
    let stale = dispatch(
        &mut session,
        op::API_CALL,
        json!({"name":START_REFRESH,"pageId":first["pageId"]}),
    );
    assert_eq!(stale["error"]["code"], "ERR_CANCELLED");
    assert_eq!(session.preview_chrome_snapshot(), second);
    ok(&mut session, op::PAGE_POP, json!({}));
    let restored = session.preview_chrome_snapshot();
    assert_eq!(restored["pageId"], first["pageId"]);
    assert_eq!(restored["backgroundColor"], "#001122");
    assert_eq!(restored["backgroundTextStyle"], "light");
    assert_eq!(restored["navigationBarLoading"], false);
    assert_eq!(restored["pullDownRefreshing"], false);
    ok(&mut session, op::PAGE_REPLACE, json!({"path":"home"}));
    assert_eq!(session.preview_chrome_snapshot()["backgroundColor"], Value::Null);
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn engines() -> impl Iterator<Item = EngineKind> {
    [
        #[cfg(feature = "quickjs-native")]
        EngineKind::Quickjs,
        #[cfg(feature = "v8-native")]
        EngineKind::V8,
    ]
    .into_iter()
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[test]
fn guest_refresh_and_bridge_refresh_use_one_live_hook_and_drain_its_effects() {
    let page = r#"
        Page({
          data: { count: 0 },
          onLoad() {
            const result = wx.showNavigationBarLoading({
              success: value => this.setData({ loading: value.errMsg }),
              complete: () => this.setData({ completed: true }),
            });
            this.setData({ callbackMode: result === undefined });
            wx.setBackgroundColor({backgroundColor:'#123456', toJSON(){ throw Error('not wire data'); }});
            wx.setBackgroundTextStyle({textStyle:'light'});
            wx.setBackgroundColor({backgroundColor:'#fff', backgroundColorTop:'bad',
              fail: error => this.setData({ failed: error.code }),
              complete: () => this.setData({ failureCompleted: true })});
            wx.setBackgroundTextStyle({textStyle:'invalid'}).catch(error => this.setData({ rejected: error.code }));
            wx.startPullDownRefresh().then(value => this.setData({ started: value.errMsg }));
          },
          onPullDownRefresh() {
            this.setData({count: this.data.count + 1});
            if (this.data.count === 1) wx.startPullDownRefresh();
            else { wx.stopPullDownRefresh(); wx.hideNavigationBarLoading(); }
          },
        });
    "#;
    for engine in engines() {
        let mut session = fixture(engine, Some(page));
        let data = &session.app_service.pages().current().unwrap().data;
        assert_eq!(data["count"], 1, "{engine:?}: {data}");
        assert_eq!(data["callbackMode"], true);
        assert_eq!(data["loading"], "showNavigationBarLoading:ok");
        assert_eq!(data["completed"], true);
        assert_eq!(data["failed"], "ERR_INVALID_REQUEST");
        assert_eq!(data["failureCompleted"], true);
        assert_eq!(data["rejected"], "ERR_INVALID_REQUEST");
        assert_eq!(data["started"], "startPullDownRefresh:ok");
        let chrome = session.preview_chrome_snapshot();
        assert_eq!(chrome["backgroundColor"], "#123456");
        assert_eq!(chrome["backgroundTextStyle"], "light");
        assert_eq!(chrome["navigationBarLoading"], true);
        assert_eq!(chrome["pullDownRefreshing"], true);
        ok(&mut session, op::API_CALL, json!({"name":STOP_REFRESH}));
        ok(&mut session, op::API_CALL, json!({"name":START_REFRESH}));
        assert_eq!(session.app_service.pages().current().unwrap().data["count"], 2);
        let stopped = session.preview_chrome_snapshot();
        assert_eq!(stopped["pullDownRefreshing"], false);
        assert_eq!(stopped["navigationBarLoading"], false);
    }
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[test]
fn failed_refresh_is_retryable_and_departing_page_effects_cannot_target_the_next_page() {
    let page = r#"
        Page({
          onHide() {
            wx.showNavigationBarLoading({fail: error => this.setData({stale: error.code})});
          },
          onPullDownRefresh() {
            if (!this.tried) { this.tried = true; throw Error('bad refresh'); }
            this.setData({retried: true});
          },
        });
    "#;
    for engine in engines() {
        let mut session = fixture(engine, Some(page));
        let failed = dispatch(&mut session, op::API_CALL, json!({"name":START_REFRESH}));
        assert_eq!(failed["error"]["code"], "ERR_ENGINE");
        assert_eq!(session.preview_chrome_snapshot()["pullDownRefreshing"], false);
        ok(&mut session, op::API_CALL, json!({"name":START_REFRESH}));
        assert_eq!(session.app_service.pages().current().unwrap().data["retried"], true);
        ok(&mut session, op::PAGE_PUSH, json!({"path":"home"}));
        assert_eq!(session.preview_chrome_snapshot()["navigationBarLoading"], false);
        ok(&mut session, op::PAGE_POP, json!({}));
        let data = &session.app_service.pages().current().unwrap().data;
        assert_eq!(data["stale"], "ERR_CANCELLED", "{engine:?}: {data}");
    }
}

fn tab_bar_test_session(custom: bool) -> Session {
    tab_bar_session_with_images(custom, vec![])
}

fn tab_bar_session_with_images(custom: bool, images: Vec<(&str, Vec<u8>)>) -> Session {
    let mut app = manifest();
    let config = serde_json::to_vec(&json!({"tabBar":{"custom":custom,"list":[
        {"pagePath":"home","text":"Home"},{"pagePath":"other","text":"Other"}]}}))
    .unwrap();
    let hash = container_ir::hex_digest(&config);
    app.modules.push(Module {
        id: "module:app.json".into(),
        sha256: hash.clone(),
        format: ModuleFormat::Json,
        scope: ModuleScope::App,
        dependencies: Vec::new(),
    });
    for path in ["home", "other", "detail"] {
        app.routes.push(container_ir::Route {
            id: format!("route:{path}"),
            path: path.into(),
            kind: if path == "detail" {
                container_ir::RouteKind::Page
            } else {
                container_ir::RouteKind::Tab
            },
            config: None,
            entry_module: "app.js".into(),
        });
    }
    let mut blobs = BTreeMap::from([(hash, config)]);
    for (path, bytes) in images {
        let digest = container_ir::hex_digest(&bytes);
        app.assets.push(container_ir::Asset {
            path: path.into(),
            sha256: digest.clone(),
            mime: "image/png".into(),
            size: bytes.len() as u64,
        });
        blobs.insert(format!("sha256:{digest}"), bytes);
    }
    for name in crate::tab_bar::APIS
        .into_iter()
        .chain(crate::tab_bar::ITEM_APIS)
    {
        app.capabilities
            .insert(name.into(), CapabilitySupport::Partial);
    }
    app.refresh_integrity().unwrap();
    let mut session = Session::new(
        app,
        SessionConfig {
            capabilities: crate::tab_bar::APIS
                .into_iter()
                .chain(crate::tab_bar::ITEM_APIS)
                .map(|name| (name.to_owned(), CapabilitySupport::Partial))
                .collect(),
            ..SessionConfig::default()
        },
    )
    .unwrap();
    session.render_blobs = Arc::new(blobs);
    session.dispatch(request("init", op::APP_INIT, json!({})));
    session.dispatch(request("page", op::PAGE_PUSH, json!({"path":"home"})));
    session
}
fn tab_bar_call(session: &mut Session, name: &str, options: Value) -> BridgeBatch {
    let mut payload = options.as_object().unwrap().clone();
    payload.insert("name".into(), json!(name));
    session.dispatch(request("tab-api", op::API_CALL, Value::Object(payload)))
}
#[test]
fn tab_bar_transactions_project_real_session_state_without_invalidating_view() {
    let mut session = tab_bar_test_session(false);
    let revision = session.view.template_revision;
    let response = tab_bar_call(
        &mut session,
        "wx.setTabBarBadge",
        json!({"index":1,"text":"12345"}),
    );
    assert_eq!(
        response.messages[0].payload["result"]["errMsg"],
        "setTabBarBadge:ok"
    );
    let chrome = session.page_chrome().unwrap().unwrap();
    assert_eq!(chrome.tab_bar.list[1].badge_text.as_deref(), Some("..."));
    assert!(!chrome.tab_bar.list[1].red_dot);
    assert_eq!(session.view.template_revision, revision);
    tab_bar_call(&mut session, "wx.showTabBarRedDot", json!({"index":1}));
    let chrome = session.page_chrome().unwrap().unwrap();
    assert!(chrome.tab_bar.list[1].red_dot);
    assert_eq!(chrome.tab_bar.list[1].badge_text, None);
    tab_bar_call(&mut session, "wx.removeTabBarBadge", json!({"index":1}));
    assert!(session.page_chrome().unwrap().unwrap().tab_bar.list[1].red_dot);
    tab_bar_call(&mut session, "wx.hideTabBarRedDot", json!({"index":1}));
    assert!(!session.page_chrome().unwrap().unwrap().tab_bar.list[1].red_dot);
}
#[test]
fn tab_bar_validation_is_atomic_and_global_across_non_tab_routes() {
    let mut session = tab_bar_test_session(false);
    tab_bar_call(
        &mut session,
        "wx.setTabBarStyle",
        json!({"color":"#abc","borderStyle":"white"}),
    );
    let before = session.page_chrome().unwrap().unwrap();
    assert_eq!(before.tab_bar.color, "#aabbcc");
    let failed = tab_bar_call(
        &mut session,
        "wx.setTabBarStyle",
        json!({"color":"#123456","selectedColor":"red"}),
    );
    assert_eq!(
        failed.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert_eq!(before, session.page_chrome().unwrap().unwrap());
    for index in [json!(-1), json!(0.5), json!(2), json!("0"), Value::Null] {
        let failed = tab_bar_call(
            &mut session,
            "wx.setTabBarBadge",
            json!({"index":index,"text":"1"}),
        );
        assert_eq!(
            failed.messages[0].payload["error"]["code"],
            "ERR_INVALID_REQUEST"
        );
        assert_eq!(before, session.page_chrome().unwrap().unwrap());
    }
    session.dispatch(request("detail", op::PAGE_PUSH, json!({"path":"detail"})));
    tab_bar_call(
        &mut session,
        "wx.setTabBarBadge",
        json!({"index":0,"text":"你好"}),
    );
    let hidden = session.page_chrome().unwrap().unwrap();
    assert!(!hidden.tab_bar.visible);
    assert_eq!(hidden.tab_bar.list[0].badge_text.as_deref(), Some("你好"));
    tab_bar_call(&mut session, "wx.setTabBarStyle", json!({}));
    assert_eq!(hidden, session.page_chrome().unwrap().unwrap());
}
#[test]
fn tab_bar_visibility_respects_routes_and_rejected_transitions() {
    let mut session = tab_bar_test_session(false);
    let revision = session.view.template_revision;
    let hidden = tab_bar_call(&mut session, "wx.hideTabBar", json!({"animation":true}));
    assert_eq!(
        hidden.messages[0].payload["result"]["errMsg"],
        "hideTabBar:ok"
    );
    let bar = session.page_chrome().unwrap().unwrap().tab_bar;
    assert!(!bar.visible && bar.animation);
    assert_eq!(session.view.template_revision, revision);
    let rejected = tab_bar_call(&mut session, "wx.showTabBar", json!({"animation":"yes"}));
    assert_eq!(
        rejected.messages[0].payload["error"]["code"],
        "ERR_INVALID_REQUEST"
    );
    assert_eq!(session.page_chrome().unwrap().unwrap().tab_bar, bar);
    session.dispatch(request("other", op::PAGE_PUSH, json!({"path":"other"})));
    assert!(!session.page_chrome().unwrap().unwrap().tab_bar.visible);
    session.dispatch(request("detail", op::PAGE_PUSH, json!({"path":"detail"})));
    let shown = tab_bar_call(&mut session, "wx.showTabBar", json!({}));
    assert_eq!(
        shown.messages[0].payload["result"]["errMsg"],
        "showTabBar:ok"
    );
    assert!(!session.page_chrome().unwrap().unwrap().tab_bar.visible);
    session.dispatch(request("back", op::PAGE_POP, json!({})));
    let bar = session.page_chrome().unwrap().unwrap().tab_bar;
    assert_eq!(bar.selected_index, Some(1));
    assert!(bar.visible && !bar.animation);
}

#[test]
fn tab_bar_item_transaction_selects_verified_icons_and_keeps_unrelated_state() {
    use image::{ExtendedColorType, ImageEncoder};
    let png = |color: [u8; 4]| {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&color, 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        bytes
    };
    let normal = png([1, 2, 3, 255]);
    let active = png([4, 5, 6, 255]);
    let pointer = format!("sha256:{}", container_ir::hex_digest(&normal));
    let normal_url = format!("data:image/png;base64,{}", provider::base64_encode(&normal));
    let active_url = format!("data:image/png;base64,{}", provider::base64_encode(&active));
    let mut session = tab_bar_session_with_images(
        false,
        vec![
            ("icons/home.png", normal),
            ("broken.png", b"\x89PNG\r\n\x1a\n".to_vec()),
            ("large.png", vec![0; 40 * 1024 + 1]),
        ],
    );
    let temp = format!("temp/{}", container_ir::hex_digest(&active));
    session.store_provider_file(&temp, active).unwrap();
    tab_bar_call(&mut session, "wx.showTabBarRedDot", json!({"index":0}));
    let result = tab_bar_call(
        &mut session,
        "wx.setTabBarItem",
        json!({"index":0,"text":"New","iconPath":"/icons/home.png","selectedIconPath":temp}),
    );
    assert_eq!(
        result.messages[0].payload["result"]["errMsg"],
        "setTabBarItem:ok"
    );
    let plain = session.page_chrome().unwrap().unwrap().tab_bar;
    assert_eq!(plain.list[0].text, "New");
    assert_eq!(plain.list[0].page_path, "home");
    assert!(plain.list[0].red_dot);
    assert_eq!(plain.list[0].icon_data_url, None);
    let projected = |session: &Session| {
        session
            .page_chrome_with_tab_icons()
            .unwrap()
            .unwrap()
            .tab_bar
    };
    let before = projected(&session);
    assert_eq!(
        before.list[0].icon_data_url.as_deref(),
        Some(active_url.as_str())
    );
    for options in [
        json!({"index":0}),
        json!({"index":0,"text":true}),
        json!({"index":0,"text":"Bad","iconPath":null}),
        json!({"index":0,"text":"Bad","selectedIconPath":42}),
        json!({"index":2,"text":"Bad"}),
    ] {
        let rejected = tab_bar_call(&mut session, "wx.setTabBarItem", options);
        assert_eq!(
            rejected.messages[0].payload["error"]["code"],
            "ERR_INVALID_REQUEST"
        );
        assert_eq!(projected(&session), before);
    }
    for source in [
        "https://example.test/icon.png",
        "//example.test/icon.png",
        "data:image/png;base64,AAAA",
        "%2e%2e/icons/home.png",
        "missing.png",
        "broken.png",
        "large.png",
    ] {
        let rejected = tab_bar_call(
            &mut session,
            "wx.setTabBarItem",
            json!({"index":0,"text":"Bad","iconPath":"","selectedIconPath":source}),
        );
        assert_eq!(rejected.messages[0].payload["ok"], false, "{source}");
        assert_eq!(projected(&session), before);
    }
    tab_bar_call(
        &mut session,
        "wx.setTabBarItem",
        json!({"index":0,"text":"Later"}),
    );
    session.dispatch(request("other", op::PAGE_PUSH, json!({"path":"other"})));
    let bar = projected(&session);
    assert_eq!(bar.list[0].text, "Later");
    assert_eq!(
        bar.list[0].icon_data_url.as_deref(),
        Some(normal_url.as_str())
    );
    // A cached data URL must not authorize changed bytes under the same key.
    let flip_byte = |session: &mut Session| {
        Arc::make_mut(&mut session.render_blobs)
            .get_mut(&pointer)
            .unwrap()[0] ^= 1;
    };
    flip_byte(&mut session);
    assert_eq!(projected(&session).list[0].icon_data_url, None);
    flip_byte(&mut session);
    tab_bar_call(
        &mut session,
        "wx.setTabBarItem",
        json!({"index":0,"iconPath":""}),
    );
    let bar = projected(&session);
    assert_eq!(bar.list[0].icon_path, None);
    assert_eq!(bar.list[0].icon_data_url, None);
    assert_eq!(
        bar.list[0].selected_icon_path.as_deref(),
        Some(temp.as_str())
    );
    session.retire_lifecycle_notifications().unwrap();
    assert_eq!(projected(&session).list[0].text, "Home");
}

#[test]
fn tab_bar_custom_scope_and_lifetime_do_not_leak_state() {
    let mut custom = tab_bar_test_session(true);
    for name in crate::tab_bar::ITEM_APIS
        .into_iter()
        .chain(["wx.showTabBarRedDot"])
    {
        let response = tab_bar_call(&mut custom, name, json!({"index":0,"text":"Invalid"}));
        assert_eq!(
            response.messages[0].payload["error"]["code"],
            "ERR_UNSUPPORTED_CAPABILITY"
        );
    }
    let mut first = tab_bar_test_session(false);
    tab_bar_call(
        &mut first,
        "wx.setTabBarBadge",
        json!({"index":0,"text":"😀😀"}),
    );
    assert_eq!(
        first.page_chrome().unwrap().unwrap().tab_bar.list[0]
            .badge_text
            .as_deref(),
        Some("😀😀")
    );
    first.retire_lifecycle_notifications().unwrap();
    assert_eq!(
        first.page_chrome().unwrap().unwrap().tab_bar.list[0].badge_text,
        None
    );
    let next = tab_bar_test_session(false);
    assert_eq!(
        next.page_chrome().unwrap().unwrap().tab_bar.list[0].badge_text,
        None
    );
}

#[test]
fn tab_bar_admission_requires_a_presenter_and_rejected_requests_do_not_commit() {
    let mut session = tab_bar_test_session(false);
    session.config.capabilities.clear();
    assert_eq!(
        session.effective_capability("wx.setTabBarBadge"),
        CapabilitySupport::Unsupported
    );
    assert_eq!(
        session.effective_capabilities()["wx.setTabBarBadge"],
        CapabilitySupport::Unsupported
    );
    let result = tab_bar_call(
        &mut session,
        "wx.setTabBarBadge",
        json!({"index":0,"text":"1"}),
    );
    assert_eq!(
        result.messages[0].payload["error"]["code"],
        "ERR_UNSUPPORTED_CAPABILITY"
    );
    assert_eq!(
        session.page_chrome().unwrap().unwrap().tab_bar.list[0].badge_text,
        None
    );
    session
        .config
        .capabilities
        .insert("wx.setTabBarBadge".into(), CapabilitySupport::Partial);
    let error = session
        .tab_bar_api_result(
            "wx.setTabBarBadge",
            json!({"index":0,"text":"1"}).as_object().unwrap(),
            Some(0),
            None,
        )
        .unwrap_err();
    assert_eq!(error.code, BridgeErrorCode::Timeout);
    session.cancel_request_token("tab-cancel").unwrap();
    let error = session
        .tab_bar_api_result(
            "wx.setTabBarBadge",
            json!({"index":0,"text":"1"}).as_object().unwrap(),
            None,
            Some("tab-cancel"),
        )
        .unwrap_err();
    assert_eq!(error.code, BridgeErrorCode::Cancelled);
    assert_eq!(
        session.page_chrome().unwrap().unwrap().tab_bar.list[0].badge_text,
        None
    );
    for name in crate::tab_bar::ITEM_APIS {
        // Legacy hosts don't opt into the additional controls. An explicit
        // refusal by either side must still win after presenter installation.
        let denied = CapabilitySupport::Unsupported;
        assert_eq!(session.effective_capability(name), denied);
        session.config.capabilities.insert(name.into(), denied);
        assert_eq!(session.effective_capability(name), denied);
        session
            .config
            .capabilities
            .insert(name.into(), CapabilitySupport::Full);
        session.manifest.capabilities.insert(name.into(), denied);
        assert_eq!(session.effective_capability(name), denied);
    }
}

#[test]
fn tab_bar_manifest_cannot_inject_dynamic_indicators() {
    let item: crate::chrome::TabBarItem = serde_json::from_value(json!({
        "pagePath":"home", "text":"Home", "badgeText":"fake", "redDot":true,
        "iconDataUrl":"https://example.test/not-from-the-presenter"
    }))
    .unwrap();
    assert_eq!(item.badge_text, None);
    assert!(!item.red_dot);
    assert_eq!(
        serde_json::to_value(item).unwrap(),
        json!({"pagePath":"home","text":"Home"})
    );
}

#[test]
fn tab_bar_direct_session_full_claims_cannot_exceed_candidate_contract() {
    let mut session = tab_bar_test_session(false);
    for name in crate::tab_bar::APIS
        .into_iter()
        .chain(crate::tab_bar::ITEM_APIS)
    {
        session
            .manifest
            .capabilities
            .insert(name.into(), CapabilitySupport::Full);
        session
            .config
            .capabilities
            .insert(name.into(), CapabilitySupport::Full);
        assert_eq!(
            session.effective_capability(name),
            CapabilitySupport::Partial
        );
        assert_eq!(
            session.effective_capabilities()[name],
            CapabilitySupport::Partial
        );
    }
}

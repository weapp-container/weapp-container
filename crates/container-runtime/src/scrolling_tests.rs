use super::*;

fn session() -> Session {
    let mut manifest = ContainerManifestV1::default();
    manifest.compiler.commit = "scrolling-test".into();
    manifest.app.app_json = "app.json".into();
    manifest.app.entry_module = "app.js".into();
    manifest.refresh_integrity().unwrap();
    Session::new(manifest, SessionConfig::default()).unwrap()
}

#[test]
fn surface_recovery_retires_pointer_deltas_without_changing_scroll_state_or_geometry() {
    let mut session = session();
    session
        .skia_backend
        .renderer
        .ensure_mut()
        .configure_page_render_mode(container_render_skia::PageRenderMode::ExternalFrame)
        .unwrap();
    session.config.host.window_width = 100;
    session.config.host.window_height = 100;
    session
        .app_service
        .dispatch_lifecycle(LifecycleEvent::Launch)
        .unwrap();
    let page = session.app_service.push_page("pages/home/index").unwrap();
    let mut rendered = frame();
    session
        .scrolling
        .reconcile(Some(page), &mut rendered, true)
        .unwrap();
    session
        .scrolling
        .delta(Some(page), "event:0", 0.0, 25.0, &mut rendered)
        .unwrap();
    session.scrolling.touch_positions.insert(3, (0.0, 90.0));
    let scroll_state = format!("{:?}", session.scrolling.pages);
    let pending = format!("{:?}", session.scrolling.pending);
    session
        .skia_backend
        .renderer
        .ensure_mut()
        .commit(rendered.clone())
        .unwrap();
    session.observer_frame_page = Some(page);
    session.observer_frame_valid = true;
    session.record_last_frame_input(Some(BrowserPageInput {
        page_id: page,
        route_path: "pages/home/index".into(),
        template_revision: session.view.template_revision,
        viewport: rendered.viewport,
    }));
    session.install_skia_frame_authority();
    let expected = ExternalFrameRecoveryExpected {
        session_id: session.config.session_id.clone(),
        page_id: page.0.to_string(),
        route_path: "pages/home/index".into(),
        viewport: rendered.viewport,
        renderer_profile: container_ir::RendererProfile::Skia,
        template_revision: session.view.template_revision.to_string(),
        render_revision: "1".into(),
        input_lifetime_revision: "0".into(),
    };
    session.app_service.drain_events();
    session.recover_external_frame(&expected).unwrap();
    assert!(session.scrolling.touch_positions.is_empty());
    assert_eq!(format!("{:?}", session.scrolling.pages), scroll_state);
    assert_eq!(format!("{:?}", session.scrolling.pending), pending);
    assert_eq!(session.skia_backend.renderer.last_frame(), Some(&rendered));
    assert!(session.app_service.drain_events().is_empty());
    // With the next surface's geometry eligible, reusing an id must
    // establish a new start instead of inheriting the old 30px delta.
    session.observer_frame_valid = true;
    let event = EventInput {
        event_type: "touchmove".into(),
        target: "event:0".into(),
        ..Default::default()
    };
    session
        .apply_scroll_default(&json!({"touchId":3,"x":0,"y":60}), &event, &[], None, None)
        .unwrap();
    assert_eq!(session.skia_backend.renderer.snapshot_revision(), 2);
    assert_eq!(session.skia_backend.renderer.last_frame(), Some(&rendered));
}

#[test]
fn developer_owner_retirement_clears_orphan_scroll_capture_without_rewriting_offsets() {
    let mut session = session();
    let mut rendered = frame();
    session
        .scrolling
        .reconcile(None, &mut rendered, true)
        .unwrap();
    session
        .scrolling
        .delta(None, "event:0", 0.0, 25.0, &mut rendered)
        .unwrap();
    session.scrolling.touch_positions.insert(7, (0.0, 90.0));
    let before = (
        format!("{:?}", session.scrolling.pages),
        format!("{:?}", session.scrolling.pending),
    );
    session.retire_dev_preview("owner-detached").unwrap();
    assert!(session.scrolling.touch_positions.is_empty());
    assert_eq!(
        (
            format!("{:?}", session.scrolling.pages),
            format!("{:?}", session.scrolling.pending)
        ),
        before
    );
}

#[test]
fn faulted_owner_retirement_revokes_scroll_capture_without_entering_application_js() {
    let mut session = session();
    session.scrolling.touch_positions.insert(7, (0.0, 90.0));
    session.record_execution_fault(&BridgeError::new(
        BridgeErrorCode::Timeout,
        "test prior timeout",
    ));
    assert!(session.retire_dev_preview("faulted-owner").is_err());
    assert!(session.scrolling.touch_positions.is_empty());
    assert!(session.execution_fault().is_some());
    assert!(!session.is_current_frame_presented());
}

fn frame() -> RenderFrame {
    let mut root = RenderNode::new(
        "page",
        Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        },
    );
    root.tag = Some("page".into());
    root.scroll_container = true;
    let mut view = RenderNode::new(
        "duplicate",
        Rect {
            x: 0.0,
            y: 0.0,
            width: 50.0,
            height: 50.0,
        },
    );
    view.event_identity = Some("event:0".into());
    view.tag = Some("scroll-view".into());
    view.attributes.insert("scroll-y".into(), "true".into());
    view.attributes.insert("scroll-top".into(), "10".into());
    view.children.push(RenderNode::new(
        "content",
        Rect {
            x: 0.0,
            y: 0.0,
            width: 50.0,
            height: 200.0,
        },
    ));
    root.children.push(view);
    RenderFrame {
        images: std::collections::BTreeMap::new(),
        frame_id: 1,
        viewport: root.bounds,
        root,
    }
}
#[test]
fn unchanged_binding_preserves_user_position_and_page_identity() {
    let mut registry = ScrollRegistry::default();
    let mut original = frame();
    registry
        .reconcile(Some(PageId(1)), &mut original, true)
        .unwrap();
    assert_eq!(
        original.root.children[0].scroll_offset.unwrap().scroll_top,
        10.0
    );
    registry
        .delta(Some(PageId(1)), "event:0", 0.0, 25.0, &mut original)
        .unwrap();
    let mut rerender = frame();
    registry
        .reconcile(Some(PageId(1)), &mut rerender, true)
        .unwrap();
    assert_eq!(
        rerender.root.children[0].scroll_offset.unwrap().scroll_top,
        35.0
    );
    let mut other = frame();
    registry
        .reconcile(Some(PageId(2)), &mut other, true)
        .unwrap();
    assert_eq!(
        other.root.children[0].scroll_offset.unwrap().scroll_top,
        10.0
    );
    registry.release_page(PageId(1));
    let mut reload = frame();
    registry
        .reconcile(Some(PageId(1)), &mut reload, true)
        .unwrap();
    assert_eq!(
        reload.root.children[0].scroll_offset.unwrap().scroll_top,
        10.0
    );
}
#[test]
fn changed_declaration_commands_scroll_and_removed_occurrence_drops_state() {
    let mut registry = ScrollRegistry::default();
    let mut original = frame();
    registry
        .reconcile(Some(PageId(1)), &mut original, true)
        .unwrap();
    let mut next = frame();
    next.root.children[0]
        .attributes
        .insert("scroll-top".into(), "500".into());
    registry
        .reconcile(Some(PageId(1)), &mut next, true)
        .unwrap();
    assert_eq!(
        next.root.children[0].scroll_offset.unwrap().scroll_top,
        150.0
    );
    next.root.children.clear();
    registry
        .reconcile(Some(PageId(1)), &mut next, true)
        .unwrap();
    assert_eq!(registry.pages[&Some(PageId(1))].len(), 1);
}

#[test]
fn deferred_content_retries_a_clamped_command_but_user_input_cancels_it() {
    let mut registry = ScrollRegistry::default();
    let mut empty = frame();
    empty.root.children[0].children.clear();
    empty.root.children[0]
        .attributes
        .insert("scroll-top".into(), "100".into());
    registry
        .reconcile(Some(PageId(1)), &mut empty, true)
        .unwrap();
    assert_eq!(
        empty.root.children[0].scroll_offset.unwrap().scroll_top,
        0.0
    );
    let mut populated = frame();
    populated.root.children[0]
        .attributes
        .insert("scroll-top".into(), "100".into());
    registry
        .reconcile(Some(PageId(1)), &mut populated, true)
        .unwrap();
    assert_eq!(
        populated.root.children[0].scroll_offset.unwrap().scroll_top,
        100.0
    );
    registry
        .delta(Some(PageId(1)), "event:0", 0.0, -30.0, &mut populated)
        .unwrap();
    let mut repeated = frame();
    repeated.root.children[0]
        .attributes
        .insert("scroll-top".into(), "100".into());
    registry
        .reconcile(Some(PageId(1)), &mut repeated, true)
        .unwrap();
    assert_eq!(
        repeated.root.children[0].scroll_offset.unwrap().scroll_top,
        70.0
    );
}

#[test]
fn viewport_delta_uses_inverse_scale_and_page_uses_physical_viewport() {
    let mut registry = ScrollRegistry::default();
    let mut scaled = frame();
    scaled.root.children[0].style = Some(LayoutStyle {
        transform: Some(Transform2D {
            a: 2.0,
            d: 2.0,
            ..Transform2D::IDENTITY
        }),
        ..LayoutStyle::default()
    });
    registry
        .reconcile(Some(PageId(1)), &mut scaled, true)
        .unwrap();
    registry
        .delta(Some(PageId(1)), "event:0", 0.0, 20.0, &mut scaled)
        .unwrap();
    assert_eq!(
        scaled.root.children[0].scroll_offset.unwrap().scroll_top,
        20.0
    );
    let mut tall = frame();
    tall.root.bounds.height = 1000.0;
    registry
        .reconcile(Some(PageId(2)), &mut tall, true)
        .unwrap();
    registry.set_offset(Some(PageId(2)), "page", None, Some(2000.0), &mut tall);
    assert_eq!(tall.root.scroll_offset.unwrap().scroll_top, 900.0);
    let mut disabled = frame();
    disabled.root.scroll_container = false;
    registry
        .reconcile(Some(PageId(3)), &mut disabled, true)
        .unwrap();
    assert!(!disabled.root.scroll_container);
    assert!(!registry.pages[&Some(PageId(3))]
        .values()
        .any(|state| state.page));
}

#[test]
fn keyed_wrapper_reorder_keeps_child_position_without_public_id_identity() {
    let mut registry = ScrollRegistry::default();
    let make = |position: usize| {
        let mut result = frame();
        let mut wrapper = RenderNode::new("same-public-id", result.root.bounds);
        wrapper.key = Some("wrapper/key:with.punctuation".into());
        wrapper.event_identity = Some(format!("event:{position}"));
        let mut child = result.root.children.remove(0);
        child.event_identity = Some(format!("event:{position}.0"));
        wrapper.children.push(child);
        result.root.children.push(wrapper);
        result
    };
    let mut first = make(0);
    registry
        .reconcile(Some(PageId(1)), &mut first, true)
        .unwrap();
    registry
        .delta(Some(PageId(1)), "event:0.0", 0.0, 20.0, &mut first)
        .unwrap();
    let mut second = make(4);
    registry
        .reconcile(Some(PageId(1)), &mut second, true)
        .unwrap();
    assert_eq!(
        second.root.children[0].children[0]
            .scroll_offset
            .unwrap()
            .scroll_top,
        30.0
    );
    let mut duplicate = second.clone();
    duplicate
        .root
        .children
        .push(duplicate.root.children[0].clone());
    assert!(registry
        .clone()
        .reconcile(Some(PageId(1)), &mut duplicate, true)
        .is_err());
}

#[test]
fn resolved_host_frame_offsets_are_authoritative_and_not_wxml_commands() {
    let mut registry = ScrollRegistry::default();
    let mut raw = frame();
    raw.root.scroll_container = false;
    raw.root.children[0].scroll_container = true;
    raw.root.children[0].scroll_offset = Some(ScrollOffset {
        scroll_left: 0.0,
        scroll_top: 12.0,
    });
    raw.root.children[0]
        .attributes
        .insert("scroll-top".into(), "not a numeric WXML command".into());
    registry
        .reconcile(Some(PageId(1)), &mut raw, false)
        .unwrap();
    assert_eq!(raw.root.children[0].scroll_offset.unwrap().scroll_top, 12.0);
    registry
        .delta(Some(PageId(1)), "event:0", 0.0, 15.0, &mut raw)
        .unwrap();
    assert_eq!(raw.root.children[0].scroll_offset.unwrap().scroll_top, 27.0);
    let mut next = raw.clone();
    next.root.children[0]
        .scroll_offset
        .as_mut()
        .unwrap()
        .scroll_top = 70.0;
    registry
        .reconcile(Some(PageId(1)), &mut next, false)
        .unwrap();
    assert_eq!(
        next.root.children[0].scroll_offset.unwrap().scroll_top,
        70.0
    );
    registry
        .delta(Some(PageId(1)), "event:0", 0.0, 10.0, &mut next)
        .unwrap();
    assert_eq!(
        next.root.children[0].scroll_offset.unwrap().scroll_top,
        80.0
    );
    next.root.children[0]
        .scroll_offset
        .as_mut()
        .unwrap()
        .scroll_top = 500.0;
    registry
        .reconcile(Some(PageId(1)), &mut next, false)
        .unwrap();
    assert_eq!(
        next.root.children[0].scroll_offset.unwrap().scroll_top,
        500.0
    );
    next.root.children[0]
        .scroll_offset
        .as_mut()
        .unwrap()
        .scroll_top = -1.0;
    registry
        .reconcile(Some(PageId(1)), &mut next, false)
        .unwrap();
    assert_eq!(
        container_render_skia::SoftwareRenderer::new()
            .commit(next)
            .unwrap_err(),
        container_render_skia::RenderError::InvalidScrollOffset
    );
}

#[test]
fn canvas_drag_uses_viewport_delta_unless_disable_scroll_is_enabled() {
    for (flag, capture, expected) in [
        ("true", true, 10.),
        ("", false, 10.),
        ("false", true, 23.),
        ("0", false, 23.),
    ] {
        let mut session = session();
        let mut rendered = frame();
        let canvas = &mut rendered.root.children[0].children[0];
        canvas.tag = Some("canvas".into());
        canvas
            .attributes
            .insert("disable-scroll".into(), flag.into());
        let route = capture.then(|| TouchRoute {
            page: None,
            nodes: vec![TouchRouteNode::from_render(canvas)],
        });
        session
            .scrolling
            .reconcile(None, &mut rendered, true)
            .unwrap();
        session
            .skia_backend
            .renderer
            .ensure_mut()
            .commit(rendered)
            .unwrap();
        session.observer_frame_valid = true;
        for (kind, client, local) in [("touchstart", 25, 35), ("touchmove", 12, 19)] {
            let event = EventInput {
                event_type: kind.into(),
                target: "content".into(),
                ..Default::default()
            };
            let payload = json!({"changedTouches":[{"identifier":1,"x":4,"y":local,"clientX":4,"clientY":client}]});
            session
                .apply_scroll_default(&payload, &event, &[], None, route.as_ref())
                .unwrap();
        }
        let view = &session
            .skia_backend
            .renderer
            .last_frame()
            .unwrap()
            .root
            .children[0];
        assert_eq!(
            view.scroll_offset.unwrap().scroll_top,
            expected,
            "flag {flag:?}"
        );
    }
}

#[test]
fn catch_touchmove_uses_dispatch_occurrence_not_duplicate_public_id() {
    let session = session();
    let mut rendered = frame();
    rendered.root.event_identity = Some("event:root".into());
    rendered
        .root
        .attributes
        .insert("id".into(), "duplicate".into());
    rendered
        .root
        .attributes
        .insert("catchtouchmove".into(), "onCatch".into());
    rendered.root.children[0]
        .attributes
        .insert("id".into(), "duplicate".into());
    rendered.root.children[0]
        .attributes
        .insert("bindtouchmove".into(), "onNormal".into());
    let captured = TouchRoute {
        page: Some(PageId(1)),
        nodes: vec![
            TouchRouteNode::from_render(&rendered.root),
            TouchRouteNode::from_render(&rendered.root.children[0]),
        ],
    };
    let dispatches = dispatch_event(&EventInput {
        event_type: "touchmove".into(),
        target: "event:0".into(),
        path: vec!["event:root".into(), "event:0".into()],
        bubbles: true,
        ..EventInput::default()
    })
    .unwrap();
    let normal = json!([{"currentTarget":"duplicate","dispatchIndex":0,"handler":"onNormal","phase":"target","propagationStopped":true}]);
    assert!(!session.catch_touch_move_consumed(Some(&normal), &dispatches, Some(&captured)));
    let caught = json!([{"currentTarget":"duplicate","dispatchIndex":1,"handler":"onCatch","phase":"bubble","propagationStopped":true}]);
    assert!(session.catch_touch_move_consumed(Some(&caught), &dispatches, Some(&captured)));
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    {
        let mut observed = dispatches.clone();
        trim_event_dispatches_for_control(&mut observed, &normal);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].current_target, "event:0");
    }
}

#[test]
fn synthetic_scroll_keeps_complete_target_route_after_publication() {
    let mut session = session();
    let mut rendered = frame();
    session
        .scrolling
        .reconcile(None, &mut rendered, true)
        .unwrap();
    session
        .skia_backend
        .renderer
        .ensure_mut()
        .commit(rendered)
        .unwrap();
    let mut messages = Vec::new();
    session.append_scroll_notifications(&mut messages);
    assert!(
        messages.iter().all(|message| message.op != op::ERROR),
        "scroll callbacks must dispatch using a complete root-to-target route: {messages:?}"
    );
    assert!(session.scrolling.pending.is_empty());
}

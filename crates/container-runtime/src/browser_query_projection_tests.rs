use super::*;
#[test]
fn dom_basic_results_preserve_public_identity_typed_dataset_and_viewport_boundary() {
    let node = ViewTopologyNode {
        occurrence_id: "node:path:0".into(),
        parent: None,
        tag: Some("scroll-view".into()),
        public_id: None,
        classes: vec![],
        attrs: BTreeMap::new(),
        typed_attrs: BTreeMap::new(),
        dataset: BTreeMap::from([
            ("n".into(), json!(7)),
            ("enabled".into(), json!(false)),
            ("payload".into(), json!({"a":[1,null]})),
        ]),
        mark: BTreeMap::new(),
        ownership: container_ir::ViewOwnership::default(),
        events: vec![],
    };
    let measured = BrowserNodeGeometry {
        occurrence_id: node.occurrence_id.clone(),
        border_box: ViewRect {
            x: -7.0,
            y: 11.0,
            width: 40.0,
            height: 12.0,
        },
        scroll_offset: ViewPoint { x: 4.0, y: 9.0 },
        scroll_extent: container_ir::ViewSize {
            width: 80.0,
            height: 100.0,
        },
        client_size: container_ir::ViewSize {
            width: 40.0,
            height: 12.0,
        },
    };
    let geometry = BrowserGeometryBatch {
        version: "1.0".into(),
        key: PresentationKey {
            session_id: "session".into(),
            page_id: 1,
            document_revision: 1,
            presentation_revision: 1,
            surface_generation: 1,
            profile: container_ir::RendererProfile::WebView,
        },
        epoch: 1,
        viewport: container_ir::ViewViewport {
            width: 320.0,
            height: 480.0,
        },
        nodes: vec![measured.clone()],
    };
    let operation = QueryOperation {
        all: false,
        operation: "boundingClientRect".into(),
        fields: None,
        matches: vec![],
    };
    let no_canvas = |_: &str| None;
    let rect = project_node(
        &operation,
        Some(&node),
        Some(&measured),
        &geometry,
        ViewPoint { x: 0.0, y: 0.0 },
        None,
        no_canvas,
    )
    .unwrap();
    assert_eq!(rect["id"], json!(""));
    assert_eq!(rect["dataset"], json!(node.dataset));
    assert_eq!(rect["left"], json!(-7.0));
    assert_eq!(rect["right"], json!(33.0));
    let operation = QueryOperation {
        operation: "scrollOffset".into(),
        ..operation
    };
    assert_eq!(
        project_node(
            &operation,
            Some(&node),
            Some(&measured),
            &geometry,
            ViewPoint { x: 0.0, y: 0.0 },
            None,
            no_canvas,
        )
        .unwrap(),
        json!({"id":"","dataset":node.dataset,"scrollLeft":4.0,"scrollTop":9.0,"scrollWidth":80.0,"scrollHeight":100.0})
    );
    assert!(
        project_node(
            &operation,
            None,
            None,
            &geometry,
            ViewPoint { x: 0.0, y: 0.0 },
            None,
            no_canvas,
        )
        .is_err(),
        "viewport content cannot be inferred from its displayed size"
    );
    let bounds = QueryOperation {
        all: false,
        operation: "boundingClientRect".into(),
        fields: None,
        matches: vec![],
    };
    let legacy_bounds = project_node(
        &bounds,
        None,
        None,
        &geometry,
        ViewPoint { x: 0.0, y: 0.0 },
        None,
        no_canvas,
    )
    .unwrap();
    assert_eq!(legacy_bounds["width"], json!(320.0));
    assert_eq!(legacy_bounds["id"], json!(""));
    assert_eq!(legacy_bounds["dataset"], json!({}));
    assert_eq!(
        project_node(
            &operation,
            None,
            None,
            &geometry,
            ViewPoint { x: 2.0, y: 3.0 },
            Some(ViewSize {
                width: 900.0,
                height: 1200.0
            }),
            no_canvas,
        )
        .unwrap(),
        json!({"id":"","dataset":{},"scrollLeft":2.0,"scrollTop":3.0,"scrollWidth":900.0,"scrollHeight":1200.0})
    );

    let canvas_node = ViewTopologyNode {
        occurrence_id: "node:path:canvas".into(),
        parent: None,
        tag: Some("canvas".into()),
        public_id: Some("stageCanvas".into()),
        classes: vec![],
        attrs: BTreeMap::from([("type".into(), "2d".into())]),
        typed_attrs: BTreeMap::new(),
        dataset: BTreeMap::new(),
        mark: BTreeMap::new(),
        ownership: node.ownership.clone(),
        events: vec![],
    };
    let canvas_fields = parse_selector_fields(Some(&json!({
        "node": true,
        "size": true,
        "rect": true
    })))
    .unwrap();
    let canvas_op = QueryOperation {
        all: false,
        operation: "fields".into(),
        fields: canvas_fields,
        matches: vec![Some("node:path:canvas".into())],
    };
    let canvas_geometry = BrowserGeometryBatch {
        nodes: vec![BrowserNodeGeometry {
            occurrence_id: canvas_node.occurrence_id.clone(),
            ..measured
        }],
        ..geometry
    };
    let canvas_lookup = |id: &str| {
        (id == "node:path:canvas").then(|| {
            json!({
                "kind": "2d",
                "generation": "1",
                "scopeId": null,
                "width": 300,
                "height": 150,
                "gpuLayer": false
            })
        })
    };
    let projected = project_node(
        &canvas_op,
        Some(&canvas_node),
        canvas_geometry.nodes.first(),
        &canvas_geometry,
        ViewPoint { x: 0.0, y: 0.0 },
        None,
        canvas_lookup,
    )
    .unwrap();
    assert_eq!(projected["width"], json!(40.0));
    assert_eq!(projected["height"], json!(12.0));
    assert_eq!(projected["left"], json!(-7.0));
    assert_eq!(projected["top"], json!(11.0));
    assert_eq!(
        projected["node"],
        json!({
            "type": "canvas",
            "id": "stageCanvas",
            "canvas2d": {
                "kind": "2d",
                "generation": "1",
                "scopeId": null,
                "width": 300,
                "height": 150,
                "gpuLayer": false
            }
        })
    );
}

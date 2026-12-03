    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn node(id: &str, bounds: Rect) -> RenderNode {
        let mut node = RenderNode::new(id, bounds);
        node.attributes.insert("id".into(), id.into());
        node
    }

    fn options(roots: Vec<RelativeRoot>, native: bool) -> Intersection {
        Intersection {
            selector: "#target".into(),
            roots,
            thresholds: vec![0.0],
            initial_ratio: 0.0,
            all: false,
            native,
        }
    }

    fn root(selector: Option<&str>, margins: [f64; 4]) -> RelativeRoot {
        RelativeRoot {
            selector: selector.map(str::to_owned),
            margins,
        }
    }

    fn measurement(
        frame: &RenderFrame,
        options: &Intersection,
    ) -> Result<(f64, Value), BridgeError> {
        let geometries = frame.node_geometries();
        let indexes: GeometryIndex = geometries
            .iter()
            .enumerate()
            .map(|(index, geometry)| (geometry.node as *const RenderNode, index))
            .collect();
        let roots = options.resolve_roots(frame, &geometries, &indexes, None)?;
        let target = frame.query("#target", false).unwrap()[0];
        options.measure(
            &geometries,
            indexes[&(target as *const RenderNode)],
            &roots,
            1_000_000,
        )
    }

    #[test]
    fn observer_geometry_hidden_relative_root_is_not_recreated_by_positive_margins() {
        let viewport = rect(0.0, 0.0, 100.0, 100.0);
        let mut hidden = node("reference", rect(50.0, 50.0, 20.0, 20.0));
        hidden.style = Some(container_render_skia::LayoutStyle {
            display: container_render_skia::DisplayMode::None,
            ..Default::default()
        });
        let mut page = node("page", viewport);
        page.children = vec![hidden, node("target", rect(0.0, 0.0, 20.0, 20.0))];
        let frame = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport,
            root: page,
        };
        let options = options(vec![root(Some("#reference"), [100.0; 4])], false);
        let (ratio, value) = measurement(&frame, &options).unwrap();
        assert_eq!(ratio, 0.0);
        assert_eq!(value["relativeRect"]["width"], 0.0);
        assert_eq!(value["intersectionRect"]["height"], 0.0);
    }

    #[test]
    fn observer_geometry_viewport_reference_uses_the_committed_origin() {
        let viewport = rect(10.0, 20.0, 100.0, 100.0);
        let mut page = node("page", viewport);
        page.children = vec![node("target", rect(100.0, 100.0, 20.0, 20.0))];
        let frame = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport,
            root: page,
        };
        let (ratio, value) =
            measurement(&frame, &options(vec![root(None, [0.0; 4])], false)).unwrap();
        assert_eq!(ratio, 0.5);
        assert_eq!(value["relativeRect"]["left"], 10.0);
        assert_eq!(value["relativeRect"]["top"], 20.0);
        assert_eq!(value["intersectionRect"]["width"], 10.0);
        assert_eq!(value["intersectionRect"]["height"], 20.0);
    }

    #[test]
    fn observer_geometry_multiple_roots_intersect_after_individual_margins() {
        let viewport = rect(10.0, 20.0, 100.0, 100.0);
        let mut page = node("page", viewport);
        page.children = vec![
            node("reference", rect(30.0, 30.0, 50.0, 50.0)),
            node("target", rect(0.0, 0.0, 80.0, 80.0)),
        ];
        let frame = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport,
            root: page,
        };
        let options = options(
            vec![
                root(None, [0.0; 4]),
                root(Some("#reference"), [0.0, 0.0, 0.0, 10.0]),
            ],
            false,
        );
        let (ratio, value) = measurement(&frame, &options).unwrap();
        assert_eq!(ratio, 0.46875);
        assert_eq!(
            value["relativeRect"],
            json!({"left":20.0,"top":30.0,"right":80.0,"bottom":80.0,"width":60.0,"height":50.0})
        );
        assert_eq!(value["intersectionRect"], value["relativeRect"]);
    }

    #[test]
    fn observer_geometry_native_mode_clips_ancestors_and_rejects_a_sibling_reference() {
        let viewport = rect(0.0, 0.0, 100.0, 100.0);
        let mut ancestor = node("ancestor", rect(0.0, 0.0, 30.0, 30.0));
        ancestor.children = vec![node("target", rect(20.0, 20.0, 40.0, 40.0))];
        let mut page = node("page", viewport);
        page.children = vec![ancestor, node("sibling", viewport)];
        let frame = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport,
            root: page,
        };
        assert_eq!(
            measurement(&frame, &options(vec![root(None, [0.0; 4])], false))
                .unwrap()
                .0,
            1.0
        );
        let (ratio, value) =
            measurement(&frame, &options(vec![root(None, [0.0; 4])], true)).unwrap();
        assert_eq!(ratio, 0.0625);
        assert_eq!(value["intersectionRect"]["width"], 10.0);
        let error = measurement(
            &frame,
            &options(vec![root(Some("#sibling"), [0.0; 4])], true),
        )
        .unwrap_err();
        assert_eq!(error.code, BridgeErrorCode::InvalidRequest);
        assert!(error.message.contains("target ancestor"));
    }

    fn scroll_frame() -> RenderFrame {
        use container_render_skia::{BorderSide, BorderStyle, Color, LayoutStyle, ScrollOffset};
        let viewport = rect(0.0, 0.0, 100.0, 100.0);
        let mut scroll = node("scroll", rect(10.0, 10.0, 40.0, 40.0));
        scroll.scroll_container = true;
        scroll.scroll_offset = Some(ScrollOffset {
            scroll_left: 0.0,
            scroll_top: 20.0,
        });
        scroll.style = Some(LayoutStyle {
            border: [BorderSide {
                width: 4.0,
                color: Color::BLACK,
                style: BorderStyle::Solid,
            }; 4],
            ..LayoutStyle::default()
        });
        scroll
            .children
            .push(node("target", rect(12.0, 32.0, 20.0, 20.0)));
        let mut page = node("page", viewport);
        page.children.push(scroll);
        RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport,
            root: page,
        }
    }

    #[test]
    fn native_scroll_observer_uses_painted_offset_and_fixed_padding_clip_for_ancestor_and_root() {
        let frame = scroll_frame();
        let (ratio, value) =
            measurement(&frame, &options(vec![root(None, [0.0; 4])], true)).unwrap();
        assert!((ratio - 0.81).abs() < 1e-9);
        assert_eq!(
            value["boundingClientRect"],
            json!({"left":12.0,"top":12.0,"right":32.0,"bottom":32.0,"width":20.0,"height":20.0})
        );
        assert_eq!(
            value["intersectionRect"],
            json!({"left":14.0,"top":14.0,"right":32.0,"bottom":32.0,"width":18.0,"height":18.0})
        );
        let (ratio, explicit) = measurement(
            &frame,
            &options(vec![root(Some("#scroll"), [0.0; 4])], true),
        )
        .unwrap();
        assert!((ratio - 0.81).abs() < 1e-9);
        assert_eq!(
            explicit["relativeRect"],
            json!({"left":14.0,"top":14.0,"right":46.0,"bottom":46.0,"width":32.0,"height":32.0})
        );
        assert_eq!(
            measurement(&frame, &options(vec![root(None, [0.0; 4])], false))
                .unwrap()
                .0,
            1.0,
            "non-native observer retains its viewport-rectangle semantics"
        );
    }

    #[test]
    fn native_scroll_observer_maps_padding_clip_through_scale_and_reflection() {
        use container_render_skia::{
            Transform2D, TransformOrigin, TransformOriginUnit, TransformOriginValue,
        };
        let mut frame = scroll_frame();
        frame.root.children[0].style.as_mut().unwrap().transform = Some(Transform2D {
            a: 2.0,
            d: 2.0,
            ..Transform2D::IDENTITY
        });
        frame.root.children[0]
            .style
            .as_mut()
            .unwrap()
            .transform_origin = Some(TransformOrigin {
            x: TransformOriginValue {
                value: 0.0,
                unit: TransformOriginUnit::Px,
            },
            y: TransformOriginValue {
                value: 0.0,
                unit: TransformOriginUnit::Px,
            },
        });
        let (ratio, value) = measurement(
            &frame,
            &options(vec![root(Some("#scroll"), [0.0; 4])], true),
        )
        .unwrap();
        assert!((ratio - 0.81).abs() < 1e-9);
        assert_eq!(value["relativeRect"]["left"], 18.0);
        assert_eq!(value["relativeRect"]["width"], 64.0);
        let style = frame.root.children[0].style.as_mut().unwrap();
        style.transform = Some(Transform2D {
            a: -1.0,
            ..Transform2D::IDENTITY
        });
        style.transform_origin = None;
        let (ratio, value) = measurement(
            &frame,
            &options(vec![root(Some("#scroll"), [0.0; 4])], true),
        )
        .unwrap();
        assert!((ratio - 0.81).abs() < 1e-9);
        assert_eq!(value["relativeRect"]["left"], 14.0);
        assert_eq!(value["intersectionRect"]["left"], 28.0);
    }

    #[test]
    fn native_scroll_observer_rejects_rotated_or_sheared_clip_instead_of_fabricating_aabb_visibility(
    ) {
        use container_render_skia::Transform2D;
        let mut frame = scroll_frame();
        frame.root.children[0].style.as_mut().unwrap().transform = Some(Transform2D {
            c: 0.5,
            ..Transform2D::IDENTITY
        });
        for reference in [None, Some("#scroll")] {
            let error =
                measurement(&frame, &options(vec![root(reference, [0.0; 4])], true)).unwrap_err();
            assert_eq!(error.code, BridgeErrorCode::UnsupportedCapability);
            assert!(error.message.contains("rotated or sheared"));
        }
    }

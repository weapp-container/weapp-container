    #[test]
    fn ir_round_trips_through_json_and_rejects_bad_version() {
        let ast = parse_wxml("<view>{{value}}</view>").unwrap();
        let json = serde_json::to_vec(&ast).unwrap();
        assert_eq!(decode_wxml(&json).unwrap(), ast);
        assert_eq!(
            String::from_utf8(ast.canonical_json().unwrap()).unwrap(),
            r#"{"nodes":[{"attrs":{},"bindings":[],"children":[{"bindings":["value"],"kind":"text","value":"{{value}}"}],"kind":"element","tag":"view"}],"version":1}"#
        );
        let bad = String::from_utf8(json)
            .unwrap()
            .replace("\"version\":1", "\"version\":2");
        assert!(matches!(
            decode_wxml(bad.as_bytes()),
            Err(MarkupError::InvalidVersion { .. })
        ));
    }

    #[test]
    fn packer_structured_and_legacy_wxml_blobs_match_source_control_flow() {
        let contract: Value = serde_json::from_str(include_str!(
            "../../../../../tools/container-manifest/test/fixtures/wxml-directives-v1.json"
        ))
        .unwrap();
        let parsed = parse_wxml(contract["source"].as_str().unwrap()).unwrap();
        let structured = decode_wxml(&serde_json::to_vec(&contract["ast"]).unwrap()).unwrap();
        assert_eq!(
            structured, parsed,
            "JavaScript/Rust share one source IR contract"
        );

        fn strip_directives(value: &mut Value) {
            if let Some(object) = value.as_object_mut() {
                object.remove("directives");
                if let Some(children) = object.get_mut("children").and_then(Value::as_array_mut) {
                    for child in children {
                        strip_directives(child);
                    }
                }
            }
        }
        let mut legacy = contract["ast"].clone();
        for node in legacy["nodes"].as_array_mut().unwrap() {
            strip_directives(node);
        }
        let legacy = decode_wxml(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(
            legacy, parsed,
            "attribute-only v1 packer blobs normalize before evaluation"
        );
        for (show_child, fallback, branch) in [
            (true, false, "relation-child"),
            (false, true, "fallback"),
            (false, false, "empty"),
        ] {
            let data = serde_json::json!({
                "showChild":show_child,"fallback":fallback,
                "rows":[{"id":"b","label":"{{literal}}"},{"id":"a","label":"A"}]
            });
            let rendered = evaluate_wxml(&legacy, &data).unwrap();
            assert_eq!(rendered, evaluate_wxml(&parsed, &data).unwrap());
            let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
                panic!("root element expected")
            };
            assert_eq!(
                children.len(),
                3,
                "one conditional branch and two keyed rows"
            );
            if show_child {
                assert!(matches!(&children[0], WxmlNode::Element { tag, .. } if tag == branch));
            } else {
                assert!(
                    matches!(&children[0], WxmlNode::Element { children, .. } if matches!(&children[0], WxmlNode::Text { value, .. } if value == branch))
                );
            }
            let keys = children[1..]
                .iter()
                .map(|node| match node {
                    WxmlNode::Element {
                        key, bound_values, ..
                    } => {
                        assert!(bound_values["data-value"].is_string());
                        key.as_deref().unwrap()
                    }
                    _ => panic!("keyed row expected"),
                })
                .collect::<Vec<_>>();
            assert_eq!(keys, vec!["b", "a"]);
            assert_eq!(
                decode_wxml(&rendered.canonical_json().unwrap()).unwrap(),
                rendered,
                "evaluated directive/key/binding state survives the wire boundary"
            );
        }
    }

    #[test]
    fn legacy_directive_normalization_validates_source_without_rebuilding_evaluated_loops() {
        let source = parse_wxml("<view wx:for=\"{{rows}}\" wx:key=\"*this\"/>").unwrap();
        let rendered =
            evaluate_wxml(&source, &serde_json::json!({"rows":["first","second"]})).unwrap();
        let decoded = decode_wxml(&rendered.canonical_json().unwrap()).unwrap();
        assert_eq!(decoded, rendered);
        for node in &decoded.nodes {
            assert!(
                matches!(node, WxmlNode::Element { directives, .. } if directives.for_expr.is_none())
            );
        }

        let invalid = br#"{"version":1,"nodes":[{"kind":"element","tag":"view","attrs":{"wx:if":"{{a}}","wx:elif":"{{b}}"},"bindings":["a","b"],"children":[]}]}"#;
        assert!(matches!(
            decode_wxml(invalid),
            Err(MarkupError::InvalidSyntax { .. })
        ));
        let authoritative = br#"{"version":1,"nodes":[{"kind":"element","tag":"view","attrs":{"wx:if":"{{visible}}"},"bindings":["visible"],"directives":{},"children":[]}]}"#;
        let ast = decode_wxml(authoritative).unwrap();
        assert_eq!(
            evaluate_wxml(&ast, &serde_json::json!({"visible":false}))
                .unwrap()
                .nodes
                .len(),
            1,
            "explicit directives remain authoritative"
        );
    }


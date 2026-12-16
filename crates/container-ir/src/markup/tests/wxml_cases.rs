    #[test]
    fn parses_nested_wxml_and_bindings_deterministically() {
        let ast = parse_wxml(r#"<view id="root" class="{{klass}}"><text>{{ title }}</text><image src="/a.png" /></view>"#).unwrap();
        assert_eq!(ast.version, 1);
        assert_eq!(ast.nodes.len(), 1);
        let WxmlNode::Element {
            tag,
            attrs,
            bindings,
            children,
            ..
        } = &ast.nodes[0]
        else {
            panic!("expected element")
        };
        assert_eq!(tag, "view");
        assert_eq!(attrs["id"], "root");
        assert_eq!(bindings, &["klass"]);
        assert_eq!(children.len(), 2);
        assert_eq!(wxml_bindings(&ast), vec!["klass", "title"]);
    }

    #[test]
    fn wxs_raw_text_matches_the_packer_source_contract_without_bindings() {
        let contract: Value = serde_json::from_str(include_str!(
            "../../../../../tools/container-manifest/test/fixtures/wxml-wxs-raw-v1.json"
        ))
        .unwrap();
        let parsed = parse_wxml(contract["source"].as_str().unwrap()).unwrap();
        let structured = decode_wxml(&serde_json::to_vec(&contract["ast"]).unwrap()).unwrap();
        assert_eq!(parsed, structured);
        assert_eq!(wxml_bindings(&parsed), vec!["script.label"]);
        let WxmlNode::Element { children, .. } = &parsed.nodes[0] else {
            panic!("expected outer element")
        };
        let WxmlNode::Element { children, .. } = &children[0] else {
            panic!("expected WXS element")
        };
        assert_eq!(children.len(), 1);
        let WxmlNode::Text {
            value, bindings, ..
        } = &children[0]
        else {
            panic!("expected one raw script text node")
        };
        assert!(value.starts_with("\r\n  var label = \"微信 🧪"));
        assert!(value.ends_with("\r\n\t"));
        assert!(bindings.is_empty());
    }

    #[test]
    fn wxs_empty_whitespace_and_external_bodies_keep_their_boundaries() {
        let parsed = parse_wxml(
            "<wxs module=\"empty\"></wxs><wxs module=\"space\"> \r\n\t</wxs \t><wxs module=\"external\" src=\"./helper.wxs\"/><text>{{value}}</text>",
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &parsed.nodes[0] else {
            panic!("expected empty WXS element")
        };
        assert!(children.is_empty());
        let WxmlNode::Element { children, .. } = &parsed.nodes[1] else {
            panic!("expected whitespace WXS element")
        };
        assert_eq!(
            children,
            &[WxmlNode::Text {
                value: " \r\n\t".into(),
                bindings: Vec::new(),
                lexical_origin: None,
            }]
        );
        let WxmlNode::Element {
            attrs, children, ..
        } = &parsed.nodes[2]
        else {
            panic!("expected external WXS element")
        };
        assert_eq!(attrs["src"], "./helper.wxs");
        assert!(children.is_empty());
        assert_eq!(wxml_bindings(&parsed), vec!["value"]);
    }

    #[test]
    fn wxs_requires_its_own_complete_closing_tag() {
        for source in [
            "<wxs module=\"x\">a < b",
            "<wxs module=\"x\">\"</view>\"</wxs-extra>",
            "<wxs module=\"x\">\"</wxs invalid>\"",
            "<wxs module=\"x\">source</wxs",
        ] {
            assert!(matches!(
                parse_wxml(source),
                Err(MarkupError::UnexpectedEof {
                    context: "WXML raw text element"
                })
            ));
        }
    }

    #[test]
    fn extracts_wxml_control_flow_and_event_directives() {
        let ast = parse_wxml(
            r#"<view wx:if="{{visible}}" wx:for="{{items}}" wx:for-item="entry" wx:key="id" bindtap="onTap" />"#,
        )
        .unwrap();
        let WxmlNode::Element { directives, .. } = &ast.nodes[0] else {
            panic!("expected element")
        };
        assert_eq!(directives.if_expr.as_deref(), Some("visible"));
        assert_eq!(directives.for_expr.as_deref(), Some("items"));
        assert_eq!(directives.for_item.as_deref(), Some("entry"));
        assert_eq!(directives.for_key.as_deref(), Some("id"));
        assert_eq!(directives.events.get("bindtap"), Some(&"onTap".to_owned()));
    }

    #[test]
    fn evaluates_wxml_conditionals_loops_and_interpolations() {
        let ast = parse_wxml(
            r#"<view><text wx:if="{{show}}">{{title}}</text><text wx:elif="{{fallback}}">fallback</text><text wx:else>hidden</text><view wx:for="{{items}}" wx:for-item="item"><text>{{item.name}}:{{index}}</text></view></view>"#,
        )
        .unwrap();
        let data = serde_json::json!({
            "show": false,
            "fallback": true,
            "title": "ignored",
            "items": [{"name": "a"}, {"name": "b"}]
        });
        let rendered = evaluate_wxml(&ast, &data).unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root")
        };
        assert_eq!(children.len(), 3);
        assert!(matches!(children[0], WxmlNode::Element { .. }));
        let WxmlNode::Element {
            children: first, ..
        } = &children[0]
        else {
            panic!("expected fallback text")
        };
        assert_eq!(
            first[0],
            WxmlNode::Text {
                value: "fallback".into(),
                bindings: vec![],
                lexical_origin: None,
            }
        );
        let WxmlNode::Element {
            children: loop_text,
            ..
        } = &children[1]
        else {
            panic!("expected first loop item")
        };
        let WxmlNode::Element {
            children: first_item,
            ..
        } = &loop_text[0]
        else {
            panic!("expected loop text element")
        };
        assert_eq!(
            first_item[0],
            WxmlNode::Text {
                value: "a:0".into(),
                bindings: vec!["index".into(), "item.name".into()],
                lexical_origin: None,
            }
        );
    }

    #[test]
    fn evaluates_wxml_member_length_index_arithmetic_and_ternary() {
        let ast = parse_wxml(
            r#"<view wx:if="{{items.length > 1 && count + 2 === 5}}"><text>{{items[1].name}}/{{ok ? 'yes' : 'no'}}</text></view>"#,
        )
        .unwrap();
        let data = serde_json::json!({
            "items": [{"name": "first"}, {"name": "second"}],
            "count": 3,
            "ok": true
        });
        let rendered = evaluate_wxml(&ast, &data).unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root")
        };
        let WxmlNode::Element { children: text, .. } = &children[0] else {
            panic!("expected text element")
        };
        assert_eq!(
            text[0],
            WxmlNode::Text {
                value: "second/yes".into(),
                bindings: vec!["items[1].name".into(), "ok ? 'yes' : 'no'".into(),],
                lexical_origin: None,
            }
        );
    }

    #[test]
    fn evaluates_dynamic_wxml_member_indices_and_nested_brackets() {
        let ast = parse_wxml(
            r#"<view><text>{{items[index].name}}/{{lookup[key]}}/{{matrix[row][column]}}</text></view>"#,
        )
        .unwrap();
        let rendered = evaluate_wxml(
            &ast,
            &serde_json::json!({
                "index": 1,
                "items": [{"name": "first"}, {"name": "second"}],
                "key": "selected",
                "lookup": {"selected": "mapped"},
                "row": 0,
                "column": 1,
                "matrix": [["a", "b"], ["c", "d"]]
            }),
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root element")
        };
        let WxmlNode::Element { children: text, .. } = &children[0] else {
            panic!("expected text element")
        };
        assert_eq!(
            text[0],
            WxmlNode::Text {
                value: "second/mapped/b".into(),
                bindings: vec![
                    "items[index].name".into(),
                    "lookup[key]".into(),
                    "matrix[row][column]".into(),
                ],
                lexical_origin: None,
            }
        );
    }

    #[test]
    fn dynamic_wxml_member_index_reports_empty_and_unterminated_access() {
        let empty = parse_wxml("<text>{{items[]}}</text>").unwrap();
        let error = evaluate_wxml(&empty, &serde_json::json!({"items": []})).unwrap_err();
        assert!(matches!(
            error,
            MarkupError::InvalidSyntax { message, .. }
                if message == "WXML member index cannot be empty"
        ));

        let unterminated = parse_wxml("<text>{{items[index}}</text>").unwrap();
        let error = evaluate_wxml(&unterminated, &serde_json::json!({"items": [], "index": 0}))
            .unwrap_err();
        assert!(matches!(
            error,
            MarkupError::InvalidSyntax { message, .. }
                if message == "unterminated WXML member index"
        ));
    }

    #[test]
    fn evaluates_parenthesized_indices_nested_conditionals_and_object_keys() {
        let ast = parse_wxml(
            r#"<view><text>{{items[(index + 1)].name}}/{{lookup['key-' + suffix]}}/{{ready ? (count >= 2 ? 'many' : 'few') : 'off'}}/{{(count + 1) * 2}}</text></view>"#,
        )
        .unwrap();
        let rendered = evaluate_wxml(
            &ast,
            &serde_json::json!({
                "index": 0,
                "items": [{"name": "first"}, {"name": "second"}],
                "lookup": {"key-selected": "mapped"},
                "suffix": "selected",
                "ready": true,
                "count": 2
            }),
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root element")
        };
        let WxmlNode::Element { children: text, .. } = &children[0] else {
            panic!("expected text element")
        };
        assert_eq!(
            text[0],
            WxmlNode::Text {
                value: "second/mapped/many/6".into(),
                bindings: vec![
                    "(count + 1) * 2".into(),
                    "items[(index + 1)].name".into(),
                    "lookup['key-' + suffix]".into(),
                    "ready ? (count >= 2 ? 'many' : 'few') : 'off'".into(),
                ],
                lexical_origin: None,
            }
        );
    }

    #[test]
    fn rejects_unbalanced_parenthesized_wxml_expression_structurally() {
        let ast = parse_wxml("<text>{{items[(index + 1]}}</text>").unwrap();
        let error = evaluate_wxml(&ast, &serde_json::json!({"items": [], "index": 0}))
            .expect_err("unbalanced member expression must fail");
        assert!(matches!(error, MarkupError::InvalidSyntax { .. }));
    }

    #[test]
    fn preserves_values_for_logical_binding_expressions() {
        let ast = parse_wxml(
            r#"<view><text>{{title || 'Untitled'}}</text><text>{{ready && title}}</text><text>{{missing && title}}</text></view>"#,
        )
        .unwrap();
        let rendered = evaluate_wxml(
            &ast,
            &serde_json::json!({"title": "Hello", "ready": true, "missing": false}),
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root")
        };
        let values = children
            .iter()
            .map(|node| {
                let WxmlNode::Element { children, .. } = node else {
                    panic!("expected text element")
                };
                let WxmlNode::Text { value, .. } = &children[0] else {
                    panic!("expected text node")
                };
                value.as_str()
            })
            .collect::<Vec<_>>();
        assert_eq!(values, vec!["Hello", "Hello", "false"]);
    }

    #[test]
    fn evaluates_wx_key_for_object_identity_and_reordered_arrays() {
        let ast = parse_wxml(
            r#"<view wx:for="{{items}}" wx:for-item="item" wx:key="id"><text>{{item.label}}</text></view>"#,
        )
        .unwrap();
        let first = evaluate_wxml(
            &ast,
            &serde_json::json!({
                "items": [
                    {"id": "a", "label": "first"},
                    {"id": "b", "label": "second"}
                ]
            }),
        )
        .unwrap();
        let second = evaluate_wxml(
            &ast,
            &serde_json::json!({
                "items": [
                    {"id": "b", "label": "second"},
                    {"id": "a", "label": "first"}
                ]
            }),
        )
        .unwrap();
        let keys = |ast: &WxmlAst| {
            ast.nodes
                .iter()
                .map(|node| match node {
                    WxmlNode::Element { key, .. } => key.clone(),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&first), vec![Some("a".into()), Some("b".into())]);
        assert_eq!(keys(&second), vec![Some("b".into()), Some("a".into())]);
    }

    #[test]
    fn missing_wx_key_property_keeps_index_identity() {
        let ast = parse_wxml(
            r#"<view wx:for="{{items}}" wx:key="this"><text>{{item.name}}</text></view>"#,
        )
        .unwrap();
        let evaluated = evaluate_wxml(
            &ast,
            &serde_json::json!({
                "items": [{"name": "a"}, {"name": "b"}, {"this": "kept"}]
            }),
        )
        .unwrap();
        let keys = evaluated
            .nodes
            .iter()
            .map(|node| match node {
                WxmlNode::Element { key, .. } => key.clone(),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(keys, vec![None, None, Some("kept".into())]);
    }

    #[test]
    fn evaluates_wx_key_star_this_for_primitive_items_and_normalizes_mustache() {
        let ast =
            parse_wxml(r#"<text wx:for="{{items}}" wx:key="{{*this}}">{{item}}</text>"#).unwrap();
        let WxmlNode::Element { directives, .. } = &ast.nodes[0] else {
            panic!("expected element")
        };
        assert_eq!(directives.for_key.as_deref(), Some("*this"));
        let rendered =
            evaluate_wxml(&ast, &serde_json::json!({"items": ["alpha", "beta"]})).unwrap();
        let keys = rendered
            .nodes
            .iter()
            .map(|node| match node {
                WxmlNode::Element { key, .. } => key.clone(),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(keys, vec![Some("alpha".into()), Some("beta".into())]);
    }

    #[test]
    fn conditional_chain_ignores_formatting_separators() {
        let ast = parse_wxml(
            "<view><text wx:if=\"{{show}}\">if</text>\n  <!-- branch -->\n  <text wx:else>else</text></view>",
        )
        .unwrap();
        let rendered = evaluate_wxml(&ast, &serde_json::json!({"show": false})).unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root")
        };
        assert!(children.iter().any(|node| {
            matches!(
                node,
                WxmlNode::Element { children, .. }
                    if matches!(children.first(), Some(WxmlNode::Text { value, .. }) if value == "else")
            )
        }));
        assert!(!children.iter().any(|node| {
            matches!(
                node,
                WxmlNode::Element { children, .. }
                    if matches!(children.first(), Some(WxmlNode::Text { value, .. }) if value == "if")
            )
        }));
    }

    #[test]
    fn resolves_wxml_include_and_named_template_calls() {
        let ast = parse_wxml(
            r#"<view><include src="partials/item.wxml"/><import src="template:rows.wxml"/><template is="{{which}}"/></view>"#,
        )
        .unwrap();
        let partial = parse_wxml(r#"<text>{{label}}</text>"#).unwrap();
        let named =
            parse_wxml(r#"<template name="row"><text>{{label}} row</text></template>"#).unwrap();
        let mut templates = BTreeMap::new();
        templates.insert("partials/item.wxml".into(), partial);
        templates.insert("template:rows.wxml".into(), named);
        let rendered = evaluate_wxml_with_templates(
            &ast,
            &serde_json::json!({"label": "first", "which": "row"}),
            &templates,
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root")
        };
        assert_eq!(children.len(), 2);
        assert!(matches!(children[0], WxmlNode::Element { .. }));
        let WxmlNode::Element { children: row, .. } = &children[1] else {
            panic!("expected template expansion")
        };
        assert_eq!(
            row[0],
            WxmlNode::Text {
                value: "first row".into(),
                bindings: vec!["label".into()],
                lexical_origin: Some(WxmlLexicalOrigin::from_document("rows.wxml").unwrap()),
            }
        );
    }

    #[test]
    fn resolves_imported_templates_without_rendering_import_nodes() {
        let ast = parse_wxml(
            r#"<view><import src="partials/templates.wxml"/><template is="row" data="{{item}}"/></view>"#,
        )
        .unwrap();
        let imported =
            parse_wxml(r#"<template name="row"><text class="row">{{name}}</text></template>"#)
                .unwrap();
        let templates = BTreeMap::from([("partials/templates.wxml".into(), imported)]);
        let rendered = evaluate_wxml_with_templates(
            &ast,
            &serde_json::json!({"item": {"name": "from-import"}}),
            &templates,
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root")
        };
        assert_eq!(children.len(), 1, "import declarations must not render");
        let WxmlNode::Element { children: row, .. } = &children[0] else {
            panic!("expected imported template output")
        };
        assert_eq!(
            row[0],
            WxmlNode::Text {
                value: "from-import".into(),
                bindings: vec!["name".into()],
                lexical_origin: Some(
                    WxmlLexicalOrigin::from_document("partials/templates.wxml").unwrap()
                ),
            }
        );
    }

    #[test]
    fn resolves_nested_imports_relative_to_declaring_wxml_file() {
        let root = parse_wxml(
            r#"<view><import src="pages/shared/templates.wxml"/><template is="row"/></view>"#,
        )
        .unwrap();
        let shared = parse_wxml(r#"<import src="./partials/rows.wxml"/>"#).unwrap();
        let rows = parse_wxml(r#"<template name="row"><text>{{label}}</text></template>"#).unwrap();
        let templates = BTreeMap::from([
            ("pages/shared/templates.wxml".into(), shared),
            ("pages/shared/partials/rows.wxml".into(), rows),
        ]);

        let rendered = evaluate_wxml_with_templates(
            &root,
            &serde_json::json!({"label": "nested"}),
            &templates,
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root element")
        };
        let WxmlNode::Element { children: row, .. } = &children[0] else {
            panic!("expected imported template output")
        };
        assert_eq!(
            row[0],
            WxmlNode::Text {
                value: "nested".into(),
                bindings: vec!["label".into()],
                lexical_origin: Some(
                    WxmlLexicalOrigin::from_document("pages/shared/partials/rows.wxml").unwrap()
                ),
            }
        );
    }

    #[test]
    fn resolves_nested_includes_relative_to_declaring_wxml_file() {
        let root =
            parse_wxml(r#"<view><include src="pages/shared/wrapper.wxml"/></view>"#).unwrap();
        let wrapper = parse_wxml(r#"<include src="./partials/item.wxml"/>"#).unwrap();
        let item = parse_wxml(r#"<text>{{label}}</text>"#).unwrap();
        let templates = BTreeMap::from([
            ("pages/shared/wrapper.wxml".into(), wrapper),
            ("pages/shared/partials/item.wxml".into(), item),
        ]);

        let rendered = evaluate_wxml_with_templates(
            &root,
            &serde_json::json!({"label": "included"}),
            &templates,
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root element")
        };
        let WxmlNode::Element { children: item, .. } = &children[0] else {
            panic!("expected included element")
        };
        assert_eq!(
            item[0],
            WxmlNode::Text {
                value: "included".into(),
                bindings: vec!["label".into()],
                lexical_origin: Some(
                    WxmlLexicalOrigin::from_document("pages/shared/partials/item.wxml").unwrap()
                ),
            }
        );
    }

    #[test]
    fn resolves_root_relative_import_when_source_path_is_supplied() {
        let root =
            parse_wxml(r#"<view><include src="../shared/partials/item.wxml"/></view>"#).unwrap();
        let item = parse_wxml(r#"<text>{{label}}</text>"#).unwrap();
        let templates = BTreeMap::from([("pages/shared/partials/item.wxml".into(), item)]);

        let rendered = evaluate_wxml_with_templates_from_source(
            &root,
            &serde_json::json!({"label": "root-relative"}),
            &templates,
            Some("pages/index/index.wxml"),
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root element")
        };
        let WxmlNode::Element { children: item, .. } = &children[0] else {
            panic!("expected included element")
        };
        assert_eq!(
            item[0],
            WxmlNode::Text {
                value: "root-relative".into(),
                bindings: vec!["label".into()],
                lexical_origin: Some(
                    WxmlLexicalOrigin::from_document("pages/shared/partials/item.wxml").unwrap()
                ),
            }
        );
    }

    #[test]
    fn resolves_relative_include_inside_imported_named_template() {
        let root = parse_wxml(
            r#"<view><import src="pages/shared/templates.wxml"/><template is="row"/></view>"#,
        )
        .unwrap();
        let shared =
            parse_wxml(r#"<template name="row"><include src="./partials/item.wxml"/></template>"#)
                .unwrap();
        let item = parse_wxml(r#"<text>{{label}}</text>"#).unwrap();
        let templates = BTreeMap::from([
            ("pages/shared/templates.wxml".into(), shared),
            ("pages/shared/partials/item.wxml".into(), item),
        ]);

        let rendered = evaluate_wxml_with_templates(
            &root,
            &serde_json::json!({"label": "template-include"}),
            &templates,
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root element")
        };
        let WxmlNode::Element { children: item, .. } = &children[0] else {
            panic!("expected named template output")
        };
        assert_eq!(
            item[0],
            WxmlNode::Text {
                value: "template-include".into(),
                bindings: vec!["label".into()],
                lexical_origin: Some(
                    WxmlLexicalOrigin::from_document("pages/shared/partials/item.wxml").unwrap()
                ),
            }
        );
    }

    #[test]
    fn does_not_expose_unimported_template_blob_to_wxml_scope() {
        let ast = parse_wxml(r#"<view><template is="private"/></view>"#).unwrap();
        let unrelated =
            parse_wxml(r#"<template name="private"><text>secret</text></template>"#).unwrap();
        let templates = BTreeMap::from([("pages/other.wxml".into(), unrelated)]);
        let error = evaluate_wxml_with_templates(&ast, &Value::Null, &templates).unwrap_err();
        assert!(matches!(
            error,
            MarkupError::InvalidSyntax { message, .. }
                if message == "WXML template target not found: private"
        ));
    }

    #[test]
    fn include_makes_named_template_declarations_visible_without_import() {
        let ast = parse_wxml(
            r#"<view><include src="partials/definitions.wxml"/><template is="row"/></view>"#,
        )
        .unwrap();
        let included =
            parse_wxml(r#"<template name="row"><text>from-include</text></template>"#).unwrap();
        let templates = BTreeMap::from([("partials/definitions.wxml".into(), included)]);
        let rendered = evaluate_wxml_with_templates(&ast, &Value::Null, &templates).unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root element")
        };
        assert_eq!(
            children.len(),
            1,
            "include declaration itself is not rendered"
        );
        let WxmlNode::Element { children: row, .. } = &children[0] else {
            panic!("expected template output element")
        };
        assert!(matches!(
            row.first(),
            Some(WxmlNode::Text { value, .. }) if value == "from-include"
        ));
    }

    #[test]
    fn rejects_recursive_wxml_include_definition_graph() {
        let ast = parse_wxml(r#"<view><include src="a.wxml"/></view>"#).unwrap();
        let a = parse_wxml(r#"<include src="b.wxml"/>"#).unwrap();
        let b = parse_wxml(r#"<include src="a.wxml"/>"#).unwrap();
        let templates = BTreeMap::from([("a.wxml".into(), a), ("b.wxml".into(), b)]);
        let error = evaluate_wxml_with_templates(&ast, &Value::Null, &templates).unwrap_err();
        assert!(matches!(
            error,
            MarkupError::InvalidSyntax { message, .. }
                if message == "WXML include cycle detected at a.wxml"
        ));
    }

    #[test]
    fn import_cycle_detection_canonicalizes_manifest_template_aliases() {
        let ast = parse_wxml(r#"<view><import src="a.wxml"/></view>"#).unwrap();
        let a = parse_wxml(r#"<import src="template:a.wxml"/>"#).unwrap();
        let templates =
            BTreeMap::from([("a.wxml".into(), a.clone()), ("template:a.wxml".into(), a)]);
        let error = evaluate_wxml_with_templates(&ast, &Value::Null, &templates).unwrap_err();
        assert!(matches!(
            error,
            MarkupError::InvalidSyntax { message, .. }
                if message == "WXML import cycle detected at template:a.wxml"
        ));
    }

    #[test]
    fn rejects_missing_and_cyclic_wxml_imports() {
        let missing = parse_wxml(r#"<view><import src="missing.wxml"/></view>"#).unwrap();
        let error =
            evaluate_wxml_with_templates(&missing, &Value::Null, &BTreeMap::new()).unwrap_err();
        assert!(matches!(
            error,
            MarkupError::InvalidSyntax { message, .. }
                if message == "WXML import target not found: missing.wxml"
        ));

        let root = parse_wxml(r#"<view><import src="a.wxml"/></view>"#).unwrap();
        let a = parse_wxml(r#"<import src="./b.wxml"/>"#).unwrap();
        let b = parse_wxml(r#"<import src="a.wxml"/>"#).unwrap();
        let templates = BTreeMap::from([("a.wxml".into(), a), ("b.wxml".into(), b)]);
        let error = evaluate_wxml_with_templates(&root, &Value::Null, &templates).unwrap_err();
        assert!(matches!(
            error,
            MarkupError::InvalidSyntax { message, .. }
                if message == "WXML import cycle detected at a.wxml"
        ));
    }

    #[test]
    fn named_template_data_uses_passed_object_scope_for_bindings_and_control_flow() {
        let ast = parse_wxml(
            r#"<view><template is="row" data="{{item}}"/><template is="row" data="{{...item}}"/><template name="row"><text wx:if="{{enabled}}">{{name}}/{{outer}}</text></template></view>"#,
        )
        .unwrap();
        let rendered = evaluate_wxml_with_templates(
            &ast,
            &serde_json::json!({
                "outer": "caller",
                "item": {"name": "passed", "enabled": true}
            }),
            &BTreeMap::new(),
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root")
        };
        assert_eq!(children.len(), 2);
        for child in children {
            let WxmlNode::Element {
                tag,
                directives,
                children,
                ..
            } = child
            else {
                panic!("expected template output element")
            };
            assert_eq!(tag, "text");
            assert!(directives.if_expr.is_none());
            assert_eq!(
                children[0],
                WxmlNode::Text {
                    value: "passed/caller".into(),
                    bindings: vec!["name".into(), "outer".into()],
                    lexical_origin: None,
                }
            );
        }
    }

    #[test]
    fn named_template_data_supports_object_members_and_spreads() {
        let ast = parse_wxml(
            r#"<view><template is="row" data="{{ label: title, ...item }}"/><template name="row"><text>{{label}}/{{name}}</text></template></view>"#,
        )
        .unwrap();
        let rendered = evaluate_wxml_with_templates(
            &ast,
            &serde_json::json!({
                "title": "computed",
                "item": {"name": "spread"}
            }),
            &BTreeMap::new(),
        )
        .unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root")
        };
        let WxmlNode::Element { children, .. } = &children[0] else {
            panic!("expected template output element")
        };
        assert_eq!(
            children[0],
            WxmlNode::Text {
                value: "computed/spread".into(),
                bindings: vec!["label".into(), "name".into()],
                lexical_origin: None,
            }
        );
    }

    #[test]
    fn named_template_data_rejects_non_object_values() {
        let ast = parse_wxml(
            r#"<view><template is="row" data="{{value}}"/><template name="row"><text /></template></view>"#,
        )
        .unwrap();
        let error =
            evaluate_wxml_with_templates(&ast, &serde_json::json!({"value": 42}), &BTreeMap::new())
                .unwrap_err();
        assert!(matches!(
            error,
            MarkupError::InvalidSyntax { message, .. }
                if message == "WXML template data must evaluate to an object"
        ));
    }

    #[test]
    fn projects_default_slot_children_and_renders_fallback() {
        let component = parse_wxml(
            r#"<view class="shell"><slot><text class="fallback">fallback</text></slot></view>"#,
        )
        .unwrap();
        let empty = project_wxml_slots(&component, &[]).unwrap();
        let WxmlNode::Element { children, .. } = &empty.nodes[0] else {
            panic!("expected component root")
        };
        assert_eq!(children.len(), 1);
        let WxmlNode::Element {
            tag,
            attrs,
            children,
            ..
        } = &children[0]
        else {
            panic!("expected fallback element")
        };
        assert_eq!(tag, "text");
        assert_eq!(attrs.get("class"), Some(&"fallback".to_owned()));
        assert_eq!(
            children[0],
            WxmlNode::Text {
                value: "fallback".into(),
                bindings: vec![],
                lexical_origin: None,
            }
        );

        let light = parse_wxml(r#"<text>projected</text>"#).unwrap();
        let projected = project_wxml_slots(&component, &light.nodes).unwrap();
        let WxmlNode::Element { children, .. } = &projected.nodes[0] else {
            panic!("expected component root")
        };
        assert_eq!(children.len(), 1);
        let WxmlNode::Element {
            attrs, children, ..
        } = &children[0]
        else {
            panic!("expected projected element")
        };
        assert!(!attrs.contains_key("slot"));
        assert_eq!(
            children[0],
            WxmlNode::Text {
                value: "projected".into(),
                bindings: vec![],
                lexical_origin: None,
            }
        );
    }

    #[test]
    fn projects_named_slots_and_honors_multiple_slots_option() {
        let component = parse_wxml(
            r#"<view><slot name="header"><text>header fallback</text></slot><slot><text>default fallback</text></slot></view>"#,
        )
        .unwrap();
        let light = parse_wxml(r#"<text slot="header">H</text><text>D</text>"#).unwrap();

        let named = project_wxml_slots(&component, &light.nodes).unwrap();
        let WxmlNode::Element { children, .. } = &named.nodes[0] else {
            panic!("expected component root")
        };
        assert_eq!(children.len(), 2);
        assert_eq!(text_value(&children[0]), Some("H"));
        assert_eq!(text_value(&children[1]), Some("D"));

        let single = project_wxml_slots_with_options(&component, &light.nodes, false).unwrap();
        let WxmlNode::Element { children, .. } = &single.nodes[0] else {
            panic!("expected component root")
        };
        // Named content is treated as ordinary default-slot content when the
        // component does not opt into multiple slots; the named outlet keeps
        // its fallback tree.
        assert_eq!(text_value(&children[0]), Some("header fallback"));
        assert_eq!(text_value(&children[1]), Some("H"));
        assert_eq!(text_value(&children[2]), Some("D"));
    }

    #[test]
    fn nested_slots_are_projected_inside_fallback_wrappers() {
        let component = parse_wxml(
            r#"<view><slot name="header"><view class="fallback"><slot>inner fallback</slot></view></slot></view>"#,
        )
        .unwrap();
        let light = parse_wxml(r#"<text>inner content</text>"#).unwrap();
        let projected = project_wxml_slots(&component, &light.nodes).unwrap();
        let WxmlNode::Element { children, .. } = &projected.nodes[0] else {
            panic!("expected component root")
        };
        let WxmlNode::Element { children, .. } = &children[0] else {
            panic!("expected fallback wrapper")
        };
        assert_eq!(text_value(&children[0]), Some("inner content"));
    }

    fn text_value(node: &WxmlNode) -> Option<&str> {
        let WxmlNode::Element { children, .. } = node else {
            return None;
        };
        match children.first() {
            Some(WxmlNode::Text { value, .. }) => Some(value.as_str()),
            _ => None,
        }
    }

    #[test]
    fn rejects_mismatched_wxml_closing_tag() {
        assert!(matches!(
            parse_wxml("<view><text></view>"),
            Err(MarkupError::MismatchedClosing { .. })
        ));
    }

    #[test]
    fn accepts_paired_native_control_tags() {
        let ast = parse_wxml("<view><image></image><icon></icon></view>").unwrap();
        let WxmlNode::Element { children, .. } = &ast.nodes[0] else {
            panic!("expected view element")
        };
        assert_eq!(children.len(), 2);
    }

    #[test]
    fn button_is_a_container_and_preserves_nested_wxml_content() {
        let ast = parse_wxml(r#"<button bindtap="onTap"><text>{{label}}</text></button>"#).unwrap();
        let WxmlNode::Element {
            tag,
            children,
            directives,
            ..
        } = &ast.nodes[0]
        else {
            panic!("expected button element")
        };
        assert_eq!(tag, "button");
        assert_eq!(directives.events.get("bindtap"), Some(&"onTap".to_owned()));
        assert_eq!(children.len(), 1);
        let WxmlNode::Element { tag, children, .. } = &children[0] else {
            panic!("expected nested button content")
        };
        assert_eq!(tag, "text");
        assert_eq!(
            children[0],
            WxmlNode::Text {
                value: "{{label}}".into(),
                bindings: vec!["label".into()],
                lexical_origin: None,
            }
        );
    }



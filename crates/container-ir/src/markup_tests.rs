use super::*;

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
        "../../../tools/container-manifest/test/fixtures/wxml-wxs-raw-v1.json"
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
    let error =
        evaluate_wxml(&unterminated, &serde_json::json!({"items": [], "index": 0})).unwrap_err();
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
fn evaluates_wx_key_star_this_for_primitive_items_and_normalizes_mustache() {
    let ast = parse_wxml(r#"<text wx:for="{{items}}" wx:key="{{*this}}">{{item}}</text>"#).unwrap();
    let WxmlNode::Element { directives, .. } = &ast.nodes[0] else {
        panic!("expected element")
    };
    assert_eq!(directives.for_key.as_deref(), Some("*this"));
    let rendered = evaluate_wxml(&ast, &serde_json::json!({"items": ["alpha", "beta"]})).unwrap();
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
        parse_wxml(r#"<template name="row"><text class="row">{{name}}</text></template>"#).unwrap();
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

    let rendered =
        evaluate_wxml_with_templates(&root, &serde_json::json!({"label": "nested"}), &templates)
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
    let root = parse_wxml(r#"<view><include src="pages/shared/wrapper.wxml"/></view>"#).unwrap();
    let wrapper = parse_wxml(r#"<include src="./partials/item.wxml"/>"#).unwrap();
    let item = parse_wxml(r#"<text>{{label}}</text>"#).unwrap();
    let templates = BTreeMap::from([
        ("pages/shared/wrapper.wxml".into(), wrapper),
        ("pages/shared/partials/item.wxml".into(), item),
    ]);

    let rendered =
        evaluate_wxml_with_templates(&root, &serde_json::json!({"label": "included"}), &templates)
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
    let root = parse_wxml(r#"<view><include src="../shared/partials/item.wxml"/></view>"#).unwrap();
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
    let templates = BTreeMap::from([("a.wxml".into(), a.clone()), ("template:a.wxml".into(), a)]);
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
    let error = evaluate_wxml_with_templates(&missing, &Value::Null, &BTreeMap::new()).unwrap_err();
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

#[test]
fn parses_wxss_selectors_declarations_and_nested_at_rules() {
    let ir = parse_wxss("@import './base.wxss'; .card, #hero { color: red !important; padding: 2px; } @media (width > 1px) { .card { display: block; } }").unwrap();
    assert_eq!(ir.version, 2);
    assert!(ir.imports.is_empty());
    assert_eq!(
        ir.rules[0].at_rule.as_deref(),
        Some("@import './base.wxss'")
    );
    assert_eq!(ir.rules[1].selectors, vec![".card", "#hero"]);
    assert_eq!(ir.rules[1].declarations[0].property, "color");
    assert!(ir.rules[1].declarations[0].important);
    assert_eq!(ir.rules[2].at_rule.as_deref(), Some("@media (width > 1px)"));
    assert_eq!(ir.rules[2].nested[0].selectors, vec![".card"]);
}

#[test]
fn rejects_unterminated_wxss_comment_and_preserves_escaped_quotes() {
    assert!(matches!(
        parse_wxss("/* missing"),
        Err(MarkupError::UnexpectedEof {
            context: "WXSS comment"
        })
    ));
    let ir = parse_wxss(r#".icon { content: "a\"b"; }"#).unwrap();
    assert_eq!(ir.rules[0].declarations[0].value, r#""a\"b""#);
}

#[test]
fn converts_wxss_lengths_using_viewport_and_resolves_cascade() {
    let rpx = parse_wxss_length("375rpx").unwrap();
    assert_eq!(rpx.unit, WxssLengthUnit::Rpx);
    assert_eq!(rpx.to_px(750.0, 1334.0, 16.0), Some(375.0));
    let rem = parse_wxss_length("1.5rem").unwrap();
    assert_eq!(rem.to_px(750.0, 1334.0, 16.0), Some(24.0));
    let ir = parse_wxss("view { color: red; padding: 2rpx; } .card { color: blue; } #hero { color: green !important; }").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), Some("hero"), &["card"]);
    assert_eq!(style["color"].value, "green");
    assert!(style["color"].important);
    assert_eq!(style["padding"].value, "2rpx");
    assert!(matches_wxss_selector(
        "view.card",
        Some("view"),
        None,
        &["card"]
    ));
    assert!(!matches_wxss_selector(
        "view .card",
        Some("view"),
        None,
        &["card"]
    ));
}

#[test]
fn invalid_text_values_do_not_erase_valid_cascade_even_when_important() {
    for (property, valid, invalid_values) in [
        ("opacity", "50%", ["50 %", "1px", "normal", "calc()"]),
        ("font-size", "13px", ["1 px", "-1px", "12", "garbage(12px)"]),
        (
            "line-height",
            "1.5",
            ["1 px", "-1", "medium", "garbage(12px)"],
        ),
    ] {
        for invalid in invalid_values {
            let ir = parse_wxss(&format!(
                ".card {{{property}: {valid}}} #hero {{{property}: {invalid} !important}}"
            ))
            .unwrap();
            assert_eq!(
                ir.rules[1].declarations[0].value, invalid,
                "raw source must remain available in the IR"
            );
            let style = resolve_wxss_style(&ir, Some("view"), Some("hero"), &["card"]);
            assert_eq!(style[property].value, valid, "{property}: {invalid}");
            assert!(!style[property].important);

            let ir = parse_wxss(&format!(
                ".card {{{property}: {valid} !important; {property}: {invalid} !important}}"
            ))
            .unwrap();
            let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
            assert_eq!(style[property].value, valid, "{property}: {invalid}");
            assert!(style[property].important);
        }
    }
}

#[test]
fn text_cascade_validates_inline_and_retains_unsupported_winners() {
    let ir = parse_wxss(".card {font-size: 13px; line-height: 1.5}").unwrap();
    let current = WxssSelectorNode {
        tag: Some("view".into()),
        id: None,
        classes: vec!["card".into()],
        child_index: None,
        sibling_count: None,
    };
    let inline = parse_inline_wxss("font-size: 1 px !important; line-height: -1 !important");
    let style = resolve_wxss_style_for_node_with_inline(&ir, &current, &[], &inline);
    assert_eq!(style["font-size"].value, "13px");
    assert_eq!(style["line-height"].value, "1.5");

    let inline = parse_inline_wxss("font-size: calc(1em + 2px); line-height: var(--line)");
    let style = resolve_wxss_style_for_node_with_inline(&ir, &current, &[], &inline);
    assert_eq!(style["font-size"].value, "calc(1em + 2px)");
    assert_eq!(style["line-height"].value, "var(--line)");

    let ir = parse_wxss(
            ".card {font-size: 13px; font-size: revert !important; line-height: 1.5; line-height: calc(1em + 2px) !important}",
        ).unwrap();
    let style = resolve_wxss_style_for_node_with_inline(&ir, &current, &[], &[]);
    assert_eq!(style["font-size"].value, "revert");
    assert_eq!(style["line-height"].value, "calc(1em + 2px)");
    assert!(style["font-size"].important);
    assert!(style["line-height"].important);
}

#[test]
fn text_flow_cascade_discards_invalid_important_values_before_comparison() {
    let current = WxssSelectorNode {
        tag: Some("view".into()),
        id: Some("hero".into()),
        classes: vec!["card".into()],
        child_index: None,
        sibling_count: None,
    };
    for (property, valid, invalid, unimplemented) in [
        ("white-space", "pre-wrap", "pre wrap", "preserve nowrap"),
        (
            "word-break",
            "keep-all",
            "break-all keep-all",
            "auto-phrase",
        ),
        ("text-align", "center", "center right", "justify"),
        ("direction", "ltr", "left", "rtl"),
        ("unicode-bidi", "normal", "normal isolate", "isolate"),
    ] {
        let ir = parse_wxss(&format!(
            ".card {{{property}:{valid}}} #hero {{{property}:{invalid}!important}}"
        ))
        .unwrap();
        assert_eq!(
            ir.rules[1].declarations[0].value, invalid,
            "raw IR is lossless"
        );
        let inline = parse_inline_wxss(&format!("{property}:{invalid}!important"));
        let style = resolve_wxss_style_for_node_with_inline(&ir, &current, &[], &inline);
        assert_eq!(style[property].value, valid, "invalid {property}");
        assert!(!style[property].important);
        let inline = parse_inline_wxss(&format!("{property}:{unimplemented}!important"));
        let style = resolve_wxss_style_for_node_with_inline(&ir, &current, &[], &inline);
        assert_eq!(
            style[property].value, unimplemented,
            "unsupported {property} must win"
        );
        assert!(style[property].important);
        let inline = parse_inline_wxss(&format!("{property}:var(--flow, {valid})!important"));
        let style = resolve_wxss_style_for_node_with_inline(&ir, &current, &[], &inline);
        assert_eq!(style[property].value, format!("var(--flow, {valid})"));
    }
}

#[test]
fn font_shorthand_resets_longhands_and_preserves_explicit_unsupported_marker() {
    let ir = parse_wxss(r#".card {font-weight: bold; font-size-adjust: 2; line-height: 3; font: italic small-caps 700 condensed 12px/1.5 "My Font", sans-serif}"#).unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    for (property, value) in [
        ("font-style", "italic"),
        ("font-variant", "small-caps"),
        ("font-weight", "700"),
        ("font-stretch", "condensed"),
        ("font-size", "12px"),
        ("line-height", "1.5"),
        ("font-family", "\"My Font\", sans-serif"),
        ("font-size-adjust", "none"),
    ] {
        assert_eq!(style[property].value, value, "{property}");
    }
    assert!(
        style.contains_key("font"),
        "runtime must explicitly reject unimplemented shorthand semantics"
    );
    let ir =
        parse_wxss(".card {font: 12px serif !important; font-size: 24px; line-height: 2}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["font-size"].value, "12px");
    assert_eq!(style["line-height"].value, "normal");
    assert!(style["font-size"].important);
    let ir = parse_wxss(".card {font: 12px serif; font-size: 24px; line-height: 2}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["font-size"].value, "24px");
    assert_eq!(style["line-height"].value, "2");
    for value in [
        "caption",
        "var(--font)",
        "italic var(--font)",
        "12px/var(--line) serif",
    ] {
        let ir = parse_wxss(&format!(".card {{font: {value}}}")).unwrap();
        assert_eq!(
            resolve_wxss_style(&ir, Some("view"), None, &["card"])["font"].value,
            value
        );
    }
}

#[test]
fn invalid_font_shorthands_and_functions_do_not_enter_the_cascade() {
    for value in [
        "12px",
        "12 serif",
        "-1px serif",
        "italic italic 12px serif",
        "12px/garbage serif",
        "12px/1.5 123",
        "12px 'A'B",
        "12px/var(12) serif",
        "var(12)",
        "normal normal normal normal italic 12px serif",
        "1. 12px serif",
        "1.e2 12px serif",
    ] {
        let ir = parse_wxss(&format!(
            ".card {{font-size: 13px; line-height: 1.2; font: {value} !important}}"
        ))
        .unwrap();
        let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
        assert!(!style.contains_key("font"), "{value}");
        assert_eq!(style["font-size"].value, "13px", "{value}");
        assert_eq!(style["line-height"].value, "1.2", "{value}");
    }
    let ir = parse_wxss(".card {font-size: 13px; font-size: calc(red) !important; line-height: 1.2; line-height: var(12) !important}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["font-size"].value, "13px");
    assert_eq!(style["line-height"].value, "1.2");
    let ir = parse_wxss(".card {font: 1e2 12px serif}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["font-weight"].value, "1e2");
}

#[test]
fn border_shorthands_reset_omitted_width_style_and_color() {
    for (source, expected) in [
        (
            "border: 7px solid red; border: blue",
            ["3px", "none", "blue"],
        ),
        (
            "border: 7px solid red; border: hidden",
            ["3px", "hidden", "currentcolor"],
        ),
        (
            "border: 7px solid red; border: thin",
            ["1px", "none", "currentcolor"],
        ),
        ("border: red medium SOLID", ["3px", "solid", "red"]),
    ] {
        let ir = parse_wxss(&format!(".card {{{source}}}")).unwrap();
        let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
        for edge in ["top", "right", "bottom", "left"] {
            for (component, value) in ["width", "style", "color"].into_iter().zip(expected) {
                assert_eq!(
                    style[&format!("border-{edge}-{component}")].value,
                    value,
                    "{source}"
                );
            }
        }
    }

    let ir = parse_wxss(".card {border: 5px hidden red; border-left: solid}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["border-left-width"].value, "3px");
    assert_eq!(style["border-left-style"].value, "solid");
    assert_eq!(style["border-left-color"].value, "currentcolor");
    assert_eq!(style["border-top-width"].value, "5px");
    assert_eq!(style["border-top-style"].value, "hidden");
    assert_eq!(style["border-top-color"].value, "red");
}

#[test]
fn border_quads_follow_css_edge_order_without_splitting_color_functions() {
    for (value, expected) in [
        ("thin", ["1px", "1px", "1px", "1px"]),
        ("thin thick", ["1px", "5px", "1px", "5px"]),
        ("0 2rpx medium", ["0", "2rpx", "3px", "2rpx"]),
        ("1px 2rem 3vw 4vh", ["1px", "2rem", "3vw", "4vh"]),
    ] {
        let ir = parse_wxss(&format!(".card {{border-width:{value}}}")).unwrap();
        let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
        for (edge, expected) in ["top", "right", "bottom", "left"].into_iter().zip(expected) {
            assert_eq!(style[&format!("border-{edge}-width")].value, expected);
        }
    }
    let ir = parse_wxss(
            ".card {border-style:solid none hidden; border-color:rgb(1, 2, 3) rgba(4 5 6 / 50%) transparent CURRENTCOLOR}",
        )
        .unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["border-top-color"].value, "rgb(1, 2, 3)");
    assert_eq!(style["border-right-color"].value, "rgba(4 5 6 / 50%)");
    assert_eq!(style["border-bottom-color"].value, "transparent");
    assert_eq!(style["border-left-color"].value, "currentcolor");
    assert_eq!(style["border-top-style"].value, "solid");
    assert_eq!(style["border-right-style"].value, "none");
    assert_eq!(style["border-bottom-style"].value, "hidden");
    assert_eq!(style["border-left-style"].value, "none");
}

#[test]
fn invalid_border_declarations_do_not_partially_override_valid_cascade() {
    let baseline = parse_wxss(".card {border: 2px solid red}").unwrap();
    let expected = resolve_wxss_style(&baseline, Some("view"), None, &["card"]);
    for invalid in [
        "border: solid solid",
        "border: -1px solid red",
        "border: 1px 2px",
        "border: 1px solid red blue",
        "border: 10% solid red",
        "border: 3 solid red",
        "border: auto solid red",
        "border: inherit solid",
        "border: 1.px solid red",
        "border: #12 solid",
        "border: rgb(1, 2) solid",
        "border: rgba(1, 2, 3, invalid) solid",
        "border-top: 2px solid 3px",
        "border-left-width: -1px",
        "border-left-width: 1 px",
        "border-left-width: 1px 2px",
        "border-right-style: solid hidden",
        "border-bottom-color: red blue",
        "border-width: 1px 2px -3px 4px",
        "border-width: 1px 2px 3px 4px 5px",
        "border-style: solid hidden invalid",
        "border-color: blue rgb(1,2) white",
    ] {
        let ir = parse_wxss(&format!(
            ".card {{border:2px solid red; {invalid}!important}}"
        ))
        .unwrap();
        let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
        assert_eq!(style, expected, "{invalid}");
    }
}

#[test]
fn border_longhands_share_source_specificity_and_inline_important_cascade() {
    let ir = parse_wxss(".card {border-left-width:7px; border:2px solid red; border-left-width:thick; border-top:thin hidden blue}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["border-left-width"].value, "5px");
    assert_eq!(style["border-right-width"].value, "2px");
    assert_eq!(style["border-top-width"].value, "1px");
    assert_eq!(style["border-top-color"].value, "blue");

    let node = WxssSelectorNode {
        tag: Some("view".into()),
        id: Some("hero".into()),
        classes: vec!["card".into()],
        ..Default::default()
    };
    let ir = parse_wxss("#hero {border:2px solid blue} .card {border:5px hidden red}").unwrap();
    let style = resolve_wxss_style_for_node(&ir, &node, &[]);
    assert_eq!(style["border-left-width"].value, "2px");
    assert_eq!(style["border-left-color"].value, "blue");
    let inline = parse_inline_wxss("border:thin solid green");
    let style = resolve_wxss_style_for_node_with_inline(&ir, &node, &[], &inline);
    assert_eq!(style["border-left-width"].value, "1px");
    assert_eq!(style["border-left-color"].value, "green");

    let ir = parse_wxss(".card {border:5px hidden red!important}").unwrap();
    let style = resolve_wxss_style_for_node_with_inline(&ir, &node, &[], &inline);
    assert_eq!(style["border-top-width"].value, "5px");
    assert_eq!(style["border-top-style"].value, "hidden");
    let inline = parse_inline_wxss("border:thin solid green; border-top-width:medium!important; border-right-color:rgba(1, 2, 3, .5)!important");
    let style = resolve_wxss_style_for_node_with_inline(&ir, &node, &[], &inline);
    assert_eq!(style["border-top-width"].value, "3px");
    assert!(style["border-top-width"].important);
    assert_eq!(style["border-left-width"].value, "5px");
    assert_eq!(style["border-right-color"].value, "rgba(1, 2, 3, .5)");
    assert_eq!(style["border-right-style"].value, "hidden");
}

#[test]
fn border_global_keywords_expand_without_fabricating_revert_semantics() {
    for keyword in ["INITIAL", "inherit", "unset"] {
        let ir = parse_wxss(&format!(".card {{border:2px solid red; border:{keyword}}}")).unwrap();
        let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
        for edge in ["top", "right", "bottom", "left"] {
            for component in ["width", "style", "color"] {
                assert_eq!(
                    style[&format!("border-{edge}-{component}")].value,
                    keyword.to_ascii_lowercase()
                );
            }
        }
    }
    let ir = parse_wxss(".card {border:2px solid red; border-left:inherit; border-width:initial; border-top-style:unset}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["border-left-style"].value, "inherit");
    assert_eq!(style["border-left-color"].value, "inherit");
    assert_eq!(style["border-right-width"].value, "initial");
    assert_eq!(style["border-top-style"].value, "unset");
    for keyword in ["revert", "revert-layer"] {
        let ir = parse_wxss(&format!(".card {{border:2px solid red; border:{keyword}}}")).unwrap();
        let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
        assert_eq!(style["border-left-width"].value, "2px");
        assert_eq!(style["border-left-style"].value, "solid");
    }
}

#[test]
fn legal_unpainted_border_styles_are_preserved_for_explicit_renderer_rejection() {
    for value in [
        "dotted", "dashed", "double", "groove", "ridge", "inset", "outset",
    ] {
        let ir = parse_wxss(&format!(
            ".card {{border:2px solid red; border-style:{value}}}"
        ))
        .unwrap();
        let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
        for edge in ["top", "right", "bottom", "left"] {
            assert_eq!(style[&format!("border-{edge}-style")].value, value);
        }
    }
}

#[test]
fn border_tokenization_preserves_functions_and_comment_boundaries() {
    assert_eq!(
        split_wxss_value(r#"1px rgb(1, 2, 3) "quoted token" fn(nested(1 2)) escaped\ space"#),
        Some(vec![
            "1px",
            "rgb(1, 2, 3)",
            r#""quoted token""#,
            "fn(nested(1 2))",
            r"escaped\ space"
        ])
    );
    for invalid in [
        "rgb(1, 2, 3",
        "rgb(1, 2, 3))",
        "[one)",
        "trailing\\",
        "'unclosed",
    ] {
        assert!(split_wxss_value(invalid).is_none(), "{invalid}");
    }
    let ir = parse_wxss(".card {border:thin/**/solid/**/rgb(10/**/20/**/30 / 50%)}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["border-top-width"].value, "1px");
    assert_eq!(style["border-top-style"].value, "solid");
    assert_eq!(
        parse_wxss_color(&style["border-top-color"].value),
        Some([10, 20, 30, 128])
    );
}

#[test]
fn shared_rgb_color_parser_validates_legacy_modern_alpha_and_named_values() {
    for (source, expected) in [
        ("rebeccapurple", [102, 51, 153, 255]),
        ("Orange", [255, 165, 0, 255]),
        ("lightgrey", [211, 211, 211, 255]),
        ("transparent", [0, 0, 0, 0]),
        ("#1234", [17, 34, 51, 68]),
        ("#11223380", [17, 34, 51, 128]),
        ("rgb(1, 2, 3)", [1, 2, 3, 255]),
        ("rgba(10, 20, 30, .5)", [10, 20, 30, 128]),
        ("rgb(100%, 0%, 50%)", [255, 0, 128, 255]),
        ("rgb(10 20 30 / 25%)", [10, 20, 30, 64]),
        ("rgba(100% 0 50%/.5)", [255, 0, 128, 128]),
        ("rgb(-20 300 10 / 2)", [0, 255, 10, 255]),
        ("rgba(1e2, 2e1, 0, -1)", [100, 20, 0, 0]),
    ] {
        assert_eq!(parse_wxss_color(source), Some(expected), "{source}");
    }
    for invalid in [
        "#12",
        "#12345g",
        "#123456789",
        "rgb(1, 2)",
        "rgb(1, 2, 3, 4, 5)",
        "rgb(10%, 20, 30%)",
        "rgb(1 2, 3)",
        "rgb(1 2 3 / .5 / .2)",
        "rgba(1, 2, 3, NaN)",
        "rgb(inf 2 3)",
        "rgb(1. 2 3)",
        "rgb(1 2 3 /)",
        "currentcolor",
        "hsl(0 100% 50%)",
        "rgb(from red r g b)",
    ] {
        assert_eq!(parse_wxss_color(invalid), None, "{invalid}");
    }
}

#[test]
fn invalid_box_sizing_cannot_override_a_supported_value() {
    let ir = parse_wxss(".card {box-sizing:border-box; box-sizing:invalid!important}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["box-sizing"].value, "border-box");
    assert!(!style["box-sizing"].important);
    for value in ["content-box", "border-box", "initial", "inherit", "unset"] {
        let ir = parse_wxss(&format!(".card {{box-sizing:{value}}}")).unwrap();
        assert_eq!(
            resolve_wxss_style(&ir, Some("view"), None, &["card"])["box-sizing"].value,
            value
        );
    }
}

#[test]
fn invalid_foreground_colors_preserve_valid_winners_and_allow_inheritance() {
    for invalid in [
        "not-a-color",
        "#12",
        "rgb(1 2)",
        "rgb(1, 2%, 3)",
        "rgba(1,2,3,NaN)",
        "red blue",
    ] {
        let ir = parse_wxss(&format!(
            ".parent{{color:green}} .child{{color:green;color:{invalid}!important}}"
        ))
        .unwrap();
        let style = resolve_wxss_style(&ir, Some("view"), None, &["child"]);
        assert_eq!(style["color"].value, "green", "{invalid}");
        assert!(!style["color"].important, "{invalid}");

        let ir = parse_wxss(&format!(
            ".parent{{color:green}} .child{{color:{invalid}!important}}"
        ))
        .unwrap();
        assert_eq!(
            resolve_wxss_style(&ir, Some("view"), None, &["parent"])["color"].value,
            "green"
        );
        // With no winning child declaration, runtime inherits its
        // parent's green instead of parsing an invalid value as black.
        assert!(!resolve_wxss_style(&ir, Some("view"), None, &["child"]).contains_key("color"));
    }
    for value in [
        "currentcolor",
        "initial",
        "inherit",
        "unset",
        "transparent",
        "rgba(1 2 3/.5)",
    ] {
        let ir = parse_wxss(&format!(".child{{color:{value}}}")).unwrap();
        assert_eq!(
            resolve_wxss_style(&ir, Some("view"), None, &["child"])["color"].value,
            value
        );
    }
}

#[test]
fn overflow_axes_follow_source_order_and_importance_after_shorthand_expansion() {
    for (source, expected_x, expected_y, important_x, important_y) in [
            (
                "overflow-x:hidden; overflow:visible",
                "visible",
                "visible",
                false,
                false,
            ),
            (
                "overflow:hidden; overflow-x:clip; overflow-y:visible",
                "clip",
                "visible",
                false,
                false,
            ),
            ("overflow:CLIP VISIBLE", "clip", "visible", false, false),
            (
                "overflow:hidden!important; overflow-x:visible; overflow-y:visible",
                "hidden",
                "hidden",
                true,
                true,
            ),
            (
                "overflow-x:visible!important; overflow:hidden",
                "visible",
                "hidden",
                true,
                false,
            ),
            (
                "overflow:hidden; overflow:visible visible visible; overflow-x:invalid; overflow-y:hidden visible",
                "hidden",
                "hidden",
                false,
                false,
            ),
        ] {
            let ir = parse_wxss(&format!(".card {{{source}}}")).unwrap();
            let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
            assert_eq!(style["overflow-x"].value, expected_x, "{source}");
            assert_eq!(style["overflow-y"].value, expected_y, "{source}");
            assert_eq!(style["overflow-x"].important, important_x, "{source}");
            assert_eq!(style["overflow-y"].important, important_y, "{source}");
        }
}

#[test]
fn overflow_axes_share_selector_and_inline_cascade_with_other_styles() {
    let node = WxssSelectorNode {
        tag: Some("view".into()),
        id: Some("hero".into()),
        classes: vec!["card".into()],
        ..Default::default()
    };
    let ir =
        parse_wxss("#hero {overflow:clip hidden} .card {overflow-x:visible; overflow-y:visible}")
            .unwrap();
    let style = resolve_wxss_style_for_node(&ir, &node, &[]);
    assert_eq!(style["overflow-x"].value, "clip");
    assert_eq!(style["overflow-y"].value, "hidden");
    let inline = parse_inline_wxss("overflow:visible");
    let style = resolve_wxss_style_for_node_with_inline(&ir, &node, &[], &inline);
    assert_eq!(style["overflow-x"].value, "visible");
    assert_eq!(style["overflow-y"].value, "visible");

    let important = parse_wxss(".card {overflow:hidden!important}").unwrap();
    let style = resolve_wxss_style_for_node_with_inline(&important, &node, &[], &inline);
    assert_eq!(style["overflow-x"].value, "hidden");
    assert_eq!(style["overflow-y"].value, "hidden");
    let inline_important = parse_inline_wxss("overflow:clip visible!important");
    let style = resolve_wxss_style_for_node_with_inline(&important, &node, &[], &inline_important);
    assert_eq!(style["overflow-x"].value, "clip");
    assert_eq!(style["overflow-y"].value, "visible");
    assert!(style["overflow-x"].important);
    assert!(style["overflow-y"].important);
}

#[test]
fn invalid_overflow_does_not_enter_computed_style_or_override_valid_axes() {
    let ir = parse_wxss(".card {overflow:hidden; overflow:visible invalid!important}").unwrap();
    let style = resolve_wxss_style(&ir, Some("view"), None, &["card"]);
    assert_eq!(style["overflow"].value, "hidden");
    assert_eq!(style["overflow-x"].value, "hidden");
    assert_eq!(style["overflow-y"].value, "hidden");
    let ir = parse_wxss(".card {overflow:invalid; overflow-x:visible hidden}").unwrap();
    assert!(resolve_wxss_style(&ir, Some("view"), None, &["card"]).is_empty());
}

#[test]
fn resolves_structural_wxss_pseudo_classes_with_render_context() {
    let ir = parse_wxss(
            "view:first-child { color: red; } view:nth-child(2) { color: green; } view:last-child { color: blue; } view:not(.muted) { opacity: 1; }",
        )
        .unwrap();
    let first = WxssSelectorNode {
        tag: Some("view".into()),
        id: None,
        classes: vec![],
        child_index: Some(1),
        sibling_count: Some(3),
    };
    let second = WxssSelectorNode {
        child_index: Some(2),
        ..first.clone()
    };
    let last = WxssSelectorNode {
        child_index: Some(3),
        ..first.clone()
    };
    assert_eq!(
        resolve_wxss_style_for_node(&ir, &first, &[])["color"].value,
        "red"
    );
    assert_eq!(
        resolve_wxss_style_for_node(&ir, &second, &[])["color"].value,
        "green"
    );
    assert_eq!(
        resolve_wxss_style_for_node(&ir, &last, &[])["color"].value,
        "blue"
    );
    assert!(resolve_wxss_style_for_node(&ir, &first, &[]).contains_key("opacity"));

    let nested = WxssSelectorNode {
        tag: Some("text".into()),
        child_index: Some(1),
        sibling_count: Some(1),
        ..Default::default()
    };
    let parent = WxssSelectorNode {
        tag: Some("view".into()),
        child_index: Some(1),
        sibling_count: Some(1),
        ..Default::default()
    };
    assert!(matches_wxss_selector_with_ancestors(
        "view > text:first-child",
        &nested,
        &[parent]
    ));
    assert!(!matches_wxss_selector(
        "view:first-child",
        Some("view"),
        None,
        &[]
    ));
}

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
        "../../../tools/container-manifest/test/fixtures/wxml-directives-v1.json"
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
    let rendered = evaluate_wxml(&source, &serde_json::json!({"rows":["first","second"]})).unwrap();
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

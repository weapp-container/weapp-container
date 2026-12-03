#[cfg(test)]
mod template_data_expression_tests {
    use super::*;
    use serde_json::json;

    fn text_nodes(nodes: &[WxmlNode]) -> Vec<String> {
        let mut text = Vec::new();
        for node in nodes {
            match node {
                WxmlNode::Text { value, .. } if !value.trim().is_empty() => {
                    text.push(value.clone())
                }
                WxmlNode::Element { children, .. } => text.extend(text_nodes(children)),
                _ => {}
            }
        }
        text
    }

    #[test]
    fn template_data_ternary_selects_the_current_loop_items_object() {
        let ast = parse_wxml(r#"<block wx:for="{{rows}}" wx:for-item="row" wx:key="id"><template is="entry" data="{{row.visible ? row.primary : row.fallback}}"/></block><template name="entry"><text>{{label}}/{{count}}</text></template>"#).unwrap();
        let data = json!({"rows":[
            {"id":"first","visible":true,"primary":{"label":"primary:a","count":1},"fallback":{"label":"unused","count":99}},
            {"id":"second","visible":false,"primary":{"label":"unused","count":99},"fallback":{"label":"fallback:b","count":2}},
        ]});
        let rendered = evaluate_wxml_with_templates(&ast, &data, &BTreeMap::new()).unwrap();
        assert_eq!(text_nodes(&rendered.nodes), ["primary:a/1", "fallback:b/2"]);
    }

    #[test]
    fn template_data_conditional_object_literals_keep_nested_ternary_and_string_colons() {
        let ast = parse_wxml(r#"<template is="entry" data="{{ready ? {label: nested ? 'yes:chosen' : 'yes:other'} : {label: 'no:fallback'}}}"/><template name="entry"><text>{{label}}</text></template>"#).unwrap();
        for (ready, nested, expected) in [
            (true, true, "yes:chosen"),
            (true, false, "yes:other"),
            (false, true, "no:fallback"),
        ] {
            let rendered = evaluate_wxml_with_templates(
                &ast,
                &json!({"ready":ready,"nested":nested}),
                &BTreeMap::new(),
            )
            .unwrap();
            assert_eq!(text_nodes(&rendered.nodes), [expected]);
        }
    }

    #[test]
    fn template_data_shorthand_uses_the_same_nested_expression_grammar() {
        let ast = parse_wxml(r#"<template is="entry" data="{{label: visible ? 'yes:chosen' : 'no:other', payload: {left: 1, right: [2, 3]}, ...extras, [key]: 'computed'}}"/><template name="entry"><text>{{label}}/{{payload.right[1]}}/{{note}}/{{dynamic}}</text></template>"#).unwrap();
        let rendered = evaluate_wxml_with_templates(
            &ast,
            &json!({"visible":true,"extras":{"note":"included"},"key":"dynamic"}),
            &BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(
            text_nodes(&rendered.nodes),
            ["yes:chosen/3/included/computed"]
        );
    }

    #[test]
    fn template_data_shorthand_decodes_quoted_keys_and_supports_property_shorthand() {
        let context = EvaluationContext::new(&json!({"label":"shorthand","source":{"value":1}}));
        assert_eq!(
            evaluate_template_data(
                r#"label, 'escaped\'key': source.value, ...source"#,
                &context
            )
            .unwrap(),
            json!({"label":"shorthand", "escaped'key":1.0,"value":1.0})
        );
    }

    #[test]
    fn template_data_keeps_object_validation_and_rejects_malformed_executable_sources() {
        let context = EvaluationContext::new(&json!({"ready":true,"row":{"label":"A"},"rows":[]}));
        for source in ["...rows", "...null", "...missing"] {
            assert!(
                matches!(evaluate_template_data(source, &context), Err(MarkupError::InvalidSyntax { message, .. }) if message == "WXML template data spread must evaluate to an object"),
                "{source}"
            );
        }
        for source in [
            "ready ? row :",
            "label: helper()",
            "ready ? helper() : row",
            "label: (1 +)",
            "label: 1 other: 2",
        ] {
            assert!(
                evaluate_template_data(source, &context).is_err(),
                "{source}"
            );
        }
        let attrs = BTreeMap::from([("data".into(), "{{ready ? 'has:colon' : 'other'}}".into())]);
        assert!(
            matches!(template_data_context(&attrs, &context), Err(MarkupError::InvalidSyntax { message, .. }) if message == "WXML template data must evaluate to an object")
        );
    }

    #[test]
    fn final_numeric_interpolation_normalizes_negative_zero_and_exponent_boundaries() {
        let ast = parse_wxml(
            "<text>{{-0}}/{{1e21}}/{{1e20}}/{{1e-7}}/{{1e-6}}/{{-1e21}}/{{-1e-7}}</text>",
        )
        .unwrap();
        let rendered = evaluate_wxml(&ast, &json!({})).unwrap();
        assert_eq!(
            text_nodes(&rendered.nodes),
            ["0/1e+21/100000000000000000000/1e-7/0.000001/-1e+21/-1e-7"]
        );
    }

    #[test]
    fn nested_numeric_interpolation_matches_scalar_javascript_formatting() {
        let ast = parse_wxml(
            r#"<text>{{({value:1,nested:[-0,1e21,1e-7],missing:absent})}}/{{[absent,1]}}</text>"#,
        )
        .unwrap();
        let rendered = evaluate_wxml(&ast, &json!({})).unwrap();
        assert_eq!(
            text_nodes(&rendered.nodes),
            [r#"{"nested":[0,1e+21,1e-7],"value":1}/[null,1]"#]
        );
    }

    #[test]
    fn string_relational_operators_compare_utf16_code_units() {
        let context = EvaluationContext::new(&json!({}));
        for (source, expected) in [
            ("'𐀀' < '\u{e000}'", true),
            ("'𐀀' > '\u{e000}'", false),
            ("'\u{e000}' >= '𐀀'", true),
            ("'😀' <= '😀a'", true),
            ("'😀a' > '😀'", true),
            ("'😀' >= '😀'", true),
        ] {
            assert_eq!(
                evaluate_expression(source, &context).unwrap(),
                json!(expected),
                "{source}"
            );
        }
    }
}

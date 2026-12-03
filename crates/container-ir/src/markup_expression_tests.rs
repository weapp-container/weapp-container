#[cfg(test)]
mod expression_parser_tests {
    use super::*;
    use serde_json::json;

    fn evaluate(source: &str, data: Value) -> Value {
        evaluate_expression(source, &EvaluationContext::new(&data))
            .unwrap_or_else(|error| panic!("expression {source:?}: {error}"))
    }

    #[test]
    fn arithmetic_obeys_left_associativity_and_unary_precedence() {
        for (expression, expected) in [
            ("10 - 3 - 2", 5.0),
            ("24 / 4 / 2", 3.0),
            ("20 % 6 % 3", 2.0),
            ("1 + 2 * 3 - 8 / 4", 5.0),
            ("-a + b", 1.0),
            ("-2 * 3 + 4", -2.0),
            ("-(2 + 3) * 4", -20.0),
            ("1 + -2", -1.0),
            ("1+-2", -1.0),
            ("1- -2", 3.0),
            ("+true + +null + +'2'", 3.0),
            (".5 + 1. + 2e-1 + 0x10 + 0b10 + 0o10", 27.7),
        ] {
            assert_eq!(
                evaluate(expression, json!({"a":2,"b":3})).as_f64(),
                Some(expected),
                "{expression}"
            );
        }
    }

    #[test]
    fn unary_boolean_and_logical_precedence_matches_the_selected_operands() {
        let data = json!({"a":false,"b":false,"title":"", "empty":[], "object":{}});
        for (expression, expected) in [
            ("!a && b", json!(false)),
            ("!true || false", json!(false)),
            ("!!empty", json!(true)),
            ("empty ? 'array' : 'missing'", json!("array")),
            ("object ? 'object' : 'missing'", json!("object")),
            ("title || 'Untitled'", json!("Untitled")),
            ("'first' && 'second'", json!("second")),
            ("0 && 'unused'", json!(0.0)),
            ("'' || 'fallback' && 'chosen'", json!("chosen")),
        ] {
            assert_eq!(evaluate(expression, data.clone()), expected, "{expression}");
        }
    }

    #[test]
    fn short_circuit_and_ternary_do_not_evaluate_unselected_values() {
        for (expression, expected) in [
            ("false && (1 / 0)", json!(false)),
            ("true || (1 / 0)", json!(true)),
            ("true ? 'chosen' : (1 / 0)", json!("chosen")),
            ("false ? (1 / 0) : 'chosen'", json!("chosen")),
            ("(0 / 0) || 'nan fallback'", json!("nan fallback")),
            ("false && [...missing]", json!(false)),
            (
                "true ? 'outer' : false ? 'middle' : 'inner'",
                json!("outer"),
            ),
            (
                "false ? 'outer' : false ? 'middle' : 'inner'",
                json!("inner"),
            ),
            (
                "true ? false ? 'first' : 'nested' : 'last'",
                json!("nested"),
            ),
        ] {
            assert_eq!(evaluate(expression, json!({})), expected, "{expression}");
        }
        // Syntax and unsupported constructs are checked in every branch.
        for expression in [
            "true || helper()",
            "false && (1 +)",
            "true ? 1 : array.map(fn)",
        ] {
            assert!(
                evaluate_expression(expression, &EvaluationContext::new(&json!({}))).is_err(),
                "{expression}"
            );
        }
    }

    #[test]
    fn equality_distinguishes_types_missing_values_and_reference_identity() {
        let data = json!({"same":{"a":1},"other":{"a":1},"list":[1]});
        for (expression, expected) in [
            ("null == undefined", true),
            ("null === undefined", false),
            ("missing === undefined", true),
            ("missing === null", false),
            ("'2' == 2", true),
            ("'2' === 2", false),
            ("'2' !== 2", true),
            ("'2' != 2", false),
            ("false == []", true),
            ("[] == []", false),
            ("({}) === ({})", false),
            ("same === same", true),
            ("same === other", false),
            ("list === list", true),
            ("null == 0", false),
            ("true == '1'", true),
            ("'' == 0", true),
            ("[1] == '1'", true),
            ("[1] == 1", true),
            ("(0 / 0) === (0 / 0)", false),
            ("1 / 0 > 1e300", true),
        ] {
            assert_eq!(
                evaluate(expression, data.clone()),
                json!(expected),
                "{expression}"
            );
        }
    }

    #[test]
    fn relational_and_arithmetic_coercion_use_javascript_primitives() {
        for (expression, expected) in [
            ("'2' < 10", json!(true)),
            ("'2' < '10'", json!(false)),
            ("'bad' >= 0", json!(false)),
            ("null <= 0", json!(true)),
            ("'2' - true", json!(1.0)),
            ("null + 1", json!(1.0)),
            ("false + true", json!(1.0)),
            ("'n=' + null", json!("n=null")),
            ("'u=' + missing", json!("u=undefined")),
            ("[1, null, 3] + '!'", json!("1,,3!")),
            ("({a:1}) + '!'", json!("[object Object]!")),
            ("+'0x10'", json!(16.0)),
            ("+'  '", json!(0.0)),
            ("(+'inf') || 'fallback'", json!("fallback")),
            ("1e21 + 'px'", json!("1e+21px")),
        ] {
            assert_eq!(evaluate(expression, json!({})), expected, "{expression}");
        }
    }

    #[test]
    fn dynamic_members_accept_nested_expressions_and_quoted_delimiters() {
        let data = json!({
            "rows":[{"name":"zero"},{"name":"one"}],
            "index":0,
            "column":"name",
            "lookup":{"a]b":"bracket","a.b":"dot","01":"leading"},
            "$value": "dollar",
            "中文": "unicode",
        });
        for (expression, expected) in [
            ("rows[index + 1][column]", json!("one")),
            ("(rows[index + 1]).name", json!("one")),
            ("lookup['a]b']", json!("bracket")),
            ("lookup['a.b']", json!("dot")),
            ("lookup['01']", json!("leading")),
            ("rows['01']", Value::Null),
            ("rows.length", json!(2.0)),
            ("'😀'.length", json!(2.0)),
            ("'abc'[1]", json!("b")),
            ("$value + 中文", json!("dollarunicode")),
        ] {
            assert_eq!(evaluate(expression, data.clone()), expected, "{expression}");
        }
    }

    #[test]
    fn literals_preserve_nested_collections_computed_keys_and_spreads() {
        let data = json!({"row":{"name":"A"},"rows":[1,2],"label":"item","key":"computed"});
        assert_eq!(
            evaluate("({row, label, [key]: rows[1], ...row})", data.clone()),
            json!({"row":{"name":"A"},"label":"item","computed":2.0,"name":"A"})
        );
        assert_eq!(
            evaluate("[0, ...rows, , 3,]", data.clone()),
            json!([0.0, 1.0, 2.0, null, 3.0])
        );
        assert_eq!(evaluate("[...'A😀']", data.clone()), json!(["A", "😀"]));
        assert_eq!(
            evaluate("({...null, ...undefined, ...rows, ...'xy'})", data.clone()),
            json!({"0":"x","1":"y"})
        );
        assert_eq!(
            evaluate("({nested: [{value: rows[1]}]}).nested[0].value", data),
            json!(2.0)
        );
    }

    #[test]
    fn string_tokens_decode_escapes_without_treating_delimiters_as_operators() {
        for (expression, expected) in [
            (r#"'a\'b'"#, Some("a'b")),
            (r#""a\"b""#, Some("a\"b")),
            (r#"'a\\b'"#, Some("a\\b")),
            (r#"'a\nb\t'"#, Some("a\nb\t")),
            (r#"'\x41\u0042\u{43}'"#, Some("ABC")),
            (r#"'\uD83D\uDE00'"#, Some("😀")),
            (r#"'?:[]{}+-'"#, Some("?:[]{}+-")),
        ] {
            if let Some(expected) = expected {
                assert_eq!(
                    evaluate(expression, json!({})),
                    json!(expected),
                    "{expression}"
                );
            } else {
                assert!(
                    evaluate_expression(expression, &EvaluationContext::new(&json!({}))).is_err()
                );
            }
        }
    }

    #[test]
    fn malformed_and_executable_syntax_is_rejected_instead_of_partially_read() {
        for expression in [
            "",
            "1 +",
            "(1 + 2]",
            "1 2",
            "items[]",
            "items[",
            "items[index",
            "items..name",
            "true ? 1",
            "true ? : 2",
            "true ? 1 :",
            "'unterminated",
            "'bad\\xZ0'",
            "'bad\\u000Z'",
            "'\\uD800'",
            "0x",
            "0b2",
            "1e",
            "1e+",
            "12name",
            "[1 2]",
            "{a 1}",
            "helper()",
            "obj.method()",
            "value = 1",
            "value += 1",
            "value++",
            "++value",
            "1++2",
            "1--2",
            "1; 2",
            "new Date()",
            "function(){}",
            "({get name(){}})",
            "`template`",
            "1 & 2",
        ] {
            assert!(
                evaluate_expression(expression, &EvaluationContext::new(&json!({}))).is_err(),
                "{expression}"
            );
        }
    }

    #[test]
    fn rendering_uses_the_parser_for_conditionals_and_text_bindings() {
        let ast = parse_wxml(r#"<view><text wx:if="{{!a && b}}">wrong</text><text>{{10-3-2}}/{{-x+y}}/{{label || 'Untitled'}}</text></view>"#).unwrap();
        let rendered =
            evaluate_wxml(&ast, &json!({"a":false,"b":false,"x":2,"y":3,"label":""})).unwrap();
        let WxmlNode::Element { children, .. } = &rendered.nodes[0] else {
            panic!("expected root");
        };
        assert_eq!(children.len(), 1);
        let WxmlNode::Element { children, .. } = &children[0] else {
            panic!("expected text");
        };
        assert!(matches!(&children[0], WxmlNode::Text { value, .. } if value == "5/1/Untitled"));
    }
}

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

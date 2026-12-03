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

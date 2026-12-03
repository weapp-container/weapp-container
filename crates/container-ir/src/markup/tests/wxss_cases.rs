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
        let ir = parse_wxss(".card {font: 12px serif !important; font-size: 24px; line-height: 2}")
            .unwrap();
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
            let ir =
                parse_wxss(&format!(".card {{border:2px solid red; border:{keyword}}}")).unwrap();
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
            let ir =
                parse_wxss(&format!(".card {{border:2px solid red; border:{keyword}}}")).unwrap();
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
        let ir = parse_wxss(
            "#hero {overflow:clip hidden} .card {overflow-x:visible; overflow-y:visible}",
        )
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
        let style =
            resolve_wxss_style_for_node_with_inline(&important, &node, &[], &inline_important);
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



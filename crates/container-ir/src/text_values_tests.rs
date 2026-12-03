use super::*;

#[test]
fn parses_text_flow_keywords_and_globals_without_selecting_a_renderer() {
    for (source, expected) in [
        (" normal ", WxssWhiteSpace::Normal),
        ("NOWRAP", WxssWhiteSpace::Nowrap),
        ("pre", WxssWhiteSpace::Pre),
        ("pre-wrap", WxssWhiteSpace::PreWrap),
        ("pre-line", WxssWhiteSpace::PreLine),
        ("break-spaces", WxssWhiteSpace::BreakSpaces),
        ("initial", WxssWhiteSpace::Initial),
        ("inherit", WxssWhiteSpace::Inherit),
        ("unset", WxssWhiteSpace::Unset),
    ] {
        assert_eq!(parse_wxss_white_space(source), Ok(expected), "{source}");
    }
    for (source, expected) in [
        ("normal", WxssWordBreak::Normal),
        ("BREAK-ALL", WxssWordBreak::BreakAll),
        ("keep-all", WxssWordBreak::KeepAll),
        ("initial", WxssWordBreak::Initial),
        ("inherit", WxssWordBreak::Inherit),
        ("unset", WxssWordBreak::Unset),
    ] {
        assert_eq!(parse_wxss_word_break(source), Ok(expected), "{source}");
    }
    for (source, expected) in [
        ("start", WxssTextAlign::Start),
        ("end", WxssTextAlign::End),
        ("left", WxssTextAlign::Left),
        ("right", WxssTextAlign::Right),
        ("CENTER", WxssTextAlign::Center),
        ("initial", WxssTextAlign::Initial),
        ("inherit", WxssTextAlign::Inherit),
        ("unset", WxssTextAlign::Unset),
    ] {
        assert_eq!(parse_wxss_text_align(source), Ok(expected), "{source}");
    }
    assert_eq!(parse_wxss_text_direction("LTR"), Ok(WxssTextDirection::Ltr));
    assert_eq!(
        parse_wxss_unicode_bidi("NORMAL"),
        Ok(WxssUnicodeBidi::Normal)
    );
}

#[test]
fn invalid_text_flow_tokens_are_distinct_from_valid_unimplemented_syntax() {
    type Parser = fn(&str) -> Result<(), WxssTextValueError>;
    let parsers: [Parser; 5] = [
        |value| parse_wxss_white_space(value).map(|_| ()),
        |value| parse_wxss_word_break(value).map(|_| ()),
        |value| parse_wxss_text_align(value).map(|_| ()),
        |value| parse_wxss_text_direction(value).map(|_| ()),
        |value| parse_wxss_unicode_bidi(value).map(|_| ()),
    ];
    for parse in parsers {
        for value in [
            "",
            "banana",
            "1",
            "normal normal",
            "calc(1 + 1)",
            "var(name)",
            "var(--x) extra",
            "env()",
            "inherit normal",
            "normal\u{a0}",
        ] {
            assert!(parse(value).is_err(), "invalid flow value: {value:?}");
        }
        for value in [
            "revert",
            "revert-layer",
            "var(--Flow, normal)",
            "var(--x,)",
            "env(preferred-flow, normal)",
            "attr(data-flow)",
        ] {
            assert!(parse(value).is_ok(), "valid deferred value: {value:?}");
        }
    }
    for source in [
        "collapse",
        "preserve nowrap",
        "wrap preserve-breaks",
        "break-spaces nowrap",
        "preserve wrap discard-before discard-inner",
        "none",
    ] {
        assert_eq!(
            parse_wxss_white_space(source),
            Ok(WxssWhiteSpace::Unsupported(source.into()))
        );
    }
    for source in [
        "collapse preserve",
        "wrap nowrap",
        "pre wrap",
        "discard-before discard-before",
        "none discard-after",
    ] {
        assert!(parse_wxss_white_space(source).is_err(), "{source}");
    }
    for source in ["break-word", "auto-phrase", "manual"] {
        assert_eq!(
            parse_wxss_word_break(source),
            Ok(WxssWordBreak::Unsupported(source.into()))
        );
    }
    for source in ["justify", "justify-all", "match-parent"] {
        assert_eq!(
            parse_wxss_text_align(source),
            Ok(WxssTextAlign::Unsupported(source.into()))
        );
    }
    assert_eq!(
        parse_wxss_text_direction("rtl"),
        Ok(WxssTextDirection::Unsupported("rtl".into()))
    );
    for source in [
        "embed",
        "isolate",
        "bidi-override",
        "isolate-override",
        "plaintext",
    ] {
        assert_eq!(
            parse_wxss_unicode_bidi(source),
            Ok(WxssUnicodeBidi::Unsupported(source.into()))
        );
    }
}

#[test]
fn parses_font_lengths_as_single_css_numeric_tokens() {
    for (source, value, unit) in [
        ("  +1.25E+1PX\n", 12.5, WxssTextLengthUnit::Px),
        (".5rPx", 0.5, WxssTextLengthUnit::Rpx),
        ("1e-1em", 0.1, WxssTextLengthUnit::Em),
        ("2REM", 2.0, WxssTextLengthUnit::Rem),
        ("1e2%", 100.0, WxssTextLengthUnit::Percent),
        ("12pt", 12.0, WxssTextLengthUnit::Pt),
        ("2.54cm", 2.54, WxssTextLengthUnit::Cm),
        ("25.4mm", 25.4, WxssTextLengthUnit::Mm),
        ("40Q", 40.0, WxssTextLengthUnit::Q),
        ("1in", 1.0, WxssTextLengthUnit::In),
        ("1pc", 1.0, WxssTextLengthUnit::Pc),
        ("2vw", 2.0, WxssTextLengthUnit::Vw),
        ("3vh", 3.0, WxssTextLengthUnit::Vh),
        ("4vmin", 4.0, WxssTextLengthUnit::Vmin),
        ("5vmax", 5.0, WxssTextLengthUnit::Vmax),
        ("-0", 0.0, WxssTextLengthUnit::Px),
        ("0e-999px", 0.0, WxssTextLengthUnit::Px),
    ] {
        assert_eq!(
            parse_wxss_font_size(source),
            Ok(WxssFontSize::Length(WxssTextLength { value, unit })),
            "{source}"
        );
    }
    assert_eq!(parse_wxss_font_size("MEDIUM"), Ok(WxssFontSize::Initial));
    assert_eq!(parse_wxss_font_size("initial"), Ok(WxssFontSize::Initial));
    assert_eq!(parse_wxss_font_size("InHerit"), Ok(WxssFontSize::Inherit));
    assert_eq!(parse_wxss_font_size("unset"), Ok(WxssFontSize::Unset));
}

#[test]
fn line_height_keeps_multipliers_distinct_from_lengths() {
    assert_eq!(parse_wxss_line_height("Normal"), Ok(WxssLineHeight::Normal));
    assert_eq!(
        parse_wxss_line_height("1.25"),
        Ok(WxssLineHeight::Number(1.25))
    );
    assert_eq!(parse_wxss_line_height("0"), Ok(WxssLineHeight::Number(0.0)));
    assert_eq!(
        parse_wxss_line_height("1E-1"),
        Ok(WxssLineHeight::Number(0.1))
    );
    assert_eq!(
        parse_wxss_line_height("100%"),
        Ok(WxssLineHeight::Length(WxssTextLength {
            value: 100.0,
            unit: WxssTextLengthUnit::Percent,
        }))
    );
    assert_eq!(
        parse_wxss_line_height("0px"),
        Ok(WxssLineHeight::Length(WxssTextLength {
            value: 0.0,
            unit: WxssTextLengthUnit::Px,
        }))
    );
    assert_eq!(
        parse_wxss_line_height("initial"),
        Ok(WxssLineHeight::Initial)
    );
    assert_eq!(
        parse_wxss_line_height("inherit"),
        Ok(WxssLineHeight::Inherit)
    );
    assert_eq!(parse_wxss_line_height("unset"), Ok(WxssLineHeight::Unset));
}

#[test]
fn rejects_invalid_numbers_units_and_incomplete_function_tokens() {
    for source in [
        "",
        " ",
        "-1px",
        "-2%",
        "-1",
        "NaN",
        "NaNpx",
        "inf",
        "infinitypx",
        "1e999px",
        "-1e-99px",
        "1e-99px",
        "-1e-999px",
        "1e-999px",
        "1e-99",
        "1e-999",
        "1 px",
        "1\tpx",
        "1e+ px",
        "1.px",
        "1.e2px",
        ".px",
        "1e+px",
        "1e--2px",
        "1e2.5px",
        "1bananas",
        "1e2 px",
        "++1px",
        "--1px",
        "2px 3px",
        "100%%",
        "auto",
        "normal",
        "\u{a0}12px",
        "garbage(10px)",
        "calc()",
        "calc(1px",
        "calc(1px))",
        "calc(1px) 2px",
        "calc (1px)",
        "var(--size)garbage(1)",
        "var()",
        "calc([1px))",
        "calc(1px;2px)",
    ] {
        assert!(parse_wxss_font_size(source).is_err(), "font-size: {source}");
    }
    for source in [
        "-1",
        "medium",
        "-1em",
        "1 px",
        "NaN",
        "1e999",
        "garbage(1)",
        "-1e-99",
        "1e-99",
        "-1e-999",
        "1e-999",
    ] {
        assert!(
            parse_wxss_line_height(source).is_err(),
            "line-height: {source}"
        );
    }
    assert!(parse_wxss_font_size("1").is_err());
    assert!(parse_wxss_font_size("1.2").is_err());
}

#[test]
fn retains_valid_deferred_or_unimplemented_values_for_explicit_runtime_failure() {
    for source in [
        "calc(1em + 2px)",
        "VAR(--font, 10px)",
        "clamp(10px, 2vw, 20px)",
        "env(font-size)",
        "attr(data-font type(<length>), 12px)",
        "2ch",
        "1svh",
        "revert",
        "revert-layer",
        "smaller",
        "xx-large",
        "math",
    ] {
        assert_eq!(
            parse_wxss_font_size(source),
            Ok(WxssFontSize::Unsupported(source.into())),
            "{source}"
        );
    }
    for source in ["calc(100% + 2px)", "var(--line)", "2lh", "revert-layer"] {
        assert_eq!(
            parse_wxss_line_height(source),
            Ok(WxssLineHeight::Unsupported(source.into())),
            "{source}"
        );
    }
}

#[test]
fn deferred_functions_validate_numeric_types_and_substitution_grammar() {
    for invalid in [
        "calc(red)",
        "calc(1px + red)",
        "calc(1px+2px)",
        "calc(1px +2px)",
        "calc(1px + 2)",
        "calc(1px * 1px)",
        "calc(1px / 1s)",
        "min(1px, 2)",
        "max()",
        "clamp(1px, 2px)",
        "round(1px, 2)",
        "round(1px)",
        "round(up, 1px)",
        "var(12)",
        "var(--)",
        "var(--x garbage)",
        "env(12)",
        "env(safe-area-inset-top -1)",
        "attr(12)",
        "attr(data-font garbage)",
        "pow(1px, 2)",
        "sin(1px)",
        "sign(1px)",
        "calc(0)",
    ] {
        assert!(parse_wxss_font_size(invalid).is_err(), "{invalid}");
    }
    for valid in [
        "calc((1em + 2px) * 2)",
        "calc(1px * 1px / 1px)",
        "calc(1s / 1s * 1px)",
        "min(10px, 2em, 100%)",
        "clamp(10px, 20%, 30px)",
        "calc(sin(45deg) * 1px)",
        "calc(var(--font) * 1px)",
        "abs(-1px)",
        "calc(0px)",
        "env(safe-area-inset-top, 12px)",
        "env(viewport-segment-width 0 0)",
        "var(--font, red)",
        "attr(data-font type(<length>), 12px)",
        "round(1px, .5px)",
    ] {
        assert_eq!(
            parse_wxss_font_size(valid),
            Ok(WxssFontSize::Unsupported(valid.into())),
            "{valid}"
        );
    }
    for invalid in ["round(1px)", "round(up, 1px)"] {
        assert!(parse_wxss_line_height(invalid).is_err(), "{invalid}");
    }
    for valid in [
        "calc(1.2)",
        "sign(-1px)",
        "max(1, 2)",
        "round(1.5)",
        "round(UP, 1.5)",
    ] {
        assert_eq!(
            parse_wxss_line_height(valid),
            Ok(WxssLineHeight::Unsupported(valid.into())),
            "{valid}"
        );
    }
    let nested = format!("{}1px{}", "calc(".repeat(70), ")".repeat(70));
    assert!(parse_wxss_font_size(&nested).is_err());
}

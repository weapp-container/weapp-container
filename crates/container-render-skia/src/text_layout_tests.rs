    use super::*;

    fn flowing(white_space: WhiteSpace, word_break: WordBreak, text_align: TextAlign) -> TextStyle {
        TextStyle {
            font_size: 10.0,
            line_height: LineHeight::Px(20.0),
            flow: Some(TextFlowStyle {
                white_space,
                word_break,
                text_align,
            }),
        }
    }

    fn plan(text: &str, style: TextStyle, width: Option<f32>) -> TextLayout {
        let plan = layout_text(text, style, width, &mut FallbackTextMeasurer);
        assert_eq!(plan.validate_with_style(text, style), Ok(()));
        plan
    }

    fn glyph_text(plan: &TextLayout) -> String {
        plan.glyphs.iter().map(|glyph| glyph.character).collect()
    }

    #[test]
    fn flow_collapses_only_source_whitespace_and_retains_original_utf8_mapping() {
        let source = "  A\r\n\t  B\u{00a0}C\u{202f}D\u{3000}E\u{c}F  ";
        let style = flowing(WhiteSpace::Normal, WordBreak::Normal, TextAlign::Start);
        let layout = plan(source, style, None);
        assert_eq!(glyph_text(&layout), "A B\u{00a0}C\u{202f}D\u{3000}E\u{c}F");
        let flow = layout.flow.as_ref().unwrap();
        assert_eq!(flow.glyph_sources[1], TextSourceSpan { start: 3, end: 8 });
        assert_eq!(
            &source[flow.glyph_sources[1].start..flow.glyph_sources[1].end],
            "\r\n\t  "
        );
        for (glyph, span) in layout.glyphs.iter().zip(&flow.glyph_sources) {
            assert!(source.is_char_boundary(span.start) && source.is_char_boundary(span.end));
            if glyph.character != ' ' {
                assert_eq!(&source[span.start..span.end], glyph.character.to_string());
            }
        }
        assert_eq!(flow.lines[0].source_start, 0);
        assert_eq!(flow.lines[0].source_end, source.len());
        assert_eq!(
            serde_json::from_str::<TextLayout>(&serde_json::to_string(&layout).unwrap()).unwrap(),
            layout
        );
    }

    #[test]
    fn whitespace_normalizes_before_grapheme_breaking_and_marks_keep_their_own_source() {
        for mode in [WhiteSpace::Normal, WhiteSpace::PreLine] {
            let style = flowing(mode, WordBreak::Normal, TextAlign::Start);
            let leading = plan("  \u{301}A  ", style, Some(60.0));
            assert_eq!(glyph_text(&leading), "\u{301}A");
            assert_eq!(
                leading.flow.as_ref().unwrap().glyph_sources[0],
                TextSourceSpan { start: 2, end: 4 }
            );
            let middle = plan("A  \u{301}B ", style, Some(60.0));
            assert_eq!(glyph_text(&middle), "A \u{301}B");
            assert_eq!(
                middle.flow.as_ref().unwrap().glyph_sources[1],
                TextSourceSpan { start: 1, end: 3 }
            );
            assert_eq!(
                middle.flow.as_ref().unwrap().glyph_sources[2],
                TextSourceSpan { start: 3, end: 5 }
            );
        }
        let preserve = flowing(WhiteSpace::PreWrap, WordBreak::BreakAll, TextAlign::Start);
        let grouped = plan(" \u{301}B", preserve, Some(5.0));
        assert_eq!(grouped.metrics.line_count, 2);
        assert_eq!(grouped.glyphs[0].character, ' ');
        assert_eq!(grouped.glyphs[1].character, '\u{301}');
        assert_eq!(
            grouped.glyphs[0].baseline_y, grouped.glyphs[1].baseline_y,
            "normalized space and combining mark cannot be split"
        );
        // Even when word-break permits arbitrary letter boundaries, the plan
        // validator must reject a forged soft line inside that grapheme.
        let mut forged = grouped;
        let flow = forged.flow.as_mut().unwrap();
        flow.lines[0].source_end = 1;
        flow.lines[0].glyph_end = 1;
        flow.lines[1].source_start = 1;
        flow.lines[1].glyph_start = 1;
        assert_eq!(
            forged.validate_with_style(" \u{301}B", preserve),
            Err(RenderError::InvalidTextLayout)
        );
    }

    #[test]
    fn white_space_modes_keep_crlf_and_terminal_newline_semantics_distinct() {
        for (white_space, lines) in [
            (WhiteSpace::Normal, 1),
            (WhiteSpace::Nowrap, 1),
            (WhiteSpace::Pre, 3),
            (WhiteSpace::PreWrap, 3),
            (WhiteSpace::PreLine, 3),
            (WhiteSpace::BreakSpaces, 3),
        ] {
            let style = flowing(white_space, WordBreak::Normal, TextAlign::Start);
            let layout = plan("\r\nAA\r\n\n", style, Some(100.0));
            assert_eq!(layout.metrics.line_count, lines, "{white_space:?}");
            assert_eq!(glyph_text(&layout), "AA");
            let terminal = plan("AA\n", style, Some(100.0));
            assert_eq!(terminal.metrics.line_count, 1);
            if !matches!(white_space, WhiteSpace::Normal | WhiteSpace::Nowrap) {
                assert_eq!(
                    terminal.flow.as_ref().unwrap().lines[0].break_kind,
                    TextFlowBreak::Hard
                );
            }
            let empty = plan("", style, Some(100.0));
            assert_eq!(empty.metrics.line_count, 0);
            assert_eq!(empty.metrics.height, 0.0);
            assert_eq!(
                empty.flow.as_ref().unwrap().empty_source,
                Some(TextSourceSpan { start: 0, end: 0 })
            );
            let spaces = plan("   ", style, Some(100.0));
            assert_eq!(
                spaces.metrics.line_count,
                u32::from(!white_space.collapses())
            );
        }
        let style = flowing(WhiteSpace::PreLine, WordBreak::Normal, TextAlign::Start);
        let terminal = plan("A\n  ", style, Some(100.0));
        assert_eq!(terminal.metrics.line_count, 1);
        assert_eq!(terminal.flow.as_ref().unwrap().lines[0].source_end, 4);
    }

    #[test]
    fn soft_wrapping_uses_legal_word_and_grapheme_boundaries() {
        let normal = flowing(WhiteSpace::Normal, WordBreak::Normal, TextAlign::Start);
        let all = flowing(WhiteSpace::Normal, WordBreak::BreakAll, TextAlign::Start);
        let keep = flowing(WhiteSpace::Normal, WordBreak::KeepAll, TextAlign::Start);
        assert_eq!(plan("  ABCDEFG ", normal, Some(10.0)).metrics.line_count, 1);
        assert_eq!(plan("ABCDEFG", all, Some(10.0)).metrics.line_count, 4);
        assert_eq!(plan("AA BB", normal, Some(15.0)).metrics.line_count, 2);
        assert_eq!(plan("你好世界", normal, Some(10.0)).metrics.line_count, 2);
        assert_eq!(plan("你好世界", keep, Some(10.0)).metrics.line_count, 1);
        assert_eq!(plan("你好，世界。", keep, Some(10.0)).metrics.line_count, 2);
        let punctuation = plan("你好，世界。", all, Some(5.0));
        for line in &punctuation.flow.as_ref().unwrap().lines {
            let first = punctuation.glyphs[line.glyph_start].character;
            assert!(!matches!(first, '，' | '。'));
        }
        assert_eq!(
            plan("AA\u{00a0}BB", normal, Some(10.0)).metrics.line_count,
            1
        );
        let clusters = plan("e\u{301}e\u{301}", all, Some(5.0));
        assert_eq!(clusters.metrics.line_count, 2);
        assert_eq!(clusters.glyphs[0].baseline_y, clusters.glyphs[1].baseline_y);
        assert_eq!(clusters.glyphs[2].baseline_y, clusters.glyphs[3].baseline_y);
        let emoji = plan("👩‍💻👩‍💻", all, Some(5.0));
        assert_eq!(emoji.metrics.line_count, 2);
        assert!(emoji.glyphs[..3]
            .iter()
            .all(|glyph| glyph.baseline_y == emoji.glyphs[0].baseline_y));
        let zwsp = plan("AB\u{200b}CD", normal, Some(10.0));
        assert_eq!(zwsp.metrics.line_count, 2);
        assert_eq!(zwsp.glyphs[2].x, 10.0);
    }

    #[test]
    fn preserved_tabs_use_eight_space_stops_and_hanging_spaces_do_not_become_extra_lines() {
        let pre = flowing(WhiteSpace::Pre, WordBreak::Normal, TextAlign::Start);
        assert_eq!(plan("1234567\tA", pre, None).glyphs.last().unwrap().x, 40.0);
        assert_eq!(
            plan("12345678\tA", pre, None).glyphs.last().unwrap().x,
            80.0
        );
        let wrap = flowing(WhiteSpace::PreWrap, WordBreak::Normal, TextAlign::Start);
        let breaks = flowing(WhiteSpace::BreakSpaces, WordBreak::Normal, TextAlign::Start);
        let hanging = plan("AA   BB ", wrap, Some(15.0));
        assert_eq!(hanging.metrics.line_count, 2);
        assert_eq!(hanging.metrics.width, 15.0);
        assert_eq!(hanging.flow.as_ref().unwrap().lines[0].width, 10.0);
        assert_eq!(hanging.flow.as_ref().unwrap().lines[0].advance_width, 25.0);
        assert_eq!(glyph_text(&hanging), "AA   BB ");
        assert_eq!(plan("AA   BB ", breaks, Some(15.0)).metrics.line_count, 3);
        let tab_wrap = plan("B\tC", wrap, Some(15.0));
        assert_eq!(tab_wrap.metrics.line_count, 2);
        assert_eq!(tab_wrap.glyphs[1].x, 0.0);
        assert_eq!(tab_wrap.flow.as_ref().unwrap().lines[0].width, 5.0);
        let break_tab = plan("B\tC", breaks, Some(15.0));
        assert_eq!(break_tab.flow.as_ref().unwrap().lines[0].width, 40.0);
        let center = TextStyle {
            flow: Some(TextFlowStyle {
                text_align: TextAlign::Center,
                ..wrap.flow.unwrap()
            }),
            ..wrap
        };
        let centered = plan("AA   ", center, Some(70.0));
        assert_eq!(
            centered.glyphs[0].x, 22.5,
            "alignment includes the complete preserved space advance"
        );
        let right = TextStyle {
            flow: Some(TextFlowStyle {
                text_align: TextAlign::Right,
                ..wrap.flow.unwrap()
            }),
            ..wrap
        };
        let overflowing = plan("AA   ", right, Some(20.0));
        assert_eq!(overflowing.glyphs[0].x, 0.0);
        assert_eq!(overflowing.flow.as_ref().unwrap().lines[0].width, 10.0);
    }

    #[test]
    fn min_content_is_longest_legal_segment_and_max_content_does_not_soft_wrap() {
        let normal = flowing(WhiteSpace::Normal, WordBreak::Normal, TextAlign::Start);
        let measure = |source, style, constraint| {
            measure_with_constraint(source, style, constraint, &mut FallbackTextMeasurer).0
        };
        assert_eq!(
            measure("LONG WORD", normal, TextMeasureConstraint::MinContent).width,
            20.0
        );
        assert_eq!(
            measure("LONG WORD", normal, TextMeasureConstraint::MaxContent).width,
            45.0
        );
        let all = flowing(WhiteSpace::Normal, WordBreak::BreakAll, TextAlign::Start);
        assert_eq!(
            measure("LONG", all, TextMeasureConstraint::MinContent).width,
            5.0
        );
        for (mode, minimum, maximum) in [
            (WhiteSpace::PreWrap, 10.0, 40.0),
            (WhiteSpace::BreakSpaces, 15.0, 40.0),
            (WhiteSpace::Pre, 40.0, 40.0),
        ] {
            let style = flowing(mode, WordBreak::Normal, TextAlign::Start);
            assert_eq!(
                measure("AA   BB ", style, TextMeasureConstraint::MinContent).width,
                minimum
            );
            assert_eq!(
                measure("AA   BB ", style, TextMeasureConstraint::MaxContent).width,
                maximum
            );
        }
    }

    #[test]
    fn alignment_uses_allocated_line_width_and_preserves_zero_values() {
        for (align, expected) in [
            (TextAlign::Start, [0.0, 0.0]),
            (TextAlign::Left, [0.0, 0.0]),
            (TextAlign::Right, [50.0, 55.0]),
            (TextAlign::End, [50.0, 55.0]),
            (TextAlign::Center, [25.0, 27.5]),
        ] {
            let style = flowing(WhiteSpace::Pre, WordBreak::Normal, align);
            let layout = plan("AA\nA", style, Some(60.0));
            assert_eq!(layout.metrics.width, 10.0);
            assert_eq!(layout.glyphs[0].x, expected[0]);
            assert_eq!(layout.glyphs[2].x, expected[1]);
            let nowrap = TextStyle {
                flow: Some(TextFlowStyle {
                    white_space: WhiteSpace::Nowrap,
                    ..style.flow.unwrap()
                }),
                ..style
            };
            assert_eq!(plan("ABCDEFGHIJ", nowrap, Some(15.0)).glyphs[0].x, 0.0);
            let zero = TextStyle {
                line_height: LineHeight::Px(0.0),
                ..style
            };
            let zero = plan("A\nA", zero, Some(60.0));
            assert_eq!(zero.metrics.height, 0.0);
            assert_eq!(zero.glyphs[0].baseline_y, zero.glyphs[1].baseline_y);
        }
    }

    #[test]
    fn mapped_plan_rejects_stale_source_style_ranges_and_illegal_omissions() {
        let style = flowing(WhiteSpace::Normal, WordBreak::Normal, TextAlign::Center);
        let source = "  A  B\u{00a0}C  ";
        let accepted = plan(source, style, Some(60.0));
        assert_eq!(
            accepted.validate_with_style("different", style),
            Err(RenderError::InvalidTextLayout)
        );
        assert_eq!(
            accepted.validate_with_style(
                source,
                TextStyle {
                    font_size: 11.0,
                    ..style
                }
            ),
            Err(RenderError::InvalidTextLayout)
        );
        assert_eq!(
            accepted.validate_with_style(
                source,
                TextStyle {
                    flow: None,
                    ..style
                }
            ),
            Err(RenderError::InvalidTextLayout)
        );
        let mutations: [fn(&mut TextLayout); 10] = [
            |layout| layout.flow.as_mut().unwrap().version = 2,
            |layout| layout.flow.as_mut().unwrap().glyph_sources[0].start = 0,
            |layout| layout.flow.as_mut().unwrap().glyph_sources[1].end -= 1,
            |layout| layout.flow.as_mut().unwrap().lines[0].source_start = 1,
            |layout| layout.flow.as_mut().unwrap().lines[0].glyph_end -= 1,
            |layout| layout.flow.as_mut().unwrap().lines[0].x += 1.0,
            |layout| layout.glyphs[0].character = 'X',
            |layout| layout.glyphs[0].baseline_y += 1.0,
            |layout| layout.flow.as_mut().unwrap().available_width = Some(f32::INFINITY),
            |layout| layout.flow.as_mut().unwrap().lines[0].break_kind = TextFlowBreak::Soft,
        ];
        for mutate in mutations {
            let mut candidate = accepted.clone();
            mutate(&mut candidate);
            assert_eq!(
                candidate.validate_with_style(source, style),
                Err(RenderError::InvalidTextLayout)
            );
        }
        let mut dropped = accepted.clone();
        dropped.glyphs.remove(0);
        dropped.flow.as_mut().unwrap().glyph_sources.remove(0);
        dropped.flow.as_mut().unwrap().lines[0].glyph_end -= 1;
        assert_eq!(
            dropped.validate_with_style(source, style),
            Err(RenderError::InvalidTextLayout)
        );
        // Replacing a hard LF with CR has the same visible glyph stream but
        // remains a different immutable source and must not reuse the plan.
        let hard = flowing(WhiteSpace::Pre, WordBreak::Normal, TextAlign::Start);
        assert_eq!(
            plan("A\nB", hard, Some(60.0)).validate_with_style("A\rB", hard),
            Err(RenderError::InvalidTextLayout)
        );
    }

    #[test]
    fn mapped_measurement_does_not_retain_positions_or_wire_source_mapping() {
        let source = "word ".repeat(20_000);
        let style = flowing(WhiteSpace::Normal, WordBreak::Normal, TextAlign::Start);
        let measured = layout_flow_text(
            &source,
            style,
            TextMeasureConstraint::Definite(100.0),
            &mut FallbackTextMeasurer,
            false,
            &mut TextBaselines::default(),
        );
        assert_eq!(measured.glyphs.capacity(), 0);
        assert_eq!(measured.flow, None);
        assert_eq!(measured.metrics, plan(&source, style, Some(100.0)).metrics);
    }

    #[test]
    fn zero_font_size_and_explicit_zero_line_height_remain_zero() {
        let invisible = TextStyle {
            font_size: 0.0,
            line_height: LineHeight::Normal,
            flow: None,
        };
        assert_eq!(invisible.validate(), Ok(()));
        assert_eq!(
            measure_styled_text("ABC", invisible, Some(0.0)),
            TextMetrics {
                width: 0.0,
                height: 0.0,
                line_count: 1
            }
        );
        let overlap = TextStyle {
            font_size: 10.0,
            line_height: LineHeight::Px(0.0),
            flow: None,
        };
        let plan = layout_text("AB\nCD", overlap, None, &mut FallbackTextMeasurer);
        assert_eq!(
            plan.metrics,
            TextMetrics {
                width: 10.0,
                height: 0.0,
                line_count: 2
            }
        );
        assert_eq!(plan.glyphs.len(), 4);
        assert_eq!(plan.glyphs[0].baseline_y, plan.glyphs[2].baseline_y);
        assert_eq!(plan.validate("AB\nCD"), Ok(()));
    }

    #[test]
    fn shared_plan_breaks_lines_and_keeps_tab_cr_lf_out_of_glyph_stream() {
        let style = TextStyle {
            font_size: 10.0,
            line_height: LineHeight::Number(2.0),
            flow: None,
        };
        let plan = layout_text("ABCD\r\nE\tF", style, Some(10.0), &mut FallbackTextMeasurer);
        assert_eq!(
            plan.metrics,
            TextMetrics {
                width: 20.0,
                height: 100.0,
                line_count: 5
            }
        );
        assert_eq!(
            plan.glyphs
                .iter()
                .map(|glyph| glyph.character)
                .collect::<String>(),
            "ABCDEF"
        );
        assert_eq!(plan.glyphs[1].x, 5.0);
        assert_eq!(plan.glyphs[2].x, 0.0);
        assert_eq!(plan.glyphs[2].baseline_y - plan.glyphs[0].baseline_y, 20.0);
        assert_eq!(plan.validate("ABCD\r\nE\tF"), Ok(()));
        assert_eq!(
            plan.validate("outdated"),
            Err(RenderError::InvalidTextLayout)
        );
    }

    #[test]
    fn invalid_typography_does_not_turn_into_a_default_sized_font() {
        for style in [
            TextStyle {
                font_size: f32::NAN,
                ..TextStyle::default()
            },
            TextStyle {
                font_size: -1.0,
                ..TextStyle::default()
            },
            TextStyle {
                line_height: LineHeight::Px(f32::INFINITY),
                ..TextStyle::default()
            },
            TextStyle {
                line_height: LineHeight::Number(-1.0),
                ..TextStyle::default()
            },
            TextStyle {
                font_size: f32::MAX,
                line_height: LineHeight::Number(2.0),
                flow: None,
            },
        ] {
            assert_eq!(style.validate(), Err(RenderError::InvalidTextStyle));
            assert_eq!(measure_styled_text("A", style, None).width, 0.0);
        }
    }

    #[test]
    fn wire_contract_retains_line_height_kind_and_validates_positions() {
        assert_eq!(
            serde_json::to_value(LineHeight::Normal).unwrap(),
            serde_json::json!("normal")
        );
        assert_eq!(
            serde_json::to_value(LineHeight::Number(1.5)).unwrap(),
            serde_json::json!({"number":1.5})
        );
        assert_eq!(
            serde_json::to_value(LineHeight::Px(10.0)).unwrap(),
            serde_json::json!({"px":10.0})
        );
        let mut plan = layout_text("A", TextStyle::default(), None, &mut FallbackTextMeasurer);
        let encoded = serde_json::to_string(&plan).unwrap();
        assert_eq!(serde_json::from_str::<TextLayout>(&encoded).unwrap(), plan);
        plan.glyphs[0].baseline_y = -10.0;
        assert_eq!(plan.validate("A"), Ok(()));
        plan.glyphs[0].x = f32::NAN;
        assert_eq!(plan.validate("A"), Err(RenderError::InvalidTextLayout));
    }

    #[test]
    fn measurement_only_pass_does_not_allocate_or_retain_glyph_positions() {
        let text = "A".repeat(100_000);
        let measured = layout_text_impl(
            &text,
            TextStyle::default(),
            Some(800.0),
            &mut FallbackTextMeasurer,
            false,
            &mut TextBaselines::default(),
        );
        assert_eq!(measured.glyphs.capacity(), 0);
        assert_eq!(measured.metrics.line_count, 1_000);
        assert_eq!(measured.metrics.width, 800.0);
        let planned = layout_text(
            &text,
            TextStyle::default(),
            Some(800.0),
            &mut FallbackTextMeasurer,
        );
        assert_eq!(measured.metrics, planned.metrics);
        assert_eq!(planned.glyphs.len(), 100_000);
    }

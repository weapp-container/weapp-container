use super::*;
use crate::{CanvasRasterState, PageRenderMode, Renderer, SkiaRenderer, ValidatedPageRenderMode};

fn style_frame(commands: &[(&str, serde_json::Value)]) -> CanvasFrame {
    CanvasFrame {
        frame_id: 1,
        canvas_id: "native-styles".into(),
        width: 64,
        height: 48,
        reserve: false,
        bitmaps: Vec::new(),
        commands: commands
            .iter()
            .map(|(op, args)| CanvasCommand {
                op: (*op).into(),
                args: args.as_array().unwrap().clone(),
            })
            .collect(),
    }
}

#[test]
fn game_frame_strips_do_not_replace_retained_sprite_bitmaps() {
    use serde_json::json;
    let mut service = CanvasService::default();
    let mut sprite = style_frame(&[("drawImage", json!(["bitmap", 1, 0, 0, 1, 1, 0, 0, 1, 1]))]);
    sprite.bitmaps.push(canvas_image::DecodedBitmap {
        id: 1,
        width: 1,
        height: 1,
        rgba: vec![255, 0, 0, 255],
    });
    service.commit(sprite.clone()).unwrap();
    let mut screen = style_frame(&[(
        "drawImage",
        json!(["frameBitmap", 1, 0, 0, 1, 1, 0, 0, 1, 1]),
    )]);
    screen.canvas_id = "game".into();
    assert!(service.commit(screen.clone()).is_err());
    screen.bitmaps.push(canvas_image::DecodedBitmap {
        id: 1,
        width: 1,
        height: 1,
        rgba: vec![0, 0, 255, 255],
    });
    assert_eq!(
        &service.commit(screen).unwrap().pixels[..4],
        &[0, 0, 255, 255]
    );
    sprite.bitmaps.clear();
    sprite.commands.clear();
    sprite.reserve = true;
    assert_eq!(
        &service.commit(sprite).unwrap().pixels[..4],
        &[255, 0, 0, 255]
    );
}

#[test]
fn fallback_text_covers_printable_ascii_without_reusing_the_unknown_box() {
    use crate::fallback_glyph;
    let unknown = fallback_glyph('中');
    assert_eq!(unknown, [31, 17, 21, 17, 21, 17, 31]);
    let mut seen = std::collections::HashSet::new();
    for ch in '!'..='~' {
        let rows = fallback_glyph(ch);
        assert_ne!(rows, unknown, "{ch}");
        assert_ne!(rows, [0; 7], "{ch}");
        assert!(rows.iter().all(|&row| row < 32), "{ch}");
        if ch.is_ascii_lowercase() {
            assert_eq!(rows, fallback_glyph(ch.to_ascii_uppercase()));
        } else {
            assert!(seen.insert(rows), "indistinguishable glyph: {ch}");
        }
    }
    for ch in [' ', '\t', '\r', '\n', '\u{a0}'] {
        assert_eq!(fallback_glyph(ch), [0; 7]);
    }
}

#[test]
fn fallback_text_renders_tap_counter_with_blank_spaces_and_colon() {
    use serde_json::json;
    let mut frame = style_frame(&[
        ("setFillStyle", json!(["#153e40"])),
        ("fillRect", json!([0, 0, 320, 120])),
        ("setFillStyle", json!(["#ffffff"])),
        ("setFontSize", json!([20])),
        ("fillText", json!(["Tap Counter", 24, 48])),
        ("fillText", json!(["Score: 0", 24, 82])),
    ]);
    frame.width = 320;
    frame.height = 120;
    let image = crate::rasterize_canvas(&frame).unwrap();
    // Sample the center of each 3x3 pixel block in a character cell.
    let cell = |index: usize, baseline: usize| {
        std::array::from_fn::<_, 7, _>(|row| {
            let y = baseline - 21 + row * 3 + 1;
            (0..5).fold(0u8, |bits, col| {
                let x = 24 + index * 18 + col * 3 + 1;
                (bits << 1) | u8::from(image.pixels[(y * 320 + x) * 4] == 255)
            })
        })
    };
    assert_eq!(cell(0, 48), [31, 4, 4, 4, 4, 4, 4]);
    assert_eq!(cell(3, 48), [0; 7]);
    assert_eq!(cell(4, 48), [14, 17, 16, 16, 16, 17, 14]);
    assert_eq!(cell(1, 82), cell(4, 48));
    assert_eq!(cell(5, 82), [0, 6, 6, 0, 6, 6, 0]);
    assert_eq!(cell(6, 82), [0; 7]);
    assert_eq!(cell(7, 82), [14, 17, 19, 21, 25, 17, 14]);
}

#[test]
fn reserve_preserves_pixels_but_resets_style_path_ctm_and_save_stack() {
    use serde_json::json;
    let mut service = CanvasService::default();
    service
        .commit(style_frame(&[
            ("setFillStyle", json!(["red"])),
            ("fillRect", json!([0, 0, 2, 2])),
            ("moveTo", json!([0, 20])),
            ("lineTo", json!([20, 20])),
            ("save", json!([])),
            ("translate", json!([32, 0])),
            ("setGlobalAlpha", json!([0.25])),
            ("setLineDash", json!([[2, 2]])),
        ]))
        .unwrap();
    let mut next = style_frame(&[
        ("restore", json!([])),
        ("fillRect", json!([4, 0, 2, 2])),
        ("stroke", json!([])),
    ]);
    next.reserve = true;
    let image = service.commit(next).unwrap();
    let pixel = |x: usize, y: usize| &image.pixels[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
    assert_eq!(pixel(0, 0), [255, 0, 0, 255]);
    assert_eq!(pixel(4, 0), [0, 0, 0, 255]);
    assert_eq!(pixel(36, 0), [0, 0, 0, 0]);
    assert_eq!(pixel(10, 20), [0, 0, 0, 0]);
    assert_eq!(service.batch_starts["native-styles"], [8]);
    let mut empty = style_frame(&[]);
    empty.reserve = true;
    service.commit(empty).unwrap();
    assert_eq!(
        service.batch_starts["native-styles"],
        [8],
        "empty reserve must not grow markers"
    );
}

#[test]
fn history_and_save_budgets_reject_before_backend_and_preserve_accepted_state() {
    use serde_json::json;
    let mut service = CanvasService::default();
    let accepted = style_frame(&[
        ("setFillStyle", json!(["red"])),
        ("fillRect", json!([0, 0, 2, 2])),
    ]);
    let image = service.commit(accepted.clone()).unwrap();
    let mut rejected = style_frame(&[]);
    rejected.reserve = true;
    rejected.commands = vec![
        CanvasCommand {
            op: "save".into(),
            args: vec![]
        };
        257
    ];
    assert_eq!(
        service.commit_with_backend(rejected, |_, _| panic!("save budget entered backend")),
        Err(RenderError::InvalidCanvas(
            "canvas save depth budget exceeded".into()
        ))
    );
    let mut rejected = style_frame(&[]);
    rejected.reserve = true;
    rejected.commands = vec![
        CanvasCommand {
            op: "restore".into(),
            args: vec![]
        };
        PreparedCanvasBatch::MAX_COMMANDS - 2
    ];
    assert_eq!(
        service.commit_with_backend(rejected, |_, _| panic!("history budget entered backend")),
        Err(RenderError::InvalidCanvas(
            "canvas command budget exceeded".into()
        ))
    );
    let rejected = style_frame(&[(
        "fillText",
        json!(["a".repeat(PreparedCanvasBatch::MAX_COMMAND_BYTES), 0, 0]),
    )]);
    assert_eq!(
        service.commit_with_backend(rejected, |_, _| panic!("byte budget entered backend")),
        Err(RenderError::InvalidCanvas(
            "canvas command byte budget exceeded".into()
        ))
    );
    assert_eq!(service.snapshot("native-styles"), Some(image));
    assert_eq!(service.commands["native-styles"], accepted.commands);
    assert!(service.batch_starts["native-styles"].is_empty());
}

#[test]
fn cumulative_geometry_and_draw_work_reject_before_backend_and_preserve_pixels() {
    use serde_json::json;
    let mut service = CanvasService::default();
    let accepted = style_frame(&[("fillRect", json!([0, 0, 2, 2]))]);
    let image = service.commit(accepted.clone()).unwrap();
    let mut curves = style_frame(&[]);
    for _ in 0..1000 {
        curves.commands.extend(
            style_frame(&[
                ("moveTo", json!([0, 0])),
                ("bezierCurveTo", json!([0, 1000, 1000, 1000, 1000, 0])),
            ])
            .commands,
        );
    }
    assert_eq!(
        service.commit_with_backend(curves, |_, _| panic!("geometry budget entered backend")),
        Err(RenderError::InvalidCanvas(
            "canvas geometry vertex budget exceeded".into()
        ))
    );
    for op in ["fillRect", "clearRect", "strokeRect"] {
        let mut frame = style_frame(&[]);
        frame.width = 1024;
        frame.height = 1024;
        frame.commands = vec![
            CanvasCommand {
                op: op.into(),
                args: vec![json!(0), json!(0), json!(1024), json!(1024)]
            };
            60
        ];
        assert_eq!(
            service.commit_with_backend(frame, |_, _| panic!(
                "rectangle work budget entered backend"
            )),
            Err(RenderError::InvalidCanvas(
                "canvas geometry work budget exceeded".into()
            ))
        );
        let edge = style_frame(&[("translate", json!([1010, 1010]))]);
        let mut small = CanvasFrame {
            width: 1024,
            height: 1024,
            ..edge
        };
        small.commands.extend(vec![
            CanvasCommand {
                op: op.into(),
                args: vec![json!(0), json!(0), json!(12), json!(12)]
            };
            600
        ]);
        assert!(
            PreparedCanvasBatch::prepare(&small).is_ok(),
            "bounded artwork must fit the unchanged budget"
        );
    }
    for op in ["fill", "stroke"] {
        let mut frame = style_frame(&[("rect", json!([0, 0, 1024, 1024]))]);
        frame.width = 1024;
        frame.height = 1024;
        frame.commands.extend(vec![
            CanvasCommand {
                op: op.into(),
                args: vec![]
            };
            if op == "fill" { 300 } else { 60 }
        ]);
        assert_eq!(
            service.commit_with_backend(frame, |_, _| panic!("path work budget entered backend")),
            Err(RenderError::InvalidCanvas(
                "canvas geometry work budget exceeded".into()
            ))
        );
    }
    for op in ["fillText", "strokeText"] {
        let mut frame = style_frame(&[
            ("setFontSize", json!([512])),
            (op, json!(["a".repeat(100), 0, 0])),
        ]);
        frame.width = 1024;
        frame.height = 1024;
        assert_eq!(
            service.commit_with_backend(frame, |_, _| panic!("text work budget entered backend")),
            Err(RenderError::InvalidCanvas(
                "canvas geometry work budget exceeded".into()
            ))
        );
    }
    // Translate a large local-coordinate circle back onto the surface. The
    // shared bounds must see the radius before the repeated fills are admitted.
    let center = 1_u64 << 34;
    let mut circle = style_frame(&[
        ("translate", json!([-(center as i64), -(center as i64)])),
        ("beginPath", json!([])),
        (
            "arc",
            json!([center, center, 500, 0, std::f64::consts::TAU]),
        ),
    ]);
    circle.width = 1024;
    circle.height = 1024;
    circle.commands.extend((0..32).map(|_| CanvasCommand {
        op: "fill".into(),
        args: Vec::new(),
    }));
    assert_eq!(
        service.commit_with_backend(circle, |_, _| panic!("circle work budget entered backend")),
        Err(RenderError::InvalidCanvas(
            "canvas geometry work budget exceeded".into()
        )),
    );
    assert_eq!(service.snapshot("native-styles"), Some(image));
    assert_eq!(service.commands["native-styles"], accepted.commands);
    assert!(service.batch_starts["native-styles"].is_empty());
}

#[test]
fn surface_admission_counts_native_placeholder_axes_and_preserves_previous_frame() {
    let mut service = CanvasService::default();
    let accepted = style_frame(&[("fillRect", serde_json::json!([0, 0, 2, 2]))]);
    let image = service.commit(accepted.clone()).unwrap();
    for (width, height) in [(4096, 1025), (4_194_305, 0), (0, 4_194_305)] {
        let mut frame = style_frame(&[]);
        frame.width = width;
        frame.height = height;
        assert_eq!(
            service.commit_with_backend(frame, |_, _| panic!("surface budget entered backend")),
            Err(RenderError::InvalidCanvas(
                "canvas surface byte budget exceeded".into()
            ))
        );
    }
    for (width, height, bytes) in [
        (4096, 1024, 16 * 1024 * 1024),
        (4_194_304, 0, 0),
        (0, 4_194_304, 0),
        (0, 0, 0),
        (1, 1, 4),
    ] {
        let mut frame = style_frame(&[]);
        frame.width = width;
        frame.height = height;
        let prepared = PreparedCanvasBatch::prepare(&frame).unwrap();
        assert_eq!(prepared.byte_len, bytes);
        assert_eq!(prepared.width, width);
        assert_eq!(prepared.height, height);
    }
    assert_eq!(service.snapshot("native-styles"), Some(image));
    assert_eq!(service.commands["native-styles"], accepted.commands);
}

#[test]
fn derived_coordinate_and_inverse_overflow_reject_but_singular_stroke_is_empty() {
    use serde_json::json;
    let mut service = CanvasService::default();
    for commands in [
        vec![("scale", json!([f32::MAX, 1])), ("scale", json!([2, 1]))],
        vec![
            ("scale", json!([2, 1])),
            ("quadraticCurveTo", json!([f32::MAX, 0, 1, 1])),
        ],
        vec![
            ("scale", json!([2, 1])),
            ("bezierCurveTo", json!([1, 1, f32::MAX, 0, 1, 1])),
        ],
        vec![("fillRect", json!([f32::MAX, 0, f32::MAX, 1]))],
        vec![
            ("scale", json!([2, 1])),
            (
                "arc",
                json!([
                    0,
                    0,
                    f32::MAX,
                    std::f64::consts::FRAC_PI_2,
                    std::f64::consts::FRAC_PI_2
                ]),
            ),
        ],
        vec![("scale", json!([1e-40, 1])), ("stroke", json!([]))],
        vec![
            ("moveTo", json!([f32::MAX, 0])),
            ("lineTo", json!([f32::MAX, 1])),
            ("scale", json!([0.5, 1])),
            ("stroke", json!([])),
        ],
        vec![
            ("moveTo", json!([0, 0])),
            ("bezierCurveTo", json!([0, 1e30, 1e30, 1e30, 1e30, 0])),
        ],
        vec![("arc", json!([0, 0, 1e30, 0, std::f64::consts::TAU]))],
    ] {
        assert!(matches!(
            service.commit_with_backend(style_frame(&commands), |_, _| panic!(
                "derived invalid geometry entered backend"
            )),
            Err(RenderError::InvalidCanvas(_))
        ));
    }
    assert!(service.commands.is_empty());
    assert!(service.snapshots.is_empty());
    let frame = style_frame(&[
        ("moveTo", json!([2, 2])),
        ("lineTo", json!([32, 2])),
        ("scale", json!([0, 1])),
        ("stroke", json!([])),
    ]);
    let image = service.commit(frame).unwrap();
    assert!(image.pixels.iter().all(|byte| *byte == 0));
}

#[test]
fn save_budget_restarts_at_each_host_only_draw_boundary() {
    let mut service = CanvasService::default();
    for reserve in [false, true] {
        let mut frame = style_frame(&[]);
        frame.reserve = reserve;
        frame.commands = vec![
            CanvasCommand {
                op: "save".into(),
                args: vec![]
            };
            PreparedCanvasBatch::MAX_SAVE_DEPTH
        ];
        service.commit(frame).unwrap();
    }
    assert_eq!(service.batch_starts["native-styles"], [256]);
    for op in ["ResetState", "resetState"] {
        assert_eq!(
            CanvasCommand::from_value(&serde_json::json!({"op":op,"args":[]})),
            Err(RenderError::UnsupportedCanvasCommand(op.into()))
        );
    }
    assert_eq!(CanvasRasterState::default().font_size, 10.0);
}

#[cfg(feature = "skia-backend")]
#[test]
fn native_internal_reset_preserves_callers_clip_matrix_and_save_depth() {
    use serde_json::json;
    let mut surface = skia::surfaces::raster_n32_premul((64, 56)).unwrap();
    let canvas = surface.canvas();
    canvas.clear(skia::Color::TRANSPARENT);
    canvas.save();
    canvas.translate((8, 0));
    canvas.clip_rect(skia::Rect::from_xywh(0.0, 0.0, 8.0, 8.0), None, false);
    let depth = canvas.save_count();
    let matrix = canvas.local_to_device();
    let clip = canvas.local_clip_bounds();
    let frame = style_frame(&[
        ("setFillStyle", json!(["red"])),
        ("save", json!([])),
        ("translate", json!([100, 0])),
        ("restore", json!([])),
        ("restore", json!([])),
        ("fillRect", json!([0, 0, 64, 56])),
    ]);
    let prepared =
        PreparedCanvasBatch::prepare_batches(&frame, &[4], &BTreeMap::new(), &BTreeMap::new())
            .unwrap();
    execute_native_canvas(canvas, &prepared, &mut NativeFonts::new()).unwrap();
    assert_eq!(canvas.save_count(), depth);
    assert_eq!(canvas.local_to_device(), matrix);
    assert_eq!(canvas.local_clip_bounds(), clip);
    let image = native_raster::readback_native(&mut surface, 1, 64, 56).unwrap();
    assert_eq!(
        &image.pixels[(2 * 64 + 10) * 4..(2 * 64 + 10) * 4 + 4],
        [0, 0, 0, 255]
    );
    assert_eq!(image.pixels[(2 * 64 + 2) * 4 + 3], 0);
    assert_eq!(image.pixels[(2 * 64 + 20) * 4 + 3], 0);
}

#[cfg(feature = "skia-backend")]
#[test]
fn native_error_restores_callers_clip_matrix_and_save_depth() {
    use serde_json::json;
    let mut surface = skia::surfaces::raster_n32_premul((64, 56)).unwrap();
    let canvas = surface.canvas();
    canvas.save();
    canvas.translate((8, 0));
    canvas.clip_rect(skia::Rect::from_xywh(0.0, 0.0, 8.0, 8.0), None, false);
    let depth = canvas.save_count();
    let matrix = canvas.local_to_device();
    let clip = canvas.local_clip_bounds();
    let frame = style_frame(&[
        ("save", json!([])),
        ("translate", json!([1, 0])),
        ("setLineDash", json!([[1e-8, 1e-8]])),
        ("moveTo", json!([0, 2])),
        ("lineTo", json!([64, 2])),
        ("stroke", json!([])),
    ]);
    let prepared = PreparedCanvasBatch::prepare(&frame).unwrap();
    assert_eq!(
        execute_native_canvas(canvas, &prepared, &mut NativeFonts::new()),
        Err(RenderError::Unsupported("skia-canvas-dash-complexity"))
    );
    assert_eq!(canvas.save_count(), depth);
    assert_eq!(canvas.local_to_device(), matrix);
    assert_eq!(canvas.local_clip_bounds(), clip);
}

#[cfg(feature = "skia-backend")]
#[test]
fn native_zero_width_strokes_match_software_zero_coverage() {
    use serde_json::json;
    let frame = style_frame(&[
        ("setLineWidth", json!([0])),
        ("moveTo", json!([2, 2])),
        ("lineTo", json!([30, 2])),
        ("stroke", json!([])),
        ("strokeRect", json!([4, 4, 20, 20])),
        ("strokeText", json!(["A", 4, 20])),
    ]);
    let software = crate::rasterize_canvas(&frame).unwrap();
    let native = CanvasService::default().commit(frame).unwrap();
    assert!(software.pixels.iter().all(|value| *value == 0));
    assert_eq!(native.pixels, software.pixels);
}

#[cfg(feature = "skia-backend")]
#[test]
fn native_dashed_line_matches_software_interior_pixels_and_restores_saved_style() {
    use serde_json::json;

    for offset in [-2.0, 0.0, 2.0] {
        let frame = style_frame(&[
            ("setLineWidth", json!([2])),
            ("setLineDash", json!([[2, 2], offset])),
            ("save", json!([])),
            ("setLineDash", json!([[]])),
            ("beginPath", json!([])),
            ("moveTo", json!([0, 6])),
            ("lineTo", json!([16, 6])),
            ("stroke", json!([])),
            ("restore", json!([])),
            ("beginPath", json!([])),
            ("moveTo", json!([0, 2])),
            ("lineTo", json!([16, 2])),
            ("stroke", json!([])),
        ]);
        let expected = crate::rasterize_canvas(&frame).unwrap();
        let actual = CanvasService::default().commit(frame).unwrap();
        let alpha = |snapshot: &RenderSnapshot, x: usize, y: usize| {
            snapshot.pixels[(y * snapshot.width as usize + x) * 4 + 3]
        };
        for x in 0..16 {
            assert_eq!(alpha(&actual, x, 1), alpha(&expected, x, 1));
            assert_eq!(alpha(&actual, x, 5), 255);
        }
        assert!((0..16).any(|x| alpha(&actual, x, 1) == 0));
        assert!((0..16).any(|x| alpha(&actual, x, 1) == 255));
    }
}

#[cfg(feature = "skia-backend")]
#[test]
fn native_text_alignment_and_baselines_apply_to_fill_and_stroke_and_restore() {
    use serde_json::json;

    // Use the renderer's explicit missing-font path: the glyph oracle is
    // deterministic and all positioning is independent of OS font choice.
    let draw = |commands: &[(&str, serde_json::Value)]| {
        let mut service = CanvasService {
            native_fonts: NativeFonts::from_manager(skia::FontMgr::empty()),
            ..Default::default()
        };
        service.commit(style_frame(commands)).unwrap()
    };
    for text_op in ["fillText", "strokeText"] {
        for (align, x) in [
            ("start", 32.0),
            ("left", 32.0),
            ("center", 20.0),
            ("end", 8.0),
            ("right", 8.0),
        ] {
            for (baseline, y) in [
                ("alphabetic", 16.0),
                ("top", 32.0),
                ("hanging", 28.8),
                ("middle", 24.0),
                ("ideographic", 16.0),
                ("bottom", 16.0),
            ] {
                let actual = draw(&[
                    ("setFontSize", json!([16])),
                    ("setTextAlign", json!([align])),
                    ("setTextBaseline", json!([baseline])),
                    (text_op, json!(["AA", 32, 16])),
                ]);
                let expected =
                    draw(&[("setFontSize", json!([16])), (text_op, json!(["AA", x, y]))]);
                assert_eq!(
                    actual.pixels, expected.pixels,
                    "native {text_op}/{align}/{baseline} positioning"
                );
                assert!(actual.pixels.chunks(4).any(|pixel| pixel[3] != 0));
            }
        }
        let restored = draw(&[
            ("setFontSize", json!([16])),
            ("save", json!([])),
            ("setTextAlign", json!(["right"])),
            ("setTextBaseline", json!(["top"])),
            ("restore", json!([])),
            (text_op, json!(["AA", 8, 16])),
        ]);
        let expected = draw(&[
            ("setFontSize", json!([16])),
            (text_op, json!(["AA", 8, 16])),
        ]);
        assert_eq!(restored.pixels, expected.pixels);
    }
}

#[cfg(feature = "skia-backend")]
#[test]
fn native_style_frames_preserve_atomic_history_and_service_isolation() {
    use serde_json::json;

    let mut first = CanvasService::default();
    let mut accepted = style_frame(&[
        ("setLineDash", json!([[2, 2]])),
        ("setTextAlign", json!(["center"])),
        ("setTextBaseline", json!(["middle"])),
        ("fillRect", json!([0, 0, 4, 4])),
    ]);
    let snapshot = first.commit(accepted.clone()).unwrap();
    let second = CanvasService::default();
    assert!(second.snapshot("native-styles").is_none());
    accepted.frame_id = 2;
    accepted.reserve = true;
    accepted.commands.push(CanvasCommand {
        op: "setLineDash".into(),
        args: vec![json!([1e100, 1])],
    });
    canvas_work_probes::reset();
    assert!(matches!(
        first.commit(accepted),
        Err(RenderError::InvalidCanvas(_))
    ));
    assert_eq!(canvas_work_probes::counts(), Default::default());
    assert_eq!(first.snapshot("native-styles"), Some(snapshot));
    assert_eq!(first.commands["native-styles"].len(), 4);
}

#[cfg(feature = "skia-backend")]
#[test]
fn native_dash_expansion_rejection_preserves_committed_history_and_pixels() {
    use serde_json::json;

    let mut service = CanvasService::default();
    let accepted = style_frame(&[("fillRect", json!([0, 0, 4, 4]))]);
    let snapshot = service.commit(accepted.clone()).unwrap();
    for commands in [
        vec![
            ("setLineDash", json!([[1e-8, 1e-8]])),
            ("beginPath", json!([])),
            ("moveTo", json!([0, 2])),
            ("lineTo", json!([64, 2])),
            ("stroke", json!([])),
        ],
        vec![
            ("setLineDash", json!([[1e-8, 1e-8]])),
            ("strokeRect", json!([0, 0, 32, 32])),
        ],
    ] {
        let mut rejected = style_frame(&commands);
        rejected.reserve = true;
        assert_eq!(
            service.commit(rejected),
            Err(RenderError::Unsupported("skia-canvas-dash-complexity"))
        );
        assert_eq!(service.snapshot("native-styles"), Some(snapshot.clone()));
        assert_eq!(service.commands["native-styles"], accepted.commands);
    }
}

#[cfg(feature = "skia-backend")]
#[test]
fn native_compound_text_rejections_never_replace_committed_pixels_or_history() {
    use serde_json::json;

    let mut service = CanvasService {
        native_fonts: NativeFonts::from_manager(skia::FontMgr::empty()),
        ..Default::default()
    };
    let accepted = style_frame(&[("fillRect", json!([0, 0, 4, 4]))]);
    let snapshot = service.commit(accepted.clone()).unwrap();
    let dashed_text = style_frame(&[
        ("setLineDash", json!([[2, 2]])),
        ("strokeText", json!(["A", 8, 16])),
    ]);
    assert_eq!(
        service.commit(dashed_text),
        Err(RenderError::UnsupportedCanvasCommand(
            "strokeText with line dash".into()
        ))
    );
    let oversized_text = style_frame(&[
        ("setFontSize", json!([f32::MAX])),
        ("fillText", json!(["AA", 0, 16])),
    ]);
    assert!(matches!(
        service.commit(oversized_text),
        Err(RenderError::InvalidCanvas(_))
    ));
    assert_eq!(service.snapshot("native-styles"), Some(snapshot));
    assert_eq!(service.commands["native-styles"], accepted.commands);
}

#[test]
fn owned_transfer_preserves_allocations_and_the_borrowed_ids_api() -> Result<(), RenderError> {
    let mut service = CanvasService::default();
    let accepted = service.commit(CanvasFrame {
        frame_id: 1,
        canvas_id: "owned".into(),
        width: 1,
        height: 1,
        reserve: false,
        bitmaps: Vec::new(),
        commands: vec![
            CanvasCommand {
                op: "setFillStyle".into(),
                args: vec![serde_json::json!("red")],
            },
            CanvasCommand {
                op: "fillRect".into(),
                args: vec![
                    serde_json::json!(0),
                    serde_json::json!(0),
                    serde_json::json!(1),
                    serde_json::json!(1),
                ],
            },
        ],
    })?;
    let pixels = service
        .snapshots
        .get("owned")
        .map(|frame| frame.pixels.as_ptr());
    let commands = service.commands.get("owned").map(|batch| batch.as_ptr());
    assert!(pixels.is_some());
    assert!(commands.is_some());
    let mode = ValidatedPageRenderMode::new(PageRenderMode::ExternalFrame)?;
    let renderer = SkiaRenderer::new_with_validated_mode_and_canvas(mode, service);
    assert_eq!(
        renderer
            .canvas
            .snapshots
            .get("owned")
            .map(|frame| frame.pixels.as_ptr()),
        pixels
    );
    assert_eq!(
        renderer
            .canvas
            .commands
            .get("owned")
            .map(|batch| batch.as_ptr()),
        commands
    );
    assert_eq!(renderer.canvas_snapshot("owned"), Some(accepted));
    assert_eq!(renderer.canvas_ids().collect::<Vec<_>>(), ["owned"]);
    assert_eq!(renderer.snapshot_revision(), 0);
    assert!(renderer.last_frame().is_none());
    assert!(!renderer.has_native_surface());
    assert!(!renderer.has_gpu_surface());
    Ok(())
}

    #[cfg(feature = "skia-gpu-gles")]
    #[test]
    fn abandon_gles_renderer_is_safe_without_current_context() {
        // This deliberately creates no EGL/GL context. The cleanup path must
        // not require a current context, even before attachment succeeded.
        let mut renderer = super::SkiaRenderer::new();
        renderer.abandon_gles_context();
        renderer.abandon_gles_context();
        assert!(!renderer.has_gles_context());
        assert!(!super::Renderer::has_gpu_surface(&renderer));
    }
    use super::*;

    fn frame() -> RenderFrame {
        RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport: Rect {
                x: 0.0,
                y: 0.0,
                width: 320.0,
                height: 640.0,
            },
            root: RenderNode::new(
                "root",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 320.0,
                    height: 640.0,
                },
            ),
        }
    }

    #[test]
    fn presentation_revision_advances_when_frame_id_is_reused_but_not_on_rejection() {
        let mut renderer = SkiaRenderer::new();
        let mut value = frame();
        value.viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 1.0,
        };
        value.root.bounds = value.viewport;
        value.root.background = Some(Color::BLACK);
        assert_eq!(renderer.snapshot_revision(), 0);
        renderer.commit(value.clone()).unwrap();
        let first = renderer.snapshot().unwrap();
        assert_eq!(renderer.snapshot_revision(), 1);
        value.root.background = Some(Color::WHITE);
        renderer.commit(value.clone()).unwrap();
        assert_eq!(renderer.snapshot_revision(), 2);
        let second = renderer.snapshot().unwrap();
        assert_eq!(first.frame_id, second.frame_id);
        assert_ne!(first.pixels, second.pixels);
        value.root.opacity = -1.0;
        assert!(renderer.commit(value).is_err());
        assert_eq!(renderer.snapshot_revision(), 2);
        assert_eq!(renderer.snapshot_ref(), Some(&second));
        // The standalone deterministic renderer owns the same publication
        // counter used by native and frame-export presentations.
        let mut software = SoftwareRenderer::new();
        software.commit(frame()).unwrap();
        assert_eq!(software.snapshot_revision(), 1);
        software.commit(frame()).unwrap();
        assert_eq!(software.snapshot_revision(), 2);
    }

    #[test]
    fn accepted_target_is_published_only_with_a_successful_page_commit() {
        for mode in [PageRenderMode::Raster, PageRenderMode::ExternalFrame] {
            let mut renderer = SkiaRenderer::new();
            renderer.configure_page_render_mode(mode).unwrap();
            let mut value = frame();
            value.viewport.width = 2.25;
            value.viewport.height = 3.25;
            value.root.bounds = value.viewport;
            assert_eq!(renderer.accepted_render_target(), None);
            let target = renderer
                .configure_render_target(value.viewport, 1.0)
                .unwrap();
            assert_eq!(renderer.accepted_render_target(), None);
            renderer.commit(value.clone()).unwrap();
            let revision = renderer.snapshot_revision();
            assert_eq!(renderer.accepted_render_target(), Some(target));
            assert_eq!(
                target,
                RenderTargetSize {
                    width: 3,
                    height: 4
                }
            );
            // Staging a resize has no authority over the retained publication.
            let mut next = value.clone();
            next.viewport.width = 5.0;
            next.root.bounds = next.viewport;
            let staged = renderer
                .configure_render_target(next.viewport, 1.0)
                .unwrap();
            let mut invalid = next.clone();
            invalid.root.opacity = f32::NAN;
            assert!(renderer.commit(invalid).is_err());
            assert_eq!(renderer.accepted_render_target(), Some(target));
            assert_eq!(renderer.snapshot_revision(), revision);
            renderer.capture_snapshot().unwrap();
            renderer
                .commit_canvas(CanvasFrame {
                    frame_id: 100,
                    canvas_id: "unrelated".into(),
                    width: 1,
                    height: 1,
                    reserve: false,
                    bitmaps: Vec::new(),
                    commands: Vec::new(),
                })
                .unwrap();
            assert_eq!(renderer.accepted_render_target(), Some(target));
            assert_eq!(renderer.snapshot_revision(), revision);
            renderer.commit(next).unwrap();
            assert_eq!(renderer.accepted_render_target(), Some(staged));
            assert_eq!(renderer.snapshot_revision(), revision + 1);
        }
    }

    #[cfg(not(feature = "skia-backend"))]
    #[test]
    fn software_target_pin_preserves_existing_wide_viewport_support() {
        let mut renderer = SkiaRenderer::new();
        let mut value = frame();
        value.viewport.width = 4097.0;
        value.viewport.height = 1.0;
        value.root.bounds = value.viewport;
        renderer.commit(value.clone()).unwrap();
        let accepted = RenderTargetSize {
            width: 4097,
            height: 1,
        };
        assert_eq!(renderer.accepted_render_target(), Some(accepted));
        let snapshot = renderer.snapshot_ref().unwrap();
        assert_eq!((snapshot.width, snapshot.height), (4097, 1));
        let revision = renderer.snapshot_revision();
        // RenderTargetSize's density budget is not a new software commit
        // restriction. A rejected staging request cannot alter the old pin.
        assert!(renderer
            .configure_render_target(value.viewport, 1.0)
            .is_err());
        assert_eq!(renderer.accepted_render_target(), Some(accepted));
        assert_eq!(renderer.snapshot_revision(), revision);
        renderer.set_render_scale(1.0).unwrap();
        assert_eq!(renderer.accepted_render_target(), Some(accepted));
        assert_eq!(renderer.snapshot_revision(), revision);
    }

    #[test]
    fn render_target_size_is_independent_ceil_and_bounded() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 375.0,
            height: 667.0,
        };
        for scale in [1.0, 1.5, 2.0, 3.0, 4.0] {
            let target = RenderTargetSize::for_viewport(viewport, scale).unwrap();
            assert_eq!(target.width, (375.0_f64 * scale).ceil() as u32);
            assert_eq!(target.height, (667.0_f64 * scale).ceil() as u32);
        }
        for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                RenderTargetSize::for_viewport(viewport, scale),
                Err(RenderError::InvalidRenderTarget)
            );
        }
        assert_eq!(
            RenderTargetSize::for_viewport(viewport, 5.0),
            Err(RenderError::RenderTargetBudgetExceeded)
        );
        let too_wide = Rect {
            width: 4097.0,
            ..viewport
        };
        assert_eq!(
            RenderTargetSize::for_viewport(too_wide, 1.0),
            Err(RenderError::RenderTargetBudgetExceeded)
        );
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn density_rasterizes_physical_pixels_and_keeps_logical_frame_atomic() {
        let mut renderer = SkiaRenderer::new();
        let mut logical = frame();
        logical.viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        logical.root.bounds = Rect {
            x: 2.0,
            y: 2.0,
            width: 2.0,
            height: 2.0,
        };
        logical.root.background = Some(Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        });
        renderer.commit(logical.clone()).unwrap();
        for scale in [1.5, 2.0, 3.0, 4.0, 1.0] {
            let revision = renderer.snapshot_revision();
            renderer.set_render_scale(scale).unwrap();
            assert!(renderer.snapshot_revision() > revision);
            let target = RenderTargetSize::for_viewport(logical.viewport, scale).unwrap();
            let snapshot = renderer.snapshot_ref().unwrap();
            assert_eq!(
                (snapshot.width, snapshot.height),
                (target.width, target.height)
            );
            let x = (3.0 * scale) as usize;
            let offset = (x * snapshot.stride as usize) + x * 4;
            assert_eq!(&snapshot.pixels[offset..offset + 4], &[255, 0, 0, 255]);
            assert_eq!(&snapshot.pixels[0..4], &[0, 0, 0, 0]);
            assert_eq!(renderer.last_frame(), Some(&logical));
        }
        let accepted = renderer.snapshot().unwrap();
        let revision = renderer.snapshot_revision();
        assert!(renderer.set_render_scale(500.0).is_err());
        assert_eq!(renderer.snapshot_revision(), revision);
        assert_eq!(renderer.render_scale(), 1.0);
        assert_eq!(renderer.snapshot_ref(), Some(&accepted));
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_readback_reservation_initializes_pixels_and_reports_capacity_failure() {
        assert_eq!(
            native_raster::allocate_readback_pixels(17).unwrap(),
            vec![0; 17]
        );
        assert_eq!(
            native_raster::allocate_readback_pixels(usize::MAX),
            Err(RenderError::PixelBufferAllocationFailed)
        );
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn density_readback_allocation_failure_retains_target_and_recovers() {
        let mut renderer = SkiaRenderer::new();
        let logical = frame();
        renderer.commit(logical.clone()).unwrap();
        let accepted = renderer.snapshot().unwrap();
        let revision = renderer.snapshot_revision();
        let render_ms = renderer.last_render_ms();
        let accepted_target = renderer.accepted_render_target();
        let target = RenderTargetSize::for_viewport(logical.viewport, 2.0).unwrap();

        let error = renderer
            .set_render_scale_with_commit(2.0, |renderer, frame| {
                renderer.commit_native_frame(frame, |surface, frame_id, width, height| {
                    assert_eq!((width, height), (target.width, target.height));
                    native_raster::readback_native_with_allocator(
                        surface,
                        frame_id,
                        width,
                        height,
                        |byte_len| {
                            assert_eq!(byte_len, (width * height * 4) as usize);
                            // Deterministic capacity overflow exercises the real
                            // fallible reservation without exhausting process memory.
                            native_raster::allocate_readback_pixels(usize::MAX)
                        },
                    )
                })
            })
            .unwrap_err();
        assert_eq!(error, RenderError::PixelBufferAllocationFailed);
        assert_eq!(renderer.render_scale(), 1.0);
        assert_eq!(renderer.snapshot_revision(), revision);
        assert_eq!(renderer.last_render_ms(), render_ms);
        assert_eq!(renderer.accepted_render_target(), accepted_target);
        assert_eq!(renderer.last_frame(), Some(&logical));
        assert_eq!(renderer.snapshot_ref(), Some(&accepted));

        renderer.set_render_scale(2.0).unwrap();
        assert_eq!(renderer.render_scale(), 2.0);
        assert_eq!(renderer.snapshot_revision(), revision + 1);
        assert_eq!(renderer.accepted_render_target(), Some(target));
        assert_eq!(renderer.last_frame(), Some(&logical));
        let snapshot = renderer.snapshot_ref().unwrap();
        assert_eq!(
            (snapshot.width, snapshot.height),
            (target.width, target.height)
        );
    }

    #[cfg(not(feature = "skia-backend"))]
    #[test]
    fn software_density_repaints_full_resolution_and_preserves_logical_frame() {
        let mut renderer = SkiaRenderer::new();
        renderer.commit(frame()).unwrap();
        let old_revision = renderer.snapshot_revision();
        renderer.set_render_scale(2.0).unwrap();
        assert_eq!(renderer.render_scale(), 2.0);
        assert_eq!(renderer.snapshot_revision(), old_revision + 1);
        assert_eq!(renderer.last_frame().unwrap().viewport.width, 320.0);
        let snapshot = renderer.snapshot_ref().unwrap();
        assert_eq!((snapshot.width, snapshot.height), (640, 1280));
    }

    #[cfg(not(feature = "skia-backend"))]
    #[test]
    fn binary_metadata_keeps_layout_and_byte_ranges_without_serializing_pixels() {
        let frame = RenderFrame {
            frame_id: 1,
            viewport: Rect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            root: RenderNode::new(
                "root",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
            ),
            images: [
                (
                    "a".into(),
                    Arc::new(ImageResource {
                        width: 1,
                        height: 1,
                        pixels: vec![1, 2, 3, 255],
                    }),
                ),
                (
                    "b".into(),
                    Arc::new(ImageResource {
                        width: 1,
                        height: 1,
                        pixels: vec![5, 6, 7, 128],
                    }),
                ),
            ]
            .into(),
        };
        let metadata: serde_json::Value =
            serde_json::from_slice(&frame.binary_metadata_json().unwrap()).unwrap();
        let full = serde_json::to_value(&frame).unwrap();
        assert_eq!(metadata["root"], full["root"]);
        assert_eq!(metadata["viewport"], full["viewport"]);
        assert_eq!(metadata["images"]["a"]["offset"], 0);
        assert_eq!(metadata["images"]["b"]["offset"], 4);
        assert_eq!(metadata["images"]["b"]["length"], 4);
        assert!(metadata["images"]["a"].get("pixels").is_none());
    }

    #[test]
    fn software_rasterizer_maps_logical_geometry_to_physical_pixels() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 1.0,
        };
        let mut root = RenderNode::new("root", viewport);
        let mut child = RenderNode::new(
            "thin-edge",
            Rect {
                x: 1.0,
                y: 0.0,
                width: 0.5,
                height: 1.0,
            },
        );
        child.background = Some(Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        });
        root.children.push(child);
        let frame = RenderFrame {
            frame_id: 1,
            viewport,
            root,
            images: BTreeMap::new(),
        };

        for scale in [1u32, 2, 3] {
            let physical = SoftwareRenderer::rasterize_at_size(
                &frame,
                viewport.width as u32 * scale,
                viewport.height as u32 * scale,
            )
            .unwrap();
            assert_eq!((physical.width, physical.height), (2 * scale, scale));

            let edge_x = (1.25 * scale as f32).floor() as usize;
            let offset = edge_x * 4;
            assert_eq!(&physical.pixels[offset..offset + 4], &[255, 0, 0, 255]);
            assert_eq!(&physical.pixels[0..4], &[0; 4]);
        }
    }

    #[test]
    fn commits_a_batch_frame() {
        let mut renderer = SkiaRenderer::new();
        renderer.commit(frame()).expect("valid frame");
        assert_eq!(renderer.last_frame().map(|frame| frame.frame_id), Some(1));
    }

    #[test]
    fn external_density_changes_only_target_and_preserves_logical_frame() {
        let mut renderer = SkiaRenderer::new_frame_export_only();
        let value = frame();
        renderer.commit(value.clone()).unwrap();
        let revision = renderer.snapshot_revision();
        renderer.set_render_scale(2.0).unwrap();
        assert_eq!(renderer.last_frame(), Some(&value));
        assert_eq!(renderer.render_scale(), 2.0);
        assert_eq!(renderer.snapshot_revision(), revision + 1);
        assert!(renderer.snapshot_ref().is_none());
        assert!(!renderer.has_native_surface());
        assert!(!renderer.has_gpu_surface());
        assert!(renderer.set_render_scale(100.0).is_err());
        assert_eq!(renderer.render_scale(), 2.0);
        assert_eq!(renderer.snapshot_revision(), revision + 1);
    }

    #[test]
    fn accepted_layout_repaint_compares_the_pin_after_density_was_staged() {
        let mut renderer = SkiaRenderer::new_frame_export_only();
        let value = frame();
        renderer.commit(value.clone()).unwrap();
        let revision = renderer.snapshot_revision();
        let target = renderer
            .configure_render_target(value.viewport, 2.0)
            .unwrap();
        assert_ne!(renderer.accepted_render_target(), Some(target));
        renderer.repaint_accepted_layout(2.0).unwrap();
        assert_eq!(renderer.snapshot_revision(), revision + 1);
        assert_eq!(renderer.accepted_render_target(), Some(target));
        assert_eq!(renderer.last_frame(), Some(&value));
        assert!(renderer.snapshot_ref().is_none());
        renderer.repaint_accepted_layout(2.0).unwrap();
        assert_eq!(renderer.snapshot_revision(), revision + 1);
        // Cancelling staged density back to the accepted target only changes
        // configuration; no extra commit, readback or page revision is needed.
        renderer
            .configure_render_target(value.viewport, 3.0)
            .unwrap();
        renderer.repaint_accepted_layout(2.0).unwrap();
        assert_eq!(renderer.render_scale(), 2.0);
        assert_eq!(renderer.snapshot_revision(), revision + 1);
    }

    #[test]
    fn accepted_layout_repaint_rejection_keeps_staged_config_and_publication() {
        let mut renderer = SkiaRenderer::new_frame_export_only();
        assert_eq!(
            renderer.repaint_accepted_layout(2.0),
            Err(RenderError::Unsupported("accepted-page-frame-missing"))
        );
        let value = frame();
        renderer.commit(value.clone()).unwrap();
        let revision = renderer.snapshot_revision();
        let accepted = renderer.accepted_render_target();
        renderer
            .configure_render_target(value.viewport, 3.0)
            .unwrap();
        let error = renderer
            .repaint_accepted_layout_with_commit(2.0, |renderer, mut frame| {
                frame.root.opacity = f32::NAN;
                renderer.commit(frame)
            })
            .unwrap_err();
        assert_eq!(error, RenderError::InvalidOpacity);
        assert_eq!(renderer.render_scale(), 3.0);
        assert_eq!(renderer.snapshot_revision(), revision);
        assert_eq!(renderer.accepted_render_target(), accepted);
        assert_eq!(renderer.last_frame(), Some(&value));
        assert!(renderer.repaint_accepted_layout(f64::NAN).is_err());
        assert_eq!(renderer.render_scale(), 3.0);
        assert_eq!(renderer.snapshot_revision(), revision);
        renderer.repaint_accepted_layout(2.0).unwrap();
        assert_eq!(renderer.render_scale(), 2.0);
        assert_eq!(renderer.snapshot_revision(), revision + 1);
    }

    #[test]
    fn accepted_layout_repaint_revisions_numeric_density_when_targets_collide() {
        let mut renderer = SkiaRenderer::new_frame_export_only();
        let mut value = frame();
        value.viewport.width = 1.0;
        value.viewport.height = 1.0;
        value.root.bounds = value.viewport;
        let accepted = renderer
            .configure_render_target(value.viewport, 1.5)
            .unwrap();
        renderer.commit(value.clone()).unwrap();
        let revision = renderer.snapshot_revision();
        let staged = renderer
            .configure_render_target(value.viewport, 2.0)
            .unwrap();
        assert_eq!(accepted, staged);
        renderer.repaint_accepted_layout(2.0).unwrap();
        assert_eq!(renderer.render_scale(), 2.0);
        assert_eq!(renderer.snapshot_revision(), revision + 1);
        assert_eq!(renderer.accepted_render_scale(), Some(2.0));
        assert_eq!(renderer.accepted_render_target(), Some(accepted));
        assert_eq!(renderer.last_frame(), Some(&value));
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn colliding_numeric_densities_draw_identical_native_pixels() {
        let mut value = frame();
        value.viewport.width = 1.0;
        value.viewport.height = 1.0;
        value.root = RenderNode::new(
            "fractional",
            Rect {
                x: 0.125,
                y: 0.125,
                width: 0.5,
                height: 0.5,
            },
        );
        value.root.background = Some(Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        });
        let mut snapshots = Vec::new();
        for scale in [1.5, 2.0] {
            // Independent renderers force both paths through real native paint;
            // equality cannot come from the retained-repaint no-op itself.
            let mut renderer = SkiaRenderer::new();
            renderer
                .configure_render_target(value.viewport, scale)
                .unwrap();
            renderer.commit(value.clone()).unwrap();
            let snapshot = renderer.snapshot_ref().unwrap().clone();
            assert_eq!((snapshot.width, snapshot.height), (2, 2));
            assert!(snapshot.pixels.chunks(4).any(|pixel| pixel[3] != 0));
            assert!(snapshot.pixels.chunks(4).any(|pixel| pixel[3] != 255));
            snapshots.push(snapshot);
        }
        assert_eq!(snapshots[0].pixels, snapshots[1].pixels);
    }

    #[test]
    fn presentation_owner_cannot_change_after_a_page_was_accepted() {
        let mut renderer = SkiaRenderer::new();
        renderer.commit(frame()).unwrap();
        let pixels = renderer.snapshot();
        let revision = renderer.snapshot_revision();
        assert!(renderer
            .configure_page_render_mode(PageRenderMode::ExternalFrame)
            .is_err());
        assert_eq!(renderer.page_render_mode(), PageRenderMode::Raster);
        assert_eq!(renderer.snapshot(), pixels);
        assert_eq!(renderer.snapshot_revision(), revision);
    }

    #[cfg(not(any(
        feature = "skia-gpu-gles",
        all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        )
    )))]
    #[test]
    fn native_gpu_requires_a_compiled_gpu_backend() {
        assert!(matches!(
            SkiaRenderer::new_native_gpu(),
            Err(RenderError::Unsupported("native-gpu-backend-not-compiled"))
        ));
    }

    #[cfg(any(
        feature = "skia-gpu-gles",
        all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        )
    ))]
    #[test]
    fn gpu_commit_prepares_images_without_a_page_raster_or_readback() {
        let mut renderer = SkiaRenderer::new_native_gpu().unwrap();
        let mut value = frame();
        value.viewport.width = 2.0;
        value.viewport.height = 2.0;
        value.root.bounds = value.viewport;
        value.root.background = Some(Color::WHITE);
        value.images.insert(
            "sample".into(),
            std::sync::Arc::new(ImageResource {
                width: 1,
                height: 1,
                pixels: vec![255, 255, 255, 255],
            }),
        );
        value.root.image = Some(RenderImage {
            resource: "sample".into(),
            mode: ImageMode::ScaleToFill,
        });
        renderer.commit(value.clone()).unwrap();
        assert_eq!(renderer.native_images.len(), 1);
        assert!(renderer.native_surface.is_none());
        assert!(renderer.native_snapshot.is_none());
        assert!(renderer.snapshot().is_none());
        assert!(renderer.software_fallback.last_snapshot.is_none());
        assert_eq!(renderer.backend_name(), "skia-gpu-pending");
        assert!(!renderer.has_gpu_surface());
        let revision = renderer.snapshot_revision();
        // Diagnostics are explicit and preserve the accepted/presented state.
        let accepted_target = renderer.accepted_render_target();
        renderer
            .configure_render_target(value.viewport, 3.0)
            .unwrap();
        let snapshot = renderer.capture_snapshot().unwrap().unwrap();
        assert_eq!((snapshot.width, snapshot.height), (2, 2));
        assert_eq!(snapshot.pixels, [255; 16]);
        assert_eq!(renderer.accepted_render_target(), accepted_target);
        assert!(renderer.native_surface.is_none());
        assert!(!renderer.has_gpu_surface());
        assert_eq!(renderer.snapshot_revision(), revision);
        // Rejected commits preserve both the prepared frame and diagnostics.
        let mut invalid = value.clone();
        invalid.root.opacity = f32::NAN;
        assert!(renderer.commit(invalid).is_err());
        assert_eq!(renderer.snapshot(), Some(snapshot));
        assert_eq!(renderer.last_frame(), Some(&value));
        assert_eq!(renderer.accepted_render_target(), accepted_target);
        renderer
            .configure_render_target(value.viewport, 1.0)
            .unwrap();
        renderer.set_render_scale(2.0).unwrap();
        assert!(renderer.snapshot().is_none());
        assert_eq!(renderer.last_frame(), Some(&value));
        let snapshot = renderer.capture_snapshot().unwrap().unwrap();
        assert_eq!((snapshot.width, snapshot.height), (4, 4));
        assert_eq!(snapshot.pixels, [255; 64]);
    }

    #[test]
    fn external_frame_commits_export_ir_without_allocating_a_page_surface() {
        let mut renderer = SkiaRenderer::new_frame_export_only();
        let mut submitted = frame();
        submitted.viewport.width = 1.0;
        submitted.viewport.height = 1.0;
        submitted.root.bounds = submitted.viewport;
        submitted.root.background = Some(Color {
            red: 12,
            green: 34,
            blue: 56,
            alpha: 255,
        });
        renderer.commit(submitted.clone()).unwrap();
        assert_eq!(renderer.last_frame(), Some(&submitted));
        assert_eq!(renderer.backend_name(), "external-frame-export");
        assert!(!renderer.has_native_surface());
        assert!(!renderer.has_gpu_surface());
        assert!(renderer.software_fallback.last_snapshot.is_none());
        #[cfg(feature = "skia-backend")]
        {
            assert!(renderer.native_surface.is_none());
            assert!(renderer.native_snapshot.is_none());
        }

        // Readback is explicitly requested software diagnostics; it neither
        // caches a page bitmap nor changes the backend/surface claim.
        let diagnostic = renderer.snapshot().unwrap();
        assert_eq!(diagnostic.pixels, [12, 34, 56, 255]);
        assert!(renderer.software_fallback.last_snapshot.is_none());
        assert_eq!(renderer.backend_name(), "external-frame-export");
        assert!(!renderer.has_gpu_surface());

        let mut invalid = submitted.clone();
        invalid.frame_id = 2;
        invalid.root.opacity = f32::NAN;
        assert!(renderer.commit(invalid).is_err());
        assert_eq!(renderer.last_frame(), Some(&submitted));
        assert!(renderer.software_fallback.last_snapshot.is_none());

        submitted.frame_id = 3;
        submitted.root.background = Some(Color::WHITE);
        renderer.commit(submitted.clone()).unwrap();
        assert_eq!(renderer.last_frame(), Some(&submitted));
        assert!(renderer.software_fallback.last_snapshot.is_none());
    }

    #[test]
    fn viewport_preflight_rejects_invalid_coordinates_and_dimensions() {
        let valid = Rect {
            x: -2.0,
            y: 4.0,
            width: 0.0,
            height: 0.0,
        };
        assert_eq!(SkiaRenderer::validate_viewport(valid), Ok(()));
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for viewport in [
                Rect {
                    x: invalid,
                    ..valid
                },
                Rect {
                    y: invalid,
                    ..valid
                },
                Rect {
                    width: invalid,
                    ..valid
                },
                Rect {
                    height: invalid,
                    ..valid
                },
            ] {
                assert_eq!(
                    SkiaRenderer::validate_viewport(viewport),
                    Err(RenderError::InvalidViewport)
                );
            }
        }
        for viewport in [
            Rect {
                width: -0.1,
                ..valid
            },
            Rect {
                height: -0.1,
                ..valid
            },
        ] {
            assert_eq!(
                SkiaRenderer::validate_viewport(viewport),
                Err(RenderError::InvalidViewport)
            );
        }
    }

    #[test]
    fn viewport_preflight_checks_ceil_limits_before_integer_casts() {
        for max_dimension in [u32::MAX, i32::MAX as u32] {
            let rounded_up = max_dimension as f32;
            let mut viewport = Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: rounded_up,
            };
            assert!(matches!(
                viewport_surface_layout(viewport, max_dimension),
                Err(RenderError::InvalidViewport)
            ));
            viewport.height = f32::from_bits(rounded_up.to_bits() - 1);
            assert!(viewport_surface_layout(viewport, max_dimension).is_ok());
        }
        let max_dimension = if cfg!(feature = "skia-backend") {
            i32::MAX as u32
        } else {
            u32::MAX
        };
        assert_eq!(
            SkiaRenderer::validate_viewport(Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: max_dimension as f32,
            }),
            Err(RenderError::InvalidViewport)
        );
    }

    #[test]
    fn viewport_preflight_checks_rgba_stride_and_vector_capacity_without_allocating() {
        assert_eq!(
            SkiaRenderer::validate_viewport(Rect {
                x: 0.0,
                y: 0.0,
                width: (1_u32 << 30) as f32,
                height: 0.0,
            }),
            Err(RenderError::PixelBufferOverflow)
        );
        // This product exceeds Vec's isize capacity on 64-bit targets and
        // checked usize multiplication on 32-bit targets.
        assert_eq!(
            rgba_buffer_layout(u32::MAX / 4, u32::MAX),
            Err(RenderError::PixelBufferOverflow)
        );
    }

    #[test]
    fn viewport_preflight_matches_committed_snapshot_and_preserves_it_on_error() {
        let mut renderer = SkiaRenderer::new();
        let mut value = frame();
        value.viewport.width = 1.25;
        value.viewport.height = 2.25;
        SkiaRenderer::validate_viewport(value.viewport).expect("allocation-free preflight");
        renderer.commit(value.clone()).expect("small valid frame");
        let snapshot = renderer.snapshot().expect("snapshot");
        assert_eq!(
            (snapshot.width, snapshot.height, snapshot.stride),
            (2, 3, 8)
        );
        value.frame_id = 2;
        value.viewport.width = (1_u32 << 30) as f32;
        assert_eq!(
            renderer.commit(value),
            Err(RenderError::PixelBufferOverflow)
        );
        assert_eq!(renderer.last_frame().map(|frame| frame.frame_id), Some(1));
        assert_eq!(renderer.snapshot(), Some(snapshot));
    }

    fn canvas_test_frame(frame_id: u64, commands: &[(&str, Value)]) -> CanvasFrame {
        CanvasFrame {
            frame_id,
            canvas_id: "main".into(),
            width: 2,
            height: 1,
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

    fn canvas_arc_frame(frame_id: u64, start: f64, end: f64, anticlockwise: bool) -> CanvasFrame {
        let mut frame = canvas_test_frame(
            frame_id,
            &[
                ("setFillStyle", serde_json::json!(["red"])),
                ("beginPath", serde_json::json!([])),
                (
                    "arc",
                    serde_json::json!([4, 4, 3, start, end, anticlockwise]),
                ),
                ("fill", serde_json::json!([])),
            ],
        );
        frame.width = 8;
        frame.height = 8;
        frame
    }

    #[test]
    fn software_arc_pixels_keep_full_half_and_zero_sweeps() {
        let tau = std::f64::consts::TAU;
        let pi = std::f64::consts::PI;
        for (start, end, anticlockwise, half) in [
            (0.0, tau, false, 0),
            (0.0, -tau, true, 0),
            (-f64::MAX, f64::MAX, false, 0),
            (f64::MAX, -f64::MAX, true, 0),
            (0.0, pi, false, 1),
            (0.0, -pi, true, -1),
        ] {
            let snapshot =
                rasterize_canvas(&canvas_arc_frame(1, start, end, anticlockwise)).unwrap();
            // Exact deterministic software golden: a radius-three disk at
            // (4,4), optionally cut along its horizontal diameter.
            for y in 0..8_usize {
                for x in 0..8_usize {
                    let dx = x as f32 + 0.5 - 4.0;
                    let dy = y as f32 + 0.5 - 4.0;
                    let inside = dx * dx + dy * dy < 9.0
                        && (half == 0 || (half > 0 && y >= 4) || (half < 0 && y < 4));
                    let index = (y * 8 + x) * 4;
                    assert_eq!(
                        &snapshot.pixels[index..index + 4],
                        if inside {
                            &[255, 0, 0, 255]
                        } else {
                            &[0, 0, 0, 0]
                        },
                        "pixel ({x},{y}), arc {start}->{end}, anticlockwise={anticlockwise}"
                    );
                }
            }
        }
        for (start, end, anticlockwise) in [
            (0.0, -tau, false),
            (0.0, tau, true),
            (0.0, -4.0 * tau, false),
            (0.0, 4.0 * tau, true),
            (f64::MAX, f64::MAX, false),
            (-0.0, 0.0, true),
        ] {
            let snapshot =
                rasterize_canvas(&canvas_arc_frame(1, start, end, anticlockwise)).unwrap();
            assert!(snapshot.pixels.iter().all(|byte| *byte == 0));
        }
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_arc_pixels_keep_direction_and_finish_for_extreme_finite_angles() {
        let pi = std::f64::consts::PI;
        let tau = std::f64::consts::TAU;
        let mut renderer = SkiaRenderer::new();
        for (start, end, anticlockwise) in [
            (0.0, pi, false),
            (0.0, -pi, true),
            (-f64::MAX, f64::MAX, false),
            (f64::MAX, -f64::MAX, true),
            (f64::MAX, -f64::MAX, false),
            (-f64::MAX, f64::MAX, true),
            (1e100, -1e100, false),
            (-1e100, 1e100, true),
        ] {
            canvas_work_probes::reset();
            let snapshot = renderer
                .commit_canvas(canvas_arc_frame(8, start, end, anticlockwise))
                .unwrap();
            assert_eq!(
                (snapshot.width, snapshot.height, snapshot.stride),
                (8, 8, 32)
            );
            assert_eq!(snapshot.pixels.len(), 8 * 8 * 4);
            assert_eq!(&snapshot.pixels[0..4], &[0, 0, 0, 0]);
            if start == 0.0 {
                let upper = (2 * 8 + 4) * 4;
                let lower = (5 * 8 + 4) * 4;
                assert_eq!(
                    &snapshot.pixels[upper..upper + 4],
                    if anticlockwise {
                        &[255, 0, 0, 255]
                    } else {
                        &[0, 0, 0, 0]
                    }
                );
                assert_eq!(
                    &snapshot.pixels[lower..lower + 4],
                    if anticlockwise {
                        &[0, 0, 0, 0]
                    } else {
                        &[255, 0, 0, 255]
                    }
                );
            }
            assert_eq!(
                canvas_work_probes::counts(),
                canvas_work_probes::Counts {
                    software_rasters: 0,
                    native_surfaces: 1,
                    native_readbacks: 1,
                }
            );
        }
        for (start, end, anticlockwise) in [
            (0.0, -tau, false),
            (0.0, tau, true),
            (f64::MAX, f64::MAX, false),
            (-0.0, 0.0, true),
        ] {
            let snapshot = renderer
                .commit_canvas(canvas_arc_frame(9, start, end, anticlockwise))
                .unwrap();
            assert!(snapshot.pixels.iter().all(|byte| *byte == 0));
        }
    }

    #[test]
    fn invalid_canvas_batch_never_enters_backend_or_replaces_accepted_state() {
        let mut renderer = SkiaRenderer::new();
        let accepted = canvas_test_frame(
            1,
            &[
                ("setFillStyle", serde_json::json!(["red"])),
                ("fillRect", serde_json::json!([0, 0, 1, 1])),
            ],
        );
        let snapshot = renderer.commit_canvas(accepted.clone()).unwrap();
        let mut rejected = canvas_test_frame(
            2,
            &[
                ("fillRect", serde_json::json!([1, 0, 1, 1])),
                // Even normalized extreme arcs must not enter painting when
                // a later command invalidates the complete batch.
                ("arc", serde_json::json!([0, 0, 1, f64::MAX, -f64::MAX])),
                ("lineTo", serde_json::json!([1, "invalid"])),
            ],
        );
        rejected.reserve = true;
        canvas_work_probes::reset();
        assert_eq!(
            renderer.canvas.commit_with_backend(rejected, |_, _| {
                panic!("a malformed batch must not enter the selected backend")
            }),
            Err(RenderError::InvalidCanvas(
                "canvas command lineTo argument 1 must be finite".into()
            ))
        );
        assert_eq!(canvas_work_probes::counts(), Default::default());
        assert_eq!(
            renderer.canvas.commands.get("main"),
            Some(&accepted.commands)
        );
        assert_eq!(renderer.canvas_snapshot("main"), Some(snapshot));
    }

    #[test]
    fn canvas_backend_failure_preserves_history_for_reserved_and_replacement_batches() {
        let mut renderer = SkiaRenderer::new();
        let accepted = canvas_test_frame(
            1,
            &[
                ("setFillStyle", serde_json::json!(["red"])),
                ("fillRect", serde_json::json!([0, 0, 1, 1])),
            ],
        );
        let snapshot = renderer.commit_canvas(accepted.clone()).unwrap();
        for reserve in [true, false] {
            let mut rejected = canvas_test_frame(
                2,
                &[
                    ("setFillStyle", serde_json::json!(["blue"])),
                    ("fillRect", serde_json::json!([1, 0, 1, 1])),
                ],
            );
            rejected.reserve = reserve;
            canvas_work_probes::reset();
            assert_eq!(
                renderer.canvas.commit_with_backend(rejected, |_, batch| {
                    assert_eq!(
                        batch
                            .commands
                            .iter()
                            .filter(|command| !matches!(command, PreparedCanvasCommand::ResetState))
                            .count(),
                        if reserve { 4 } else { 2 }
                    );
                    assert_eq!(
                        batch
                            .commands
                            .iter()
                            .filter(|command| matches!(command, PreparedCanvasCommand::ResetState))
                            .count(),
                        usize::from(reserve)
                    );
                    // Model a selected backend/readback failure after complete
                    // preparation, without claiming a hardware fault was run.
                    Err(RenderError::Unsupported("injected-canvas-readback"))
                }),
                Err(RenderError::Unsupported("injected-canvas-readback"))
            );
            assert_eq!(canvas_work_probes::counts(), Default::default());
            assert_eq!(
                renderer.canvas.commands.get("main"),
                Some(&accepted.commands)
            );
            assert_eq!(renderer.canvas_snapshot("main"), Some(snapshot.clone()));
        }

        // A failed blue style must not leak into the next retained history.
        let mut reserved = canvas_test_frame(3, &[("fillRect", serde_json::json!([1, 0, 1, 1]))]);
        reserved.reserve = true;
        let snapshot = renderer.commit_canvas(reserved).unwrap();
        assert_eq!(snapshot.pixels, [255, 0, 0, 255, 0, 0, 0, 255]);
        assert_eq!(renderer.canvas.commands["main"].len(), 3);

        let replacement = canvas_test_frame(
            4,
            &[
                ("setFillStyle", serde_json::json!(["#00ff00"])),
                ("fillRect", serde_json::json!([0, 0, 1, 1])),
            ],
        );
        let snapshot = renderer.commit_canvas(replacement.clone()).unwrap();
        assert_eq!(snapshot.pixels, [0, 255, 0, 255, 0, 0, 0, 0]);
        assert_eq!(
            renderer.canvas.commands.get("main"),
            Some(&replacement.commands)
        );
    }

    #[test]
    fn canvas_id_error_precedes_surface_and_command_errors() {
        let mut renderer = SkiaRenderer::new();
        let mut rejected = canvas_test_frame(1, &[("lineTo", serde_json::json!(["invalid"]))]);
        rejected.canvas_id = " \t".into();
        rejected.width = u32::MAX;
        canvas_work_probes::reset();
        assert_eq!(
            renderer.commit_canvas(rejected),
            Err(RenderError::InvalidCanvas("canvasId is required".into()))
        );
        assert_eq!(canvas_work_probes::counts(), Default::default());
        assert_eq!(renderer.canvas_ids().count(), 0);
        assert!(renderer.canvas.commands.is_empty());
    }

    #[cfg(not(feature = "skia-backend"))]
    #[test]
    fn software_canvas_commit_executes_one_raster_pass() {
        let mut renderer = SkiaRenderer::new();
        let frame = canvas_test_frame(7, &[("fillRect", serde_json::json!([0, 0, 1, 1]))]);
        canvas_work_probes::reset();
        let snapshot = renderer.commit_canvas(frame).unwrap();
        assert_eq!(snapshot.pixels, [0, 0, 0, 255, 0, 0, 0, 0]);
        assert_eq!(
            canvas_work_probes::counts(),
            canvas_work_probes::Counts {
                software_rasters: 1,
                native_surfaces: 0,
                native_readbacks: 0,
            }
        );
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_canvas_commit_skips_software_raster_and_reads_back_once() {
        let mut renderer = SkiaRenderer::new();
        let frame = canvas_test_frame(7, &[("fillRect", serde_json::json!([0, 0, 1, 1]))]);
        canvas_work_probes::reset();
        let snapshot = renderer.commit_canvas(frame).unwrap();
        assert_eq!((snapshot.frame_id, snapshot.stride), (7, 8));
        assert_eq!(snapshot.pixels, [0, 0, 0, 255, 0, 0, 0, 0]);
        assert_eq!(
            canvas_work_probes::counts(),
            canvas_work_probes::Counts {
                software_rasters: 0,
                native_surfaces: 1,
                native_readbacks: 1,
            }
        );
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_invalid_canvas_styles_do_not_allocate_or_touch_fonts() {
        for (op, args, message) in [
            (
                "setLineDash",
                serde_json::json!([[1, -1]]),
                "canvas command setLineDash argument 1 must be finite and non-negative",
            ),
            (
                "setTextAlign",
                serde_json::json!(["invalid"]),
                "unsupported textAlign value invalid",
            ),
            (
                "setTextBaseline",
                serde_json::json!(["invalid"]),
                "unsupported textBaseline value invalid",
            ),
        ] {
            let mut renderer = SkiaRenderer::new();
            let accepted = canvas_test_frame(1, &[("fillRect", serde_json::json!([0, 0, 1, 1]))]);
            let snapshot = renderer.commit_canvas(accepted.clone()).unwrap();
            let mut rejected = canvas_test_frame(
                2,
                &[("fillText", serde_json::json!(["A", 0, 1])), (op, args)],
            );
            rejected.reserve = true;
            let fonts = renderer.native_font_info();
            assert!(renderer.canvas.native_fonts.fallback.is_empty());
            canvas_work_probes::reset();
            assert_eq!(
                renderer.commit_canvas(rejected),
                Err(RenderError::InvalidCanvas(message.into()))
            );
            assert_eq!(canvas_work_probes::counts(), Default::default());
            assert_eq!(renderer.native_font_info(), fonts);
            assert!(renderer.canvas.native_fonts.fallback.is_empty());
            assert_eq!(
                renderer.canvas.commands.get("main"),
                Some(&accepted.commands)
            );
            assert_eq!(renderer.canvas_snapshot("main"), Some(snapshot));
        }
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn shared_canvas_error_precedes_native_style_execution() {
        let mut renderer = SkiaRenderer::new();
        let rejected = canvas_test_frame(
            1,
            &[
                ("setLineDash", serde_json::json!([[1, 1]])),
                ("fillRect", serde_json::json!([0, 0, "invalid", 1])),
            ],
        );
        canvas_work_probes::reset();
        assert_eq!(
            renderer.commit_canvas(rejected),
            Err(RenderError::InvalidCanvas(
                "canvas command fillRect argument 2 must be finite".into()
            ))
        );
        assert_eq!(canvas_work_probes::counts(), Default::default());
        assert_eq!(renderer.canvas_ids().count(), 0);
        assert!(renderer.canvas.commands.is_empty());
    }

    #[test]
    fn canvas_batch_replays_into_an_addressable_surface() {
        let payload = serde_json::json!({
            "canvasId": "main",
            "width": 2,
            "height": 1,
            "commands": [
                {"op": "setFillStyle", "args": ["#ff0000"]},
                {"op": "fillRect", "args": [0, 0, 1, 1]}
            ]
        });
        let object = payload.as_object().expect("canvas payload object");
        let mut renderer = SkiaRenderer::new();
        let first = renderer
            .commit_canvas(CanvasFrame::from_payload(object, 11, None).unwrap())
            .expect("canvas batch commits");
        assert_eq!((first.frame_id, first.width, first.height), (11, 2, 1));
        assert_eq!(&first.pixels, &[255, 0, 0, 255, 0, 0, 0, 0]);
        assert_eq!(renderer.canvas_snapshot("main"), Some(first));

        let payload = serde_json::json!({
            "canvasId": "main",
            "width": 2,
            "height": 1,
            "reserve": true,
            "commands": [
                {"op": "setFillStyle", "args": ["rgba(0, 0, 255, 0.5)"]},
                {"op": "fillRect", "args": [1, 0, 1, 1]}
            ]
        });
        let second = renderer
            .commit_canvas(
                CanvasFrame::from_payload(payload.as_object().unwrap(), 12, None).unwrap(),
            )
            .expect("reserved canvas batch commits");
        assert_eq!(&second.pixels, &[255, 0, 0, 255, 0, 0, 128, 128]);

        let payload = serde_json::json!({
            "canvasId": "main",
            "width": 2,
            "height": 1,
            "commands": [{"op": "clearRect", "args": [0, 0, 2, 1]}]
        });
        let third = renderer
            .commit_canvas(
                CanvasFrame::from_payload(payload.as_object().unwrap(), 13, None).unwrap(),
            )
            .expect("non-reserved batch replaces history");
        assert_eq!(&third.pixels, &[0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn canvas_rejects_known_but_unimplemented_commands_explicitly() {
        let payload = serde_json::json!({
            "canvasId": "main",
            "commands": [{"op": "setShadow", "args": [0, 0, 0, "black"]}]
        });
        let error = CanvasFrame::from_payload(payload.as_object().unwrap(), 1, None).unwrap_err();
        assert!(matches!(error, RenderError::UnsupportedCanvasCommand(op) if op == "setShadow"));
    }

    #[test]
    fn canvas_draw_image_paints_a_bitmap_and_applies_multiply() {
        // 2x1 straight RGBA: opaque blue, then transparent.
        assert_eq!(
            canvas_image::decode_base64("AAD//wAAAAA=").unwrap(),
            vec![0, 0, 255, 255, 0, 0, 0, 0]
        );
        let mut renderer = SkiaRenderer::new();
        let payload = serde_json::json!({
            "canvasId": "sprites",
            "width": 2,
            "height": 1,
            "bitmaps": [{"id": 1, "width": 2, "height": 1, "rgba": "AAD//wAAAAA="}],
            "commands": [
                {"op": "setImageSmoothing", "args": [false]},
                {"op": "setFillStyle", "args": ["#ff0000"]},
                {"op": "fillRect", "args": [0, 0, 1, 1]},
                {"op": "setGlobalCompositeOperation", "args": ["multiply"]},
                {"op": "drawImage", "args": ["bitmap", 1, 0, 0, 2, 1, 0, 0, 2, 1]}
            ]
        });
        let snapshot = renderer
            .commit_canvas(
                CanvasFrame::from_payload(payload.as_object().unwrap(), 4, None).unwrap(),
            )
            .expect("drawImage commits");
        // Opaque blue over opaque red is black under multiply. The second source
        // pixel is transparent, so the cleared right pixel stays empty.
        assert_eq!(&snapshot.pixels, &[0, 0, 0, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn canvas_text_alignment_and_baseline_are_replayed() {
        let payload = serde_json::json!({
            "canvasId": "text",
            "width": 32,
            "height": 24,
            "commands": [
                {"op": "setFillStyle", "args": ["#ffffff"]},
                {"op": "setFontSize", "args": [8]},
                {"op": "setTextAlign", "args": ["center"]},
                {"op": "setTextBaseline", "args": ["top"]},
                {"op": "fillText", "args": ["A", 16, 0]}
            ]
        });
        let frame = CanvasFrame::from_payload(payload.as_object().unwrap(), 21, None)
            .expect("text commands are valid");
        let snapshot = rasterize_canvas(&frame).expect("text commands replay");
        assert!(snapshot
            .pixels
            .windows(4)
            .any(|pixel| pixel == [255, 255, 255, 255]));

        let invalid = serde_json::json!({
            "canvasId": "text",
            "commands": [{"op": "setTextAlign", "args": ["diagonal"]}]
        });
        let invalid_frame = CanvasFrame::from_payload(invalid.as_object().unwrap(), 22, None)
            .expect("alignment validation happens during replay");
        assert!(matches!(
            rasterize_canvas(&invalid_frame),
            Err(RenderError::InvalidCanvas(message)) if message.contains("textAlign")
        ));
    }

    #[test]
    fn canvas_stroke_style_commands_are_replayed_and_saved() {
        let payload = serde_json::json!({
            "canvasId": "stroke-style",
            "width": 16,
            "height": 8,
            "commands": [
                {"op": "setStrokeStyle", "args": ["#ffffff"]},
                {"op": "setLineWidth", "args": [2]},
                {"op": "setLineCap", "args": ["butt"]},
                {"op": "setLineJoin", "args": ["bevel"]},
                {"op": "setMiterLimit", "args": [4]},
                {"op": "beginPath", "args": []},
                {"op": "moveTo", "args": [2, 4]},
                {"op": "lineTo", "args": [14, 4]},
                {"op": "stroke", "args": []},
                {"op": "save", "args": []},
                {"op": "setLineCap", "args": ["round"]},
                {"op": "restore", "args": []},
                {"op": "beginPath", "args": []},
                {"op": "moveTo", "args": [2, 6]},
                {"op": "lineTo", "args": [14, 6]},
                {"op": "stroke", "args": []}
            ]
        });
        let mut renderer = SkiaRenderer::new();
        let snapshot = renderer
            .commit_canvas(
                CanvasFrame::from_payload(payload.as_object().unwrap(), 22, None).unwrap(),
            )
            .expect("line cap/join/miter commands are supported");
        assert!(snapshot.pixels.iter().any(|value| *value != 0));
    }

    #[test]
    fn canvas_line_dash_replays_even_and_odd_patterns_with_offset() {
        let payload = serde_json::json!({
            "canvasId": "dash",
            "width": 12,
            "height": 3,
            "commands": [
                {"op": "setStrokeStyle", "args": ["#ffffff"]},
                {"op": "setLineWidth", "args": [1]},
                {"op": "setLineDash", "args": [[2, 2]]},
                {"op": "beginPath", "args": []},
                {"op": "moveTo", "args": [0, 1]},
                {"op": "lineTo", "args": [12, 1]},
                {"op": "stroke", "args": []}
            ]
        });
        let frame = CanvasFrame::from_payload(payload.as_object().unwrap(), 31, None)
            .expect("dash commands are valid");
        let snapshot = rasterize_canvas(&frame).expect("dash commands replay");
        let pixel = |x: usize| &snapshot.pixels[(x * 4)..(x * 4 + 4)];
        assert_eq!(pixel(0), &[255, 255, 255, 255]);
        assert_eq!(pixel(1), &[255, 255, 255, 255]);
        assert_eq!(pixel(2), &[0, 0, 0, 0]);
        assert_eq!(pixel(3), &[0, 0, 0, 0]);
        assert_eq!(pixel(4), &[255, 255, 255, 255]);

        let odd = serde_json::json!({
            "canvasId": "dash-odd",
            "width": 8,
            "height": 3,
            "commands": [
                {"op": "setStrokeStyle", "args": ["#ffffff"]},
                {"op": "setLineDash", "args": [[2, 1, 1], 1]},
                {"op": "beginPath", "args": []},
                {"op": "moveTo", "args": [0, 1]},
                {"op": "lineTo", "args": [8, 1]},
                {"op": "stroke", "args": []}
            ]
        });
        let odd_frame = CanvasFrame::from_payload(odd.as_object().unwrap(), 32, None)
            .expect("odd dash commands are valid");
        let odd_snapshot = rasterize_canvas(&odd_frame).expect("odd dash pattern replays");
        // [2,1,1] repeats as [2,1,1,2,1,1], and offset 1 starts one unit
        // into the first dash. The remaining dash segments cover these
        // pixel centers.
        let drawn = (0..8)
            .filter(|x| odd_snapshot.pixels[x * 4 + 3] != 0)
            .collect::<Vec<_>>();
        assert_eq!(drawn, vec![0, 2, 5, 7]);
    }

    #[test]
    fn software_canvas_tiny_dashes_and_extreme_segments_use_surface_bounded_work() {
        for cap in ["butt", "round", "square"] {
            let payload = serde_json::json!({
                "canvasId": "tiny-dash",
                "width": 8,
                "height": 4,
                "commands": [
                    {"op": "setLineWidth", "args": [2]},
                    {"op": "setLineCap", "args": [cap]},
                    {"op": "setLineDash", "args": [[0, 1e-6]]},
                    {"op": "beginPath", "args": []},
                    {"op": "moveTo", "args": [0, 2]},
                    {"op": "lineTo", "args": [f32::MAX, 2]},
                    {"op": "stroke", "args": []}
                ]
            });
            let frame = CanvasFrame::from_payload(payload.as_object().unwrap(), 1, None).unwrap();
            let snapshot = rasterize_canvas(&frame).unwrap();
            for x in 0..8 {
                assert_eq!(
                    snapshot.pixels[(8 + x) * 4 + 3],
                    if cap == "butt" { 0 } else { 255 },
                    "zero-length on intervals must preserve {cap} cap semantics"
                );
                assert_eq!(snapshot.pixels[x * 4 + 3], 0);
            }
        }
    }

    #[test]
    fn rejects_invalid_opacity() {
        let mut renderer = SoftwareRenderer::new();
        let mut value = frame();
        value.root.opacity = 2.0;
        assert_eq!(renderer.commit(value), Err(RenderError::InvalidOpacity));
    }

    #[test]
    fn commits_a_portable_rgba_snapshot_with_child_source_over() {
        let mut renderer = SoftwareRenderer::new();
        let mut value = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 7,
            viewport: Rect {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                height: 1.0,
            },
            root: RenderNode::new(
                "root",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 2.0,
                    height: 1.0,
                },
            ),
        };
        value.root.background = Some(Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        });
        let mut child = RenderNode::new(
            "child",
            Rect {
                x: 1.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
        );
        child.background = Some(Color {
            red: 0,
            green: 0,
            blue: 255,
            alpha: 128,
        });
        value.root.children.push(child);
        renderer.commit(value).unwrap();
        let snapshot = renderer.snapshot().unwrap();
        assert_eq!(
            (snapshot.frame_id, snapshot.width, snapshot.height),
            (7, 2, 1)
        );
        assert_eq!(snapshot.stride, 8);
        assert_eq!(snapshot.format, "rgba8-premultiplied");
        assert_eq!(&snapshot.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&snapshot.pixels[4..8], &[127, 0, 128, 255]);

        let mut translucent = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 8,
            viewport: Rect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            root: RenderNode::new(
                "transparent",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
            ),
        };
        translucent.root.background = Some(Color {
            red: 0,
            green: 255,
            blue: 0,
            alpha: 128,
        });
        renderer.commit(translucent).unwrap();
        assert_eq!(&renderer.snapshot().unwrap().pixels, &[0, 128, 0, 128]);
    }

    #[test]
    fn snapshot_keeps_translucent_pixels_premultiplied() {
        let mut renderer = SoftwareRenderer::new();
        let mut value = frame();
        value.viewport.width = 1.0;
        value.viewport.height = 1.0;
        value.root.bounds.width = 1.0;
        value.root.bounds.height = 1.0;
        value.root.background = Some(Color {
            red: 200,
            green: 100,
            blue: 50,
            alpha: 128,
        });
        renderer.commit(value).unwrap();
        let snapshot = renderer.snapshot().unwrap();
        assert_eq!(&snapshot.pixels, &[100, 50, 25, 128]);
    }

    #[test]
    fn descendant_fill_is_composited_inside_parent_opacity_group() {
        let mut renderer = SoftwareRenderer::new();
        let mut value = frame();
        value.viewport.width = 1.0;
        value.viewport.height = 1.0;
        value.root.bounds.width = 1.0;
        value.root.bounds.height = 1.0;
        value.root.opacity = 0.5;
        let mut child = RenderNode::new(
            "child",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
        );
        child.background = Some(Color {
            red: 0,
            green: 0,
            blue: 255,
            alpha: 255,
        });
        value.root.children.push(child);

        renderer.commit(value).unwrap();
        // The isolated subtree contributes a premultiplied blue channel and
        // alpha of 128 after its parent's opacity is applied exactly once.
        assert_eq!(&renderer.snapshot().unwrap().pixels, &[0, 0, 128, 128]);
    }

    #[test]
    fn sibling_z_order_matches_software_native_pixels_and_hit_target() {
        let mut value = frame();
        value.viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 4.0,
            height: 4.0,
        };
        value.root.bounds = value.viewport;
        value.root.background = None;
        value.root.opacity = 1.0;
        let mut red = RenderNode::new("red", value.viewport);
        red.background = Some(Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        });
        let mut blue = RenderNode::new("blue", value.viewport);
        blue.background = Some(Color {
            red: 0,
            green: 0,
            blue: 255,
            alpha: 255,
        });
        value.root.children = vec![red, blue];
        // A higher earlier sibling must paint last, while ties retain source
        // order and negative values remain below nonnegative siblings.
        for (red_z, blue_z, target, rgba) in [
            (9, 0, "red", [255, 0, 0, 255]),
            (0, 0, "blue", [0, 0, 255, 255]),
            (-1, 0, "blue", [0, 0, 255, 255]),
            (0, -1, "red", [255, 0, 0, 255]),
            (9, 10, "blue", [0, 0, 255, 255]),
        ] {
            value.root.children[0].z_index = red_z;
            value.root.children[1].z_index = blue_z;
            assert_eq!(value.root.hit_test(1.0, 1.0).unwrap().id, target);
            let mut software = SoftwareRenderer::new();
            software.commit(value.clone()).unwrap();
            assert_eq!(&software.snapshot().unwrap().pixels[0..4], &rgba);
            // This exercises Skia readback when skia-backend is enabled and
            // its documented software fallback otherwise.
            let mut renderer = SkiaRenderer::new();
            renderer.commit(value.clone()).unwrap();
            assert_eq!(&renderer.snapshot().unwrap().pixels[0..4], &rgba);
        }
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_background_opacity_matches_software_premultiplied_bytes() {
        let mut value = frame();
        value.viewport.width = 1.0;
        value.viewport.height = 1.0;
        value.root.bounds.width = 1.0;
        value.root.bounds.height = 1.0;
        value.root.background = None;
        value.root.opacity = 0.5;
        let mut child = RenderNode::new("fill", value.root.bounds);
        child.background = Some(Color {
            red: 0,
            green: 0,
            blue: 255,
            alpha: 255,
        });
        value.root.children = vec![child];
        let mut software = SoftwareRenderer::new();
        software.commit(value.clone()).unwrap();
        let mut native = SkiaRenderer::new();
        native.commit(value).unwrap();
        let expected = software.snapshot().unwrap().pixels;
        assert_eq!(expected, [0, 0, 128, 128]);
        assert_eq!(native.snapshot().unwrap().pixels, expected);
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_skia_raster_surface_returns_real_rgba_readback() {
        let mut renderer = SkiaRenderer::new();
        let mut value = frame();
        value.frame_id = 42;
        value.viewport.width = 2.0;
        value.viewport.height = 1.0;
        value.root.bounds.width = 2.0;
        value.root.bounds.height = 1.0;
        value.root.background = Some(Color {
            red: 11,
            green: 22,
            blue: 33,
            alpha: 255,
        });
        renderer.commit(value).expect("Skia raster commit");
        assert_eq!(renderer.backend_name(), "skia-raster");
        assert!(renderer.has_native_surface());
        assert!(!renderer.has_gpu_surface());
        let snapshot = renderer.snapshot().expect("native readback");
        assert_eq!(
            (snapshot.frame_id, snapshot.width, snapshot.height),
            (42, 2, 1)
        );
        assert_eq!(snapshot.format, "rgba8-premultiplied");
        assert_eq!(snapshot.pixels, vec![11, 22, 33, 255, 11, 22, 33, 255]);
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_publication_failure_retains_pixels_frame_and_attachment_flags() {
        let mut renderer = SkiaRenderer::new();
        let accepted = frame();
        renderer.commit(accepted.clone()).unwrap();
        let accepted_snapshot = renderer.snapshot().unwrap();
        // Seed only the internal frame-publication markers. This test creates
        // no GPU context or surface and establishes no GPU rendering evidence.
        #[cfg(all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        ))]
        {
            renderer.metal_surface_attached = true;
        }
        #[cfg(feature = "skia-gpu-gles")]
        {
            renderer.gl_surface_attached = true;
        }
        let mut candidate = accepted.clone();
        candidate.frame_id += 1;
        candidate.root.background = Some(Color::BLACK);
        let failure = RenderError::Unsupported("injected-native-preparation-failure");
        assert_eq!(
            renderer.commit_native_frame(candidate.clone(), |_, _, _, _| Err(failure.clone())),
            Err(failure)
        );
        assert_eq!(renderer.last_frame(), Some(&accepted));
        assert_eq!(renderer.snapshot(), Some(accepted_snapshot));
        assert!(renderer.native_surface.is_some());
        #[cfg(all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        ))]
        assert!(renderer.metal_surface_attached);
        #[cfg(feature = "skia-gpu-gles")]
        assert!(renderer.gl_surface_attached);

        renderer.commit(candidate.clone()).unwrap();
        assert_eq!(renderer.last_frame(), Some(&candidate));
        assert_eq!(renderer.snapshot().unwrap().frame_id, candidate.frame_id);
        #[cfg(all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        ))]
        assert!(!renderer.metal_surface_attached);
        #[cfg(feature = "skia-gpu-gles")]
        assert!(!renderer.gl_surface_attached);
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_target_scaling_covers_all_physical_pixels_at_2x_3x_and_nonuniform_size() {
        let colors = [
            Color {
                red: 255,
                green: 0,
                blue: 0,
                alpha: 255,
            },
            Color {
                red: 0,
                green: 255,
                blue: 0,
                alpha: 255,
            },
            Color {
                red: 0,
                green: 0,
                blue: 255,
                alpha: 255,
            },
            Color {
                red: 255,
                green: 255,
                blue: 0,
                alpha: 255,
            },
        ];
        // The final case also prevents the old GLES max(1) denominator from
        // silently clipping a valid fractional logical viewport.
        for (logical_width, logical_height, width, height) in [
            (8.0, 6.0, 16, 12),
            (8.0, 6.0, 24, 18),
            (8.0, 6.0, 24, 12),
            (0.5, 0.75, 8, 12),
        ] {
            let mut value = frame();
            value.viewport.width = logical_width;
            value.viewport.height = logical_height;
            value.root.bounds = value.viewport;
            for (index, color) in colors.iter().enumerate() {
                let mut child = RenderNode::new(
                    format!("quadrant-{index}"),
                    Rect {
                        x: (index % 2) as f32 * logical_width / 2.0,
                        y: (index / 2) as f32 * logical_height / 2.0,
                        width: logical_width / 2.0,
                        height: logical_height / 2.0,
                    },
                );
                child.background = Some(*color);
                value.root.children.push(child);
            }
            let mut surface =
                skia::surfaces::raster_n32_premul((width as i32, height as i32)).unwrap();
            SkiaRenderer::draw_frame_to_target(
                surface.canvas(),
                &value,
                width,
                height,
                &mut NativeFonts::new(),
            )
            .expect("shared GPU target drawing path on a CPU Skia surface");
            let snapshot = native_raster::readback_native(&mut surface, 1, width, height).unwrap();
            for y in 0..height {
                for x in 0..width {
                    let index = usize::from(x >= width / 2) + 2 * usize::from(y >= height / 2);
                    let expected = colors[index];
                    let offset = (y * snapshot.stride + x * 4) as usize;
                    assert_eq!(
                        &snapshot.pixels[offset..offset + 4],
                        &[expected.red, expected.green, expected.blue, expected.alpha],
                        "logical {logical_width}x{logical_height}, target {width}x{height}, pixel ({x},{y})"
                    );
                }
            }
            // Target drawing must restore the canvas transform. A subsequent
            // physical 1px mark must not inherit the page's density scaling.
            let mut paint = skia::Paint::default();
            paint.set_color(skia::Color::MAGENTA);
            surface
                .canvas()
                .draw_rect(skia::Rect::from_xywh(1.0, 1.0, 1.0, 1.0), &paint);
            let snapshot = native_raster::readback_native(&mut surface, 1, width, height).unwrap();
            let offset = (snapshot.stride + 4) as usize;
            assert_eq!(&snapshot.pixels[offset..offset + 4], &[255, 0, 255, 255]);
        }
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_target_scaling_clears_empty_logical_viewports_without_drawing_content() {
        let mut value = frame();
        value.viewport.width = 0.0;
        value.root.background = Some(Color::BLACK);
        let mut surface = skia::surfaces::raster_n32_premul((4, 6)).unwrap();
        surface.canvas().clear(skia::Color::RED);
        SkiaRenderer::draw_frame_to_target(surface.canvas(), &value, 4, 6, &mut NativeFonts::new())
            .unwrap();
        let snapshot = native_raster::readback_native(&mut surface, 1, 4, 6).unwrap();
        assert!(snapshot.pixels.iter().all(|byte| *byte == 0));
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn raster_feature_does_not_claim_gpu_surface() {
        let renderer = SkiaRenderer::new();
        assert_eq!(renderer.backend_name(), "skia-raster");
        assert!(!renderer.has_gpu_surface());
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_skia_zero_sized_viewport_keeps_empty_snapshot_contract() {
        let mut renderer = SkiaRenderer::new();
        let mut value = frame();
        value.viewport.width = 0.0;
        value.viewport.height = 0.0;
        value.root.bounds.width = 0.0;
        value.root.bounds.height = 0.0;
        renderer.commit(value).expect("zero-sized native commit");
        let snapshot = renderer.snapshot().expect("zero-sized readback");
        assert_eq!(
            (snapshot.width, snapshot.height, snapshot.stride),
            (0, 0, 0)
        );
        assert!(snapshot.pixels.is_empty());
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_skia_raster_surface_draws_wxml_text_with_foreground_color() {
        let mut renderer = SkiaRenderer::new();
        let mut value = frame();
        value.frame_id = 43;
        value.viewport.width = 64.0;
        value.viewport.height = 32.0;
        value.root.bounds.width = 64.0;
        value.root.bounds.height = 32.0;
        let mut text = RenderNode::new(
            "title",
            Rect {
                x: 4.0,
                y: 2.0,
                width: 56.0,
                height: 24.0,
            },
        )
        .with_text("ABC");
        text.foreground = Some(Color {
            red: 7,
            green: 19,
            blue: 31,
            alpha: 255,
        });
        value.root.children.push(text);

        renderer.commit(value).expect("Skia raster text commit");
        let snapshot = renderer.snapshot().expect("native readback");
        assert_eq!((snapshot.width, snapshot.height), (64, 32));
        assert!(snapshot
            .pixels
            .chunks(4)
            .any(|pixel| pixel[3] > 0 && pixel[0] > 0 && pixel[1] > 0 && pixel[2] > 0));
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_skia_text_leaves_inherit_color_and_allow_overrides() {
        let blue = Color {
            red: 0,
            green: 0,
            blue: 255,
            alpha: 255,
        };
        let red = Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        };
        for (parent_color, leaf_color, expected) in [
            (None, None, Color::BLACK),
            (Some(blue), None, blue),
            (Some(blue), Some(red), red),
        ] {
            let mut renderer = SkiaRenderer::new();
            let mut value = frame();
            value.viewport.width = 64.0;
            value.viewport.height = 32.0;
            value.root.bounds = value.viewport;
            value.root.foreground = parent_color;
            let mut leaf = RenderNode::new(
                "raw-wxml-text",
                Rect {
                    x: 4.0,
                    y: 2.0,
                    width: 56.0,
                    height: 24.0,
                },
            )
            .with_text("ABC");
            leaf.foreground = leaf_color;
            value.root.children.push(leaf);
            renderer.commit(value).expect("text leaf render");
            let snapshot = renderer.snapshot().expect("text leaf readback");
            assert!(
                snapshot.pixels.chunks(4).any(|pixel| {
                    pixel == [expected.red, expected.green, expected.blue, expected.alpha]
                }),
                "expected visible text with {expected:?}"
            );
        }
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_skia_cjk_uses_available_system_glyphs() {
        // This test deliberately probes real system coverage. Production
        // providers remain lazy; reuse this explicitly requested manager.
        let manager = skia::FontMgr::new();
        let available = manager.family_names().find_map(|family| {
            manager
                .match_family_style(&family, skia::FontStyle::normal())
                .filter(|face| {
                    "中文"
                        .chars()
                        .all(|character| face.unichar_to_glyph(character as i32) != 0)
                })
        });
        let Some(available) = available else {
            eprintln!("CJK system fonts unavailable: native CJK raster coverage was not exercised");
            return;
        };
        eprintln!("CJK system font available: {}", available.family_name());
        let mut fonts = NativeFonts::from_manager(manager);

        let mut renderer = SkiaRenderer::new();
        let mut value = frame();
        value.viewport.width = 64.0;
        value.viewport.height = 32.0;
        value.root.bounds = value.viewport;
        value.root.children.push(
            RenderNode::new(
                "cjk",
                Rect {
                    x: 4.0,
                    y: 2.0,
                    width: 56.0,
                    height: 24.0,
                },
            )
            .with_text("中文"),
        );
        renderer.commit(value).expect("native CJK commit");
        let actual = renderer.snapshot().unwrap();
        let mut expected = skia::surfaces::raster_n32_premul((64, 32)).unwrap();
        expected.canvas().clear(skia::Color::TRANSPARENT);
        let paint = skia::Paint::new(skia::Color4f::from(skia::Color::BLACK), None);
        let mut x = 4.0;
        for character in "中文".chars() {
            let font = fonts
                .for_character(character, 16.0)
                .expect("an installed CJK font must be resolved through system fallback");
            assert_ne!(font.unichar_to_glyph(character as i32), 0);
            let mut encoded = [0; 4];
            let glyph: &str = character.encode_utf8(&mut encoded);
            expected.canvas().draw_str(glyph, (x, 18.0), &font, &paint);
            x += font.measure_str(glyph, Some(&paint)).0;
        }
        let expected = native_raster::readback_native(&mut expected, 1, 64, 32).unwrap();
        assert!(actual.pixels.chunks(4).any(|pixel| pixel[3] != 0));
        assert_eq!(
            actual.pixels, expected.pixels,
            "CJK output must match real system glyphs, not the deterministic 5x7 fallback"
        );
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_skia_missing_glyph_does_not_replace_supported_text() {
        let Some(font) = NativeFonts::new().for_character('A', 16.0) else {
            eprintln!(
                "System Latin font unavailable: mixed native/fallback coverage was not exercised"
            );
            return;
        };
        assert!("ABC"
            .chars()
            .all(|character| font.unichar_to_glyph(character as i32) != 0));
        assert_eq!(font.unichar_to_glyph('\u{10ffff}' as i32), 0);
        // Deliberately disable further system fallback, keeping a real Latin
        // face. The unsupported scalar must affect only its own glyph.
        let mut fonts = NativeFonts::from_manager(skia::FontMgr::empty());
        fonts.set_default_for_test(font.clone());
        assert!(fonts.for_character('\u{10ffff}', 16.0).is_none());
        let mut actual = skia::surfaces::raster_n32_premul((64, 32)).unwrap();
        let mut expected = skia::surfaces::raster_n32_premul((64, 32)).unwrap();
        let paint = skia::Paint::new(skia::Color4f::from(skia::Color::BLACK), None);
        actual.canvas().clear(skia::Color::TRANSPARENT);
        expected.canvas().clear(skia::Color::TRANSPARENT);
        native_raster::draw_native_text(
            actual.canvas(),
            "ABC\u{10ffff}",
            (0.0, 18.0),
            16.0,
            &mut fonts,
            &paint,
        );
        expected
            .canvas()
            .draw_str("ABC", (0.0, 18.0), &font, &paint);
        let actual = native_raster::readback_native(&mut actual, 1, 64, 32).unwrap();
        let expected = native_raster::readback_native(&mut expected, 1, 64, 32).unwrap();
        let latin_width = font.measure_str("ABC", Some(&paint)).0.floor() as usize;
        assert!(latin_width > 0);
        for row in 0..32 {
            let start = row * 64 * 4;
            let end = start + latin_width * 4;
            assert_eq!(
                &actual.pixels[start..end],
                &expected.pixels[start..end],
                "supported Latin glyphs changed because a later character is missing"
            );
        }
        assert!(
            actual
                .pixels
                .chunks(4)
                .enumerate()
                .any(|(index, pixel)| index % 64 > latin_width && pixel[3] != 0),
            "missing glyph marker must still be drawn"
        );
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn fontless_manager_reports_absence_instead_of_native_font_support() {
        let mut fonts = NativeFonts::from_manager(skia::FontMgr::empty());
        assert!(fonts.for_character('A', 16.0).is_none());
        assert!(fonts.for_character('中', 16.0).is_none());
        assert_eq!(fonts.fallback.len(), 2);
        assert!(fonts.for_character('中', 16.0).is_none());
        assert_eq!(
            fonts.fallback.len(),
            2,
            "negative character lookups are cached per renderer/provider"
        );
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_skia_canvas_replays_path_and_text_commands() {
        let payload = serde_json::json!({
            "canvasId": "native",
            "width": 64,
            "height": 32,
            "commands": [
                {"op": "setFillStyle", "args": ["#102030"]},
                {"op": "rect", "args": [1, 1, 20, 12]},
                {"op": "fill", "args": []},
                {"op": "setFillStyle", "args": ["#f0a000"]},
                {"op": "setFontSize", "args": [16]},
                {"op": "fillText", "args": ["ABC", 2, 28]}
            ]
        });
        let mut renderer = SkiaRenderer::new();
        let snapshot = renderer
            .commit_canvas(
                CanvasFrame::from_payload(payload.as_object().unwrap(), 44, None).unwrap(),
            )
            .expect("native canvas commands commit");
        assert_eq!((snapshot.width, snapshot.height), (64, 32));
        assert!(snapshot
            .pixels
            .chunks(4)
            .any(|pixel| pixel[3] > 0 && pixel[0] > 0 && pixel[1] > 0 && pixel[2] > 0));
    }

    #[test]
    fn selector_query_matches_id_class_and_tag_without_layout_round_trips() {
        let mut value = frame();
        let mut hero = RenderNode::new(
            "hero",
            Rect {
                x: 1.0,
                y: 2.0,
                width: 3.0,
                height: 4.0,
            },
        );
        hero.tag = Some("view".into());
        hero.classes = vec!["card".into(), "primary".into()];
        value.root.children.push(hero);
        let mut text = RenderNode::new(
            "copy",
            Rect {
                x: 5.0,
                y: 6.0,
                width: 7.0,
                height: 8.0,
            },
        );
        text.tag = Some("text".into());
        text.classes = vec!["card".into()];
        value.root.children.push(text);
        assert_eq!(value.query("#hero", false).unwrap().len(), 1);
        assert_eq!(value.query("view.card", false).unwrap()[0].id, "hero");
        assert_eq!(value.query(".card", true).unwrap().len(), 2);
        assert_eq!(value.query("#hero, text", true).unwrap().len(), 2);
        assert_eq!(value.query("view .card", true).unwrap().len(), 0);
    }

    #[test]
    fn selector_query_matches_attribute_presence_and_exact_values() {
        let mut value = frame();
        let mut button = RenderNode::new(
            "save",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        button.tag = Some("button".into());
        button.attributes.insert("type".into(), "primary".into());
        button
            .attributes
            .insert("data-state".into(), "ready".into());
        value.root.children.push(button);
        assert_eq!(value.query("button[type]", false).unwrap()[0].id, "save");
        assert_eq!(
            value.query("[data-state=ready]", false).unwrap()[0].id,
            "save"
        );
        assert_eq!(
            value
                .query("button[type=\"secondary\"]", false)
                .unwrap()
                .len(),
            0
        );
        assert!(matches!(
            value.query("button[type", false),
            Err(SelectorError::Unsupported(_))
        ));
    }

    #[test]
    fn selector_query_scope_limits_matches_to_component_root() {
        let mut value = frame();
        let mut first = RenderNode::new(
            "first",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        first.tag = Some("view".into());
        first
            .attributes
            .insert("data-sim-scope".into(), "one".into());
        let mut nested = RenderNode::new(
            "nested",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
        );
        nested.tag = Some("text".into());
        nested.classes = vec!["target".into()];
        first.children.push(nested);
        let mut second = RenderNode::new(
            "second",
            Rect {
                x: 0.0,
                y: 20.0,
                width: 10.0,
                height: 10.0,
            },
        );
        second.tag = Some("view".into());
        let mut other = RenderNode::new(
            "other",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
        );
        other.tag = Some("text".into());
        other.classes = vec!["target".into()];
        second.children.push(other);
        value.root.children = vec![first, second];
        assert_eq!(value.query(".target", true).unwrap().len(), 2);
        let scoped = value.query_scoped(".target", true, Some("one")).unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].id, "nested");
    }

    #[test]
    fn selector_query_matches_descendant_child_and_sibling_combinators() {
        let mut value = frame();
        let mut parent = RenderNode::new(
            "parent",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
        );
        parent.tag = Some("view".into());
        let mut first = RenderNode::new(
            "first",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        first.tag = Some("text".into());
        first.classes = vec!["label".into()];
        let mut second = RenderNode::new(
            "second",
            Rect {
                x: 0.0,
                y: 10.0,
                width: 10.0,
                height: 10.0,
            },
        );
        second.tag = Some("text".into());
        second.classes = vec!["value".into()];
        parent.children = vec![first, second];
        let mut nested = RenderNode::new(
            "nested",
            Rect {
                x: 0.0,
                y: 20.0,
                width: 10.0,
                height: 10.0,
            },
        );
        nested.tag = Some("view".into());
        nested.children.push(RenderNode::new(
            "deep",
            Rect {
                x: 0.0,
                y: 30.0,
                width: 10.0,
                height: 10.0,
            },
        ));
        parent.children.push(nested);
        value.root.children.push(parent);

        assert_eq!(value.query("view > text", true).unwrap().len(), 2);
        assert_eq!(value.query("view .value", true).unwrap()[0].id, "second");
        assert_eq!(
            value.query(".label + .value", true).unwrap()[0].id,
            "second"
        );
        assert_eq!(
            value.query(".label ~ .value", true).unwrap()[0].id,
            "second"
        );
        assert_eq!(value.query("view > view > *", true).unwrap()[0].id, "deep");
        assert!(matches!(
            value.query("view >", true),
            Err(SelectorError::Unsupported(_))
        ));
    }

    #[test]
    fn lays_out_text_and_row_children_deterministically() {
        let mut root = RenderNode::new(
            "root",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
        )
        .with_style(LayoutStyle {
            direction: FlexDirection::Row,
            padding: EdgeInsets {
                left: 10.0,
                right: 10.0,
                top: 4.0,
                bottom: 4.0,
            },
            gap: 5.0,
            ..LayoutStyle::default()
        });
        root.children.push(
            RenderNode::new(
                "a",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 20.0,
                    height: 10.0,
                },
            )
            .with_text("hello"),
        );
        root.children.push(RenderNode::new(
            "b",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 30.0,
                height: 10.0,
            },
        ));
        layout_tree(
            &mut root,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
        );
        assert_eq!(root.children[0].bounds.x, 10.0);
        assert_eq!(root.children[1].bounds.x, 35.0);
        assert_eq!(measure_text("hello", 16.0, None).width, 40.0);
    }

    fn auto_layout_node(id: &str, style: LayoutStyle) -> RenderNode {
        RenderNode::new(
            id,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
        )
        .with_style(style)
    }

    fn assert_layout_close(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.001, "{actual} != {expected}");
    }

    #[test]
    fn resolved_typography_controls_auto_layout_and_reflow() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle::default());
        let label = auto_layout_node(
            "label",
            LayoutStyle {
                width: Some(10.0),
                ..LayoutStyle::default()
            },
        )
        .with_text("ABCD")
        .with_text_style(TextStyle {
            font_size: 10.0,
            line_height: LineHeight::Px(30.0),
            flow: None,
        });
        root.children = vec![
            label,
            auto_layout_node("after", LayoutStyle::default())
                .with_text("A")
                .with_text_style(TextStyle {
                    font_size: 0.0,
                    ..TextStyle::default()
                }),
        ];
        layout_tree(&mut root, viewport);
        let label = &root.children[0];
        assert_eq!(label.bounds.height, 60.0);
        let plan = label.text_layout.as_ref().unwrap();
        assert_eq!(plan.measurement, TextMeasurement::Fallback);
        assert_eq!(plan.metrics.line_count, 2);
        assert_eq!(plan.glyphs[2].baseline_y - plan.glyphs[0].baseline_y, 30.0);
        assert_eq!(root.children[1].bounds.y, 60.0);
        assert_eq!(root.children[1].bounds.height, 0.0);

        root.children[0].text_style = Some(TextStyle {
            font_size: 5.0,
            line_height: LineHeight::Number(2.0),
            flow: None,
        });
        layout_tree(&mut root, viewport);
        assert_eq!(root.children[0].bounds.height, 10.0);
        assert_eq!(
            root.children[0]
                .text_layout
                .as_ref()
                .unwrap()
                .metrics
                .line_count,
            1
        );
        assert_eq!(
            root.children[1].bounds.y, 10.0,
            "reflow replaces the previous line layout"
        );
    }

    #[test]
    fn old_frame_json_keeps_optional_typography_and_invalid_plans_retain_last_frame() {
        let old = frame();
        let encoded = serde_json::to_value(&old).unwrap();
        assert!(encoded["root"].get("text_style").is_none());
        assert!(encoded["root"].get("text_layout").is_none());
        let decoded: RenderFrame = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.root.text_style, None);
        assert_eq!(decoded.root.text_layout, None);
        let mut renderer = SoftwareRenderer::new();
        renderer.commit(old.clone()).unwrap();
        let mut invalid = old.clone();
        invalid.root.text_style = Some(TextStyle {
            font_size: -1.0,
            ..TextStyle::default()
        });
        assert_eq!(renderer.commit(invalid), Err(RenderError::InvalidTextStyle));
        assert_eq!(renderer.last_frame().unwrap().frame_id, old.frame_id);
        let mut stale = old;
        stale.root.text = Some("changed".into());
        stale.root.text_layout = Some(layout_text(
            "old",
            TextStyle::default(),
            None,
            &mut FallbackTextMeasurer,
        ));
        assert_eq!(renderer.commit(stale), Err(RenderError::InvalidTextLayout));
    }

    #[test]
    fn source_and_glyph_budgets_reject_dynamic_text_before_replacing_an_accepted_frame() {
        let mut renderer = SkiaRenderer::new();
        let accepted = frame();
        renderer.commit(accepted.clone()).unwrap();
        let mut too_large = accepted.clone();
        too_large.root.text = Some("\n".repeat(MAX_FRAME_TEXT_CHARACTERS + 1));
        let bounds_before = too_large.root.bounds;
        let viewport = too_large.viewport;
        assert_eq!(
            renderer.layout_tree(&mut too_large.root, viewport),
            Err(RenderError::TextBudgetExceeded)
        );
        assert_eq!(too_large.root.bounds, bounds_before);
        assert_eq!(too_large.root.text_layout, None);
        assert_eq!(
            renderer.commit(too_large),
            Err(RenderError::TextBudgetExceeded)
        );
        assert_eq!(renderer.last_frame().unwrap().frame_id, accepted.frame_id);

        let mut malicious_plan = accepted;
        malicious_plan.root.text = Some("A".into());
        malicious_plan.root.text_style = Some(TextStyle::default());
        malicious_plan.root.text_layout = Some(TextLayout {
            flow: None,
            measurement: TextMeasurement::Fallback,
            metrics: TextMetrics {
                width: 1.0,
                height: 1.0,
                line_count: 1,
            },
            glyphs: vec![
                GlyphPosition {
                    character: 'A',
                    x: 0.0,
                    baseline_y: 0.0
                };
                MAX_FRAME_TEXT_CHARACTERS + 1
            ],
        });
        assert_eq!(
            renderer.commit(malicious_plan),
            Err(RenderError::TextBudgetExceeded)
        );
    }

    #[test]
    fn glyph_positions_require_typed_style_and_finite_absolute_coordinates() {
        let mut value = frame();
        value.root.text = Some("A".into());
        value.root.text_layout = Some(layout_text(
            "A",
            TextStyle::default(),
            None,
            &mut FallbackTextMeasurer,
        ));
        let mut renderer = SoftwareRenderer::new();
        assert_eq!(
            renderer.commit(value.clone()),
            Err(RenderError::InvalidTextLayout)
        );
        value.root.text_style = Some(TextStyle::default());
        value.root.bounds.x = f32::MAX;
        value.root.text_layout.as_mut().unwrap().glyphs[0].x = f32::MAX;
        assert_eq!(renderer.commit(value), Err(RenderError::InvalidTextLayout));
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_text_layout_uses_font_advances_and_paints_accepted_wrapped_plan() {
        let mut renderer = SkiaRenderer::new();
        let font = renderer
            .canvas
            .native_fonts
            .for_character('W', 10.0)
            .expect("native text measurement conformance requires a host font containing W");
        let advance = font.measure_str("W", None).0;
        assert!(advance > 0.0);
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: 80.0,
        };
        let mut value = frame();
        value.viewport = viewport;
        value.root = RenderNode::new("root", viewport).with_style(LayoutStyle::default());
        value.root.children.push(
            auto_layout_node(
                "label",
                LayoutStyle {
                    width: Some(advance * 2.1),
                    ..LayoutStyle::default()
                },
            )
            .with_text("WWWW")
            .with_text_style(TextStyle {
                font_size: 10.0,
                line_height: LineHeight::Px(30.0),
                flow: None,
            }),
        );
        renderer.layout_tree(&mut value.root, viewport).unwrap();
        let node = &value.root.children[0];
        let plan = node.text_layout.as_ref().unwrap();
        assert_eq!(plan.measurement, TextMeasurement::Native);
        assert_eq!(plan.metrics.line_count, 2);
        assert_layout_close(plan.glyphs[1].x, advance);
        assert_eq!(plan.glyphs[2].x, 0.0);
        assert_layout_close(plan.glyphs[2].baseline_y - plan.glyphs[0].baseline_y, 30.0);
        assert_eq!(node.bounds.height, 60.0);
        let mut expected = skia::surfaces::raster_n32_premul((80, 80)).unwrap();
        expected.canvas().clear(skia::Color::TRANSPARENT);
        let paint = skia::Paint::new(skia::Color4f::from(skia::Color::BLACK), None);
        for glyph in &plan.glyphs {
            expected.canvas().draw_str(
                "W",
                (node.bounds.x + glyph.x, node.bounds.y + glyph.baseline_y),
                &font,
                &paint,
            );
        }
        let expected =
            native_raster::readback_native(&mut expected, value.frame_id, 80, 80).unwrap();
        renderer.commit(value).unwrap();
        let actual = renderer.snapshot().unwrap();
        assert_eq!(
            actual.pixels, expected.pixels,
            "paint must consume the same glyph plan measured for layout"
        );
        assert!(actual.pixels.chunks(4).any(|pixel| pixel[3] != 0));
    }

    #[cfg(feature = "skia-backend")]
    #[test]
    fn native_zero_line_height_overflows_but_zero_font_size_has_no_ink() {
        for size in [10.0, 0.0] {
            let mut renderer = SkiaRenderer::new();
            let viewport = Rect {
                x: 0.0,
                y: 0.0,
                width: 60.0,
                height: 60.0,
            };
            let mut value = frame();
            value.viewport = viewport;
            value.root = RenderNode::new("root", viewport).with_style(LayoutStyle::default());
            value.root.children.push(
                auto_layout_node(
                    "label",
                    LayoutStyle {
                        position: PositionMode::Absolute,
                        left: Some(10.0),
                        top: Some(30.0),
                        width: Some(40.0),
                        ..LayoutStyle::default()
                    },
                )
                .with_text("ABC")
                .with_text_style(TextStyle {
                    font_size: size,
                    line_height: LineHeight::Px(0.0),
                    flow: None,
                }),
            );
            renderer.layout_tree(&mut value.root, viewport).unwrap();
            assert_eq!(value.root.children[0].bounds.height, 0.0);
            renderer.commit(value).unwrap();
            let has_ink = renderer
                .snapshot()
                .unwrap()
                .pixels
                .chunks(4)
                .any(|pixel| pixel[3] != 0);
            assert_eq!(
                has_ink,
                size > 0.0,
                "line-height zero must retain glyph ink outside its zero-height box"
            );
        }
    }

    #[test]
    fn auto_column_height_counts_padding_margins_and_only_in_flow_gaps() {
        let mut root = frame().root.with_style(LayoutStyle::default());
        let mut card = auto_layout_node(
            "card",
            LayoutStyle {
                padding: EdgeInsets {
                    top: 10.0,
                    bottom: 6.0,
                    left: 8.0,
                    right: 8.0,
                },
                margin: EdgeInsets {
                    top: 3.0,
                    bottom: 5.0,
                    ..EdgeInsets::ZERO
                },
                gap: 4.0,
                ..LayoutStyle::default()
            },
        );
        card.children
            .push(auto_layout_node("text", LayoutStyle::default()).with_text("hello"));
        for (id, display, position) in [
            ("hidden", DisplayMode::None, PositionMode::Static),
            ("absolute", DisplayMode::Flex, PositionMode::Absolute),
            ("fixed", DisplayMode::Flex, PositionMode::Fixed),
        ] {
            card.children.push(auto_layout_node(
                id,
                LayoutStyle {
                    height: Some(90.0),
                    display,
                    position,
                    margin: EdgeInsets {
                        top: 50.0,
                        bottom: 50.0,
                        ..EdgeInsets::ZERO
                    },
                    ..LayoutStyle::default()
                },
            ));
        }
        card.children.push(auto_layout_node(
            "last",
            LayoutStyle {
                height: Some(12.0),
                margin: EdgeInsets {
                    top: 2.0,
                    bottom: 3.0,
                    ..EdgeInsets::ZERO
                },
                ..LayoutStyle::default()
            },
        ));
        root.children = vec![card, auto_layout_node("after", LayoutStyle::default())];
        let viewport = root.bounds;
        layout_tree(&mut root, viewport);
        let card = &root.children[0];
        assert_layout_close(card.bounds.height, 56.2);
        assert_layout_close(card.children[0].bounds.y, 13.0);
        assert_layout_close(card.children[4].bounds.y, 38.2);
        assert_eq!(card.children[1].bounds.height, 0.0);
        assert_layout_close(root.children[1].bounds.y, 64.2);
        assert_eq!(root.bounds.height, viewport.height);
    }

    #[test]
    fn auto_row_height_uses_maximum_outer_child_height() {
        let mut root = frame().root.with_style(LayoutStyle::default());
        let mut row = auto_layout_node(
            "row",
            LayoutStyle {
                direction: FlexDirection::Row,
                padding: EdgeInsets {
                    top: 3.0,
                    bottom: 5.0,
                    ..EdgeInsets::ZERO
                },
                gap: 7.0,
                ..LayoutStyle::default()
            },
        );
        for (id, height, top, bottom) in [("a", None, 2.0, 4.0), ("b", Some(25.0), 1.0, 2.0)] {
            let mut child = auto_layout_node(
                id,
                LayoutStyle {
                    width: Some(20.0),
                    height,
                    margin: EdgeInsets {
                        top,
                        bottom,
                        ..EdgeInsets::ZERO
                    },
                    ..LayoutStyle::default()
                },
            );
            if height.is_none() {
                child.text = Some("1234".into());
            }
            row.children.push(child);
        }
        root.children = vec![row, auto_layout_node("after", LayoutStyle::default())];
        let viewport = root.bounds;
        layout_tree(&mut root, viewport);
        assert_layout_close(root.children[0].bounds.height, 52.4);
        assert_layout_close(root.children[1].bounds.y, 52.4);
        assert_layout_close(root.children[0].children[0].bounds.height, 38.4);
        assert_eq!(root.children[0].children[1].bounds.height, 25.0);
        assert_eq!(root.children[0].children[1].bounds.x, 27.0);
    }

    #[test]
    fn auto_height_wraps_at_final_content_width_and_can_shrink_after_relayout() {
        let mut root = frame().root.with_style(LayoutStyle {
            width: Some(64.0),
            ..LayoutStyle::default()
        });
        let mut card = auto_layout_node(
            "card",
            LayoutStyle {
                padding: EdgeInsets {
                    top: 4.0,
                    bottom: 4.0,
                    left: 4.0,
                    right: 4.0,
                },
                ..LayoutStyle::default()
            },
        );
        card.children
            .push(auto_layout_node("line", LayoutStyle::default()).with_text("12345678"));
        root.children = vec![card, auto_layout_node("after", LayoutStyle::default())];
        let viewport = root.bounds;
        layout_tree(&mut root, viewport);
        assert_eq!(root.children[0].children[0].bounds.width, 56.0);
        assert_layout_close(root.children[0].bounds.height, 46.4);
        assert_layout_close(root.children[1].bounds.y, 46.4);
        root.children[0].children[0].text = Some("short".into());
        layout_tree(&mut root, viewport);
        assert_layout_close(root.children[0].bounds.height, 27.2);
        assert_layout_close(root.children[1].bounds.y, 27.2);
    }

    #[test]
    fn auto_measurement_preserves_explicit_heights_and_unstyled_legacy_rectangles() {
        let mut legacy = frame().root;
        legacy.children.push(RenderNode::new(
            "legacy",
            Rect {
                x: 12.0,
                y: 23.0,
                width: 34.0,
                height: 45.0,
            },
        ));
        let previous = legacy.clone();
        let viewport = legacy.bounds;
        layout_tree(&mut legacy, viewport);
        assert_eq!(legacy, previous);

        let mut root = previous.with_style(LayoutStyle::default());
        let mut fixed = auto_layout_node(
            "fixed-height",
            LayoutStyle {
                height: Some(30.0),
                ..LayoutStyle::default()
            },
        );
        fixed.children.push(auto_layout_node(
            "overflow",
            LayoutStyle {
                height: Some(100.0),
                ..LayoutStyle::default()
            },
        ));
        root.children = vec![fixed, auto_layout_node("after", LayoutStyle::default())];
        layout_tree(&mut root, viewport);
        assert_eq!(root.children[0].bounds.height, 30.0);
        assert_eq!(root.children[1].bounds.y, 30.0);
    }

    #[test]
    fn lays_out_reverse_flex_directions_from_the_main_end() {
        let mut row = RenderNode::new(
            "row",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 40.0,
            },
        )
        .with_style(LayoutStyle {
            direction: FlexDirection::RowReverse,
            padding: EdgeInsets {
                left: 10.0,
                right: 10.0,
                ..EdgeInsets::ZERO
            },
            gap: 5.0,
            ..LayoutStyle::default()
        });
        row.children.push(RenderNode::new(
            "first",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 10.0,
            },
        ));
        row.children.push(RenderNode::new(
            "second",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 30.0,
                height: 10.0,
            },
        ));
        layout_tree(
            &mut row,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 40.0,
            },
        );
        assert_eq!(row.children[0].bounds.x, 170.0);
        assert_eq!(row.children[1].bounds.x, 135.0);

        let mut column = RenderNode::new(
            "column",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 40.0,
                height: 100.0,
            },
        )
        .with_style(LayoutStyle {
            direction: FlexDirection::ColumnReverse,
            padding: EdgeInsets {
                top: 4.0,
                bottom: 4.0,
                ..EdgeInsets::ZERO
            },
            gap: 3.0,
            ..LayoutStyle::default()
        });
        column.children.push(RenderNode::new(
            "first",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        ));
        column.children.push(RenderNode::new(
            "second",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 15.0,
            },
        ));
        layout_tree(
            &mut column,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 40.0,
                height: 100.0,
            },
        );
        assert_eq!(column.children[0].bounds.y, 86.0);
        assert_eq!(column.children[1].bounds.y, 68.0);
    }

    #[test]
    fn lays_out_relative_absolute_and_fixed_wxss_positions() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        };
        let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle {
            width: Some(200.0),
            height: Some(100.0),
            position: PositionMode::Relative,
            ..LayoutStyle::default()
        });
        let normal = RenderNode::new(
            "normal",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 10.0,
            },
        )
        .with_style(LayoutStyle {
            width: Some(20.0),
            height: Some(10.0),
            ..LayoutStyle::default()
        });
        let relative = RenderNode::new(
            "relative",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        )
        .with_style(LayoutStyle {
            width: Some(10.0),
            height: Some(10.0),
            position: PositionMode::Relative,
            left: Some(7.0),
            top: Some(3.0),
            ..LayoutStyle::default()
        });
        let absolute = RenderNode::new(
            "absolute",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
        )
        .with_style(LayoutStyle {
            width: Some(30.0),
            height: Some(20.0),
            position: PositionMode::Absolute,
            right: Some(5.0),
            bottom: Some(6.0),
            ..LayoutStyle::default()
        });
        let fixed = RenderNode::new(
            "fixed",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
        )
        .with_style(LayoutStyle {
            width: Some(8.0),
            height: Some(9.0),
            position: PositionMode::Fixed,
            left: Some(2.0),
            top: Some(4.0),
            ..LayoutStyle::default()
        });
        root.children = vec![normal, relative, absolute, fixed];

        layout_tree(&mut root, viewport);

        assert_eq!(
            root.children[0].bounds,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 10.0,
            }
        );
        // Relative offsets move the painted box while preserving its flow
        // slot; out-of-flow nodes do not advance that cursor.
        assert_eq!(
            root.children[1].bounds,
            Rect {
                x: 7.0,
                y: 13.0,
                width: 10.0,
                height: 10.0,
            }
        );
        assert_eq!(
            root.children[2].bounds,
            Rect {
                x: 165.0,
                y: 74.0,
                width: 30.0,
                height: 20.0,
            }
        );
        assert_eq!(
            root.children[3].bounds,
            Rect {
                x: 2.0,
                y: 4.0,
                width: 8.0,
                height: 9.0,
            }
        );
    }

    #[test]
    fn display_none_children_do_not_consume_flow_space() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle {
            width: Some(100.0),
            height: Some(100.0),
            ..LayoutStyle::default()
        });
        root.children.push(
            RenderNode::new(
                "hidden",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 10.0,
                    height: 20.0,
                },
            )
            .with_style(LayoutStyle {
                width: Some(10.0),
                height: Some(20.0),
                display: DisplayMode::None,
                ..LayoutStyle::default()
            }),
        );
        root.children.push(
            RenderNode::new(
                "visible",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 10.0,
                    height: 7.0,
                },
            )
            .with_style(LayoutStyle {
                width: Some(10.0),
                height: Some(7.0),
                ..LayoutStyle::default()
            }),
        );

        layout_tree(&mut root, viewport);

        assert_eq!(root.children[0].bounds.width, 0.0);
        assert_eq!(root.children[0].bounds.height, 0.0);
        assert_eq!(root.children[1].bounds.y, 0.0);
    }

    #[test]
    fn hit_test_returns_topmost_path_for_event_dispatch() {
        let mut root = frame().root;
        let mut back = RenderNode::new(
            "back",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 20.0,
            },
        );
        back.tag = Some("view".into());
        let front = RenderNode::new(
            "front",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 20.0,
            },
        );
        back.children.push(front);
        root.children.push(back);
        let path = root.hit_test_path(5.0, 5.0);
        assert_eq!(
            path.iter().map(|node| node.id.as_str()).collect::<Vec<_>>(),
            vec!["root", "back", "front"]
        );
        assert_eq!(
            root.hit_test(5.0, 5.0).map(|node| node.id.as_str()),
            Some("front")
        );
        assert!(root.hit_test(400.0, 400.0).is_none());
    }

    #[test]
    fn absolute_child_hits_through_zero_height_native_ancestors_and_keeps_bubble_path() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 160.0,
        };
        let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle::default());
        let mut host = auto_layout_node("component-host", LayoutStyle::default());
        let mut native = auto_layout_node("native-wrapper", LayoutStyle::default());
        native.tag = Some("view".into());
        let marker = auto_layout_node(
            "absolute-marker",
            LayoutStyle {
                position: PositionMode::Absolute,
                left: Some(24.0),
                top: Some(32.0),
                width: Some(64.0),
                height: Some(48.0),
                ..LayoutStyle::default()
            },
        );
        native.children.push(marker);
        host.children.push(native);
        root.children.push(host);
        layout_tree(&mut root, viewport);
        assert_eq!(root.children[0].bounds.height, 0.0);
        assert_eq!(root.children[0].children[0].bounds.height, 0.0);
        assert_eq!(
            root.hit_test_path(40.0, 48.0)
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "root",
                "component-host",
                "native-wrapper",
                "absolute-marker"
            ]
        );
        assert_eq!(
            root.hit_test(100.0, 90.0).map(|node| node.id.as_str()),
            Some("root")
        );
    }

    fn overflowing_hit_tree() -> RenderNode {
        let mut root = RenderNode::new(
            "root",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
        );
        let mut wrapper = RenderNode::new(
            "wrapper",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 20.0,
                height: 20.0,
            },
        );
        wrapper.children.push(RenderNode::new(
            "overflowing-child",
            Rect {
                x: 10.0,
                y: 10.0,
                width: 40.0,
                height: 40.0,
            },
        ));
        root.children.push(wrapper);
        root
    }

    #[test]
    fn explicit_overflow_clips_reject_children_outside_the_ancestor() {
        for overflow in ["hidden", "clip", "scroll", "auto", "HIDDEN"] {
            let mut root = overflowing_hit_tree();
            root.children[0]
                .computed_style
                .insert("overflow".into(), overflow.into());
            assert_eq!(
                root.hit_test(30.0, 30.0).map(|node| node.id.as_str()),
                Some("root"),
                "overflow: {overflow} must prune clipped descendants"
            );
            assert_eq!(
                root.hit_test(15.0, 15.0).map(|node| node.id.as_str()),
                Some("overflowing-child"),
                "overflow: {overflow} must keep children inside the clip"
            );
        }
        let mut root = overflowing_hit_tree();
        root.children[0]
            .computed_style
            .insert("overflow".into(), "visible".into());
        assert_eq!(
            root.hit_test(30.0, 30.0).map(|node| node.id.as_str()),
            Some("overflowing-child")
        );
    }

    #[test]
    fn overflow_axes_preserve_independent_clip_and_css_visible_to_auto_rules() {
        let mut root = overflowing_hit_tree();
        root.children[0]
            .computed_style
            .insert("overflow".into(), "clip visible".into());
        assert_eq!(
            root.hit_test(15.0, 30.0).map(|node| node.id.as_str()),
            Some("overflowing-child")
        );
        assert_eq!(
            root.hit_test(30.0, 15.0).map(|node| node.id.as_str()),
            Some("root")
        );
        root.children[0]
            .computed_style
            .insert("overflow-x".into(), "visible".into());
        root.children[0]
            .computed_style
            .insert("overflow-y".into(), "clip".into());
        assert_eq!(
            root.hit_test(30.0, 15.0).map(|node| node.id.as_str()),
            Some("overflowing-child")
        );
        assert_eq!(
            root.hit_test(15.0, 30.0).map(|node| node.id.as_str()),
            Some("root")
        );
        root.children[0]
            .computed_style
            .insert("overflow-y".into(), "hidden".into());
        assert_eq!(
            root.hit_test(30.0, 15.0).map(|node| node.id.as_str()),
            Some("root"),
            "visible computes to auto beside overflow-y hidden"
        );
    }

    #[test]
    fn rounded_clips_constrain_descendants_only_when_overflow_clips() {
        let mut root = overflowing_hit_tree();
        root.children[0].style = Some(LayoutStyle {
            border_radius: [CornerRadius { x: 10.0, y: 10.0 }; 4],
            ..LayoutStyle::default()
        });
        root.children[0].children[0].bounds = root.children[0].bounds;
        assert_eq!(
            root.hit_test(1.0, 1.0).map(|node| node.id.as_str()),
            Some("overflowing-child"),
            "a parent's rounded background does not clip visible descendants"
        );
        root.children[0]
            .computed_style
            .insert("overflow".into(), "hidden".into());
        assert_eq!(
            root.hit_test(1.0, 1.0).map(|node| node.id.as_str()),
            Some("root")
        );
        assert_eq!(
            root.hit_test(5.0, 5.0).map(|node| node.id.as_str()),
            Some("overflowing-child")
        );
    }

    #[test]
    fn overflow_clips_follow_the_ancestor_transform() {
        let mut root = overflowing_hit_tree();
        root.children[0].style = Some(LayoutStyle {
            transform: Some(Transform2D {
                e: 20.0,
                f: 5.0,
                ..Transform2D::IDENTITY
            }),
            ..LayoutStyle::default()
        });
        root.children[0]
            .computed_style
            .insert("overflow".into(), "hidden".into());
        assert_eq!(
            root.hit_test(35.0, 20.0).map(|node| node.id.as_str()),
            Some("overflowing-child")
        );
        assert_eq!(
            root.hit_test(50.0, 35.0).map(|node| node.id.as_str()),
            Some("root")
        );
        root.children[0].computed_style.clear();
        assert_eq!(
            root.hit_test(50.0, 35.0).map(|node| node.id.as_str()),
            Some("overflowing-child")
        );
    }

    #[test]
    fn overflow_traversal_skips_display_none_but_keeps_transparent_targets() {
        let mut root = overflowing_hit_tree();
        root.hit_testable = false;
        root.children[0].hit_testable = false;
        assert!(root.hit_test_path(90.0, 90.0).is_empty());
        assert_eq!(
            root.hit_test_path(30.0, 30.0)
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            vec!["root", "wrapper", "overflowing-child"]
        );
        root.children[0].style = Some(LayoutStyle {
            display: DisplayMode::None,
            ..LayoutStyle::default()
        });
        assert!(root.hit_test_path(30.0, 30.0).is_empty());
        root.children[0].style = None;
        root.children[0].opacity = 0.0;
        assert_eq!(
            root.hit_test_path(30.0, 30.0)
                .iter()
                .map(|node| node.id.as_str())
                .collect::<Vec<_>>(),
            vec!["root", "wrapper", "overflowing-child"]
        );
    }

    #[test]
    fn node_geometries_compose_nested_transform_origins_in_paint_coordinates() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        };
        let mut root = RenderNode::new("root", viewport).with_style(LayoutStyle {
            transform: Some(Transform2D {
                e: 7.0,
                f: -3.0,
                ..Transform2D::IDENTITY
            }),
            ..LayoutStyle::default()
        });
        let mut wrapper = RenderNode::new(
            "wrapper",
            Rect {
                x: 10.0,
                y: 20.0,
                width: 40.0,
                height: 30.0,
            },
        )
        .with_style(LayoutStyle {
            transform: Some(Transform2D {
                a: 0.0,
                b: 1.0,
                c: -1.0,
                d: 0.0,
                e: 0.0,
                f: 0.0,
            }),
            transform_origin: Some(TransformOrigin {
                x: TransformOriginValue {
                    value: 0.0,
                    unit: TransformOriginUnit::Px,
                },
                y: TransformOriginValue {
                    value: 0.0,
                    unit: TransformOriginUnit::Px,
                },
            }),
            ..LayoutStyle::default()
        });
        wrapper.children.push(
            RenderNode::new(
                "leaf",
                Rect {
                    x: 20.0,
                    y: 25.0,
                    width: 10.0,
                    height: 4.0,
                },
            )
            .with_style(LayoutStyle {
                transform: Some(Transform2D {
                    a: 2.0,
                    d: 0.5,
                    ..Transform2D::IDENTITY
                }),
                // The leaf scales about its default center, then its parent
                // rotates about its top-left, then the root translates.
                ..LayoutStyle::default()
            }),
        );
        root.children.push(wrapper);
        let frame = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport,
            root,
        };
        let geometries = frame.node_geometries();
        assert_eq!(geometries.len(), 3);
        assert_eq!(
            geometries[1].bounds,
            Rect {
                x: -13.0,
                y: 17.0,
                width: 30.0,
                height: 40.0,
            }
        );
        assert_eq!(
            geometries[2].bounds,
            Rect {
                x: 9.0,
                y: 22.0,
                width: 2.0,
                height: 20.0,
            }
        );
        assert_eq!(
            frame.root.hit_test(10.0, 30.0).map(|node| node.id.as_str()),
            Some("leaf"),
            "geometry and hit testing must use the same nested coordinate space"
        );
    }

    #[test]
    fn node_geometries_use_all_four_corners_for_shear_and_reflection() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let mut root = RenderNode::new("root", viewport);
        root.children.push(
            RenderNode::new(
                "sheared",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 10.0,
                    height: 20.0,
                },
            )
            .with_style(LayoutStyle {
                transform: Some(Transform2D {
                    a: 1.0,
                    b: 1.0,
                    c: 1.0,
                    d: -1.0,
                    e: 0.0,
                    f: 0.0,
                }),
                ..LayoutStyle::default()
            }),
        );
        let frame = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport,
            root,
        };
        assert_eq!(
            frame.node_geometries()[1].bounds,
            Rect {
                x: -10.0,
                y: -5.0,
                width: 30.0,
                height: 30.0,
            },
            "the opposite diagonal alone misses the y extrema"
        );
    }

    #[test]
    fn node_geometries_keep_preorder_parents_display_inheritance_and_scroll_metadata() {
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let mut root = RenderNode::new("root", viewport);
        root.opacity = 0.0;
        root.scroll_offset = Some(ScrollOffset {
            scroll_left: 17.0,
            scroll_top: 29.0,
        });
        let mut hidden = RenderNode::new("hidden", viewport).with_style(LayoutStyle {
            display: DisplayMode::None,
            ..LayoutStyle::default()
        });
        hidden
            .children
            .push(RenderNode::new("hidden-child", viewport));
        let mut visible = RenderNode::new("visible", viewport);
        visible
            .computed_style
            .insert("overflow".into(), "hidden".into());
        visible.children.push(RenderNode::new(
            "outside-child",
            Rect {
                x: 110.0,
                y: 120.0,
                width: 20.0,
                height: 30.0,
            },
        ));
        root.children = vec![hidden, visible, RenderNode::new("last", viewport)];
        let frame = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 1,
            viewport,
            root,
        };
        let geometries = frame.node_geometries();
        assert_eq!(
            geometries
                .iter()
                .map(|geometry| geometry.node.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "root",
                "hidden",
                "hidden-child",
                "visible",
                "outside-child",
                "last"
            ]
        );
        assert_eq!(
            geometries
                .iter()
                .map(|geometry| geometry.parent)
                .collect::<Vec<_>>(),
            vec![None, Some(0), Some(1), Some(0), Some(3), Some(0)]
        );
        assert_eq!(
            geometries
                .iter()
                .map(|geometry| geometry.displayed)
                .collect::<Vec<_>>(),
            vec![true, false, false, true, true, true],
            "display:none affects descendants, while opacity does not remove geometry"
        );
        assert_eq!(
            geometries[4].bounds,
            Rect {
                x: 110.0,
                y: 120.0,
                width: 20.0,
                height: 30.0,
            },
            "geometry remains unclipped and metadata scroll offsets do not move painted nodes"
        );
        assert!(std::ptr::eq(
            geometries[4].node,
            &frame.root.children[1].children[0]
        ));
    }

    #[test]
    fn transformed_nodes_use_world_matrix_for_hit_testing() {
        let mut root = RenderNode::new(
            "root",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
        );
        let child = RenderNode::new(
            "translated",
            Rect {
                x: 10.0,
                y: 10.0,
                width: 10.0,
                height: 10.0,
            },
        )
        .with_style(LayoutStyle {
            transform: Some(Transform2D {
                e: 20.0,
                ..Transform2D::IDENTITY
            }),
            ..LayoutStyle::default()
        });
        root.children.push(child);
        assert_eq!(
            root.hit_test(35.0, 15.0).map(|node| node.id.as_str()),
            Some("translated")
        );
        assert_eq!(
            root.hit_test(15.0, 15.0).map(|node| node.id.as_str()),
            Some("root")
        );
    }

    #[test]
    fn software_snapshot_rasterizes_transformed_backgrounds() {
        let mut renderer = SoftwareRenderer::new();
        let mut value = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 12,
            viewport: Rect {
                x: 0.0,
                y: 0.0,
                width: 40.0,
                height: 20.0,
            },
            root: RenderNode::new(
                "root",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 40.0,
                    height: 20.0,
                },
            ),
        };
        let mut child = RenderNode::new(
            "translated",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
        );
        child.background = Some(Color {
            red: 1,
            green: 2,
            blue: 3,
            alpha: 255,
        });
        child.style = Some(LayoutStyle {
            transform: Some(Transform2D {
                e: 10.0,
                f: 3.0,
                ..Transform2D::IDENTITY
            }),
            ..LayoutStyle::default()
        });
        value.root.children.push(child);
        renderer.commit(value).unwrap();
        let pixels = renderer.snapshot().unwrap().pixels;
        let translated = ((4 * 40 + 12) * 4) as usize;
        assert_eq!(&pixels[translated..translated + 4], &[1, 2, 3, 255]);
        assert_eq!(pixels[4], 0);
    }

    #[test]
    fn software_snapshot_clips_backgrounds_to_wxss_border_radius() {
        let mut renderer = SoftwareRenderer::new();
        let mut value = RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 13,
            viewport: Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
            root: RenderNode::new(
                "root",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 5.0,
                    height: 5.0,
                },
            ),
        };
        let mut card = RenderNode::new(
            "card",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
        );
        card.background = Some(Color {
            red: 20,
            green: 40,
            blue: 60,
            alpha: 255,
        });
        card.style = Some(LayoutStyle {
            border_radius: [CornerRadius { x: 2.0, y: 2.0 }; 4],
            ..LayoutStyle::default()
        });
        value.root.children.push(card);
        renderer.commit(value).unwrap();
        let pixels = renderer.snapshot().unwrap().pixels;
        // Pixel centers at (0.5, 0.5) sit outside the quarter ellipse, while
        // (1.5, 1.5) and the center remain painted.
        assert_eq!(&pixels[0..4], &[0, 0, 0, 0]);
        assert_eq!(&pixels[24..28], &[20, 40, 60, 255]);
        assert_eq!(
            &pixels[(2 * 5 + 2) * 4..(2 * 5 + 2) * 4 + 4],
            &[20, 40, 60, 255]
        );
    }

    fn overflow_paint_frame() -> RenderFrame {
        let mut root = overflowing_hit_tree();
        root.background = Some(Color::WHITE);
        root.children[0].children[0].background = Some(Color::BLACK);
        RenderFrame {
            images: std::collections::BTreeMap::new(),
            frame_id: 51,
            viewport: root.bounds,
            root,
        }
    }

    fn assert_overflow_pixels(frame: &RenderFrame, expected: &[(u32, u32, [u8; 4])]) {
        let mut software = SoftwareRenderer::new();
        software.commit(frame.clone()).unwrap();
        let mut native = SkiaRenderer::new();
        native.commit(frame.clone()).unwrap();
        // With skia-backend this checks actual raster readback. Without it,
        // SkiaRenderer retains its explicitly identified software fallback.
        for (backend, snapshot) in [
            ("software", software.snapshot().unwrap()),
            ("native-or-declared-fallback", native.snapshot().unwrap()),
        ] {
            for &(x, y, color) in expected {
                let offset = ((y * snapshot.width + x) * 4) as usize;
                assert_eq!(
                    &snapshot.pixels[offset..offset + 4],
                    &color,
                    "{backend} pixel ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn overflow_paint_and_targeting_share_explicit_clip_modes() {
        for mode in ["visible", "hidden", "clip", "scroll", "auto", "HIDDEN"] {
            let mut value = overflow_paint_frame();
            value.root.children[0]
                .computed_style
                .insert("overflow".into(), mode.into());
            let clipped = mode != "visible";
            assert_overflow_pixels(
                &value,
                &[
                    (15, 15, [0, 0, 0, 255]),
                    (
                        30,
                        30,
                        if clipped {
                            [255, 255, 255, 255]
                        } else {
                            [0, 0, 0, 255]
                        },
                    ),
                ],
            );
            assert_eq!(
                value.root.hit_test(30.5, 30.5).unwrap().id,
                if clipped { "root" } else { "overflowing-child" }
            );
        }
    }

    #[test]
    fn overflow_paint_preserves_single_axis_stripes_and_visible_computation() {
        for (mode, x_clipped, y_clipped) in [
            ("clip visible", true, false),
            ("visible clip", false, true),
            ("visible hidden", true, true),
            ("auto visible", true, true),
        ] {
            let mut value = overflow_paint_frame();
            let wrapper = &mut value.root.children[0];
            wrapper
                .computed_style
                .insert("overflow".into(), mode.into());
            // Rounded corners do not narrow an independent one-axis clip.
            wrapper.style = Some(LayoutStyle {
                border_radius: [CornerRadius { x: 10.0, y: 10.0 }; 4],
                ..LayoutStyle::default()
            });
            assert_overflow_pixels(
                &value,
                &[
                    (
                        15,
                        30,
                        if y_clipped {
                            [255, 255, 255, 255]
                        } else {
                            [0, 0, 0, 255]
                        },
                    ),
                    (
                        30,
                        15,
                        if x_clipped {
                            [255, 255, 255, 255]
                        } else {
                            [0, 0, 0, 255]
                        },
                    ),
                ],
            );
        }
        let mut value = overflow_paint_frame();
        let style = &mut value.root.children[0].computed_style;
        style.insert("overflow".into(), "hidden".into());
        style.insert("overflow-x".into(), "visible".into());
        style.insert("overflow-y".into(), "clip".into());
        assert_overflow_pixels(
            &value,
            &[(30, 15, [0, 0, 0, 255]), (15, 30, [255, 255, 255, 255])],
        );
    }

    #[test]
    fn overflow_rounded_paint_clips_descendants_without_implicitly_clipping_visible_children() {
        let mut value = overflow_paint_frame();
        let wrapper = &mut value.root.children[0];
        wrapper.style = Some(LayoutStyle {
            // Oversized radii normalize to the same 10px circle used by
            // targeting; no independent painter radius normalization exists.
            border_radius: [CornerRadius { x: 80.0, y: 80.0 }; 4],
            ..LayoutStyle::default()
        });
        wrapper.background = Some(Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        });
        wrapper.children[0].bounds = Rect {
            x: -10.0,
            y: -10.0,
            width: 60.0,
            height: 60.0,
        };
        assert_overflow_pixels(&value, &[(0, 0, [0, 0, 0, 255]), (30, 15, [0, 0, 0, 255])]);
        value.root.children[0]
            .computed_style
            .insert("overflow".into(), "hidden".into());
        assert_overflow_pixels(
            &value,
            &[
                (0, 0, [255, 255, 255, 255]),
                (10, 10, [0, 0, 0, 255]),
                (30, 15, [255, 255, 255, 255]),
            ],
        );
    }

    #[test]
    fn overflow_paint_intersects_nested_clips_and_restores_them_before_siblings() {
        let mut value = overflow_paint_frame();
        let outer = &mut value.root.children[0];
        outer
            .computed_style
            .insert("overflow".into(), "hidden".into());
        let inner = &mut outer.children[0];
        inner.background = None;
        inner
            .computed_style
            .insert("overflow".into(), "clip visible".into());
        let mut fill = RenderNode::new("nested-fill", value.viewport);
        fill.background = Some(Color::BLACK);
        inner.children.push(fill);
        let mut sibling = RenderNode::new(
            "sibling",
            Rect {
                x: 30.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
        );
        sibling.background = Some(Color {
            red: 255,
            green: 0,
            blue: 0,
            alpha: 255,
        });
        value.root.children.push(sibling);
        assert_overflow_pixels(
            &value,
            &[
                (5, 15, [255, 255, 255, 255]),
                (15, 15, [0, 0, 0, 255]),
                (25, 15, [255, 255, 255, 255]),
                (32, 2, [255, 0, 0, 255]),
            ],
        );
    }

    #[test]
    fn overflow_paint_rotates_the_actual_clip_instead_of_only_its_world_aabb() {
        let mut value = overflow_paint_frame();
        let wrapper = &mut value.root.children[0];
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        wrapper.style = Some(LayoutStyle {
            transform: Some(Transform2D {
                a: diagonal,
                b: diagonal,
                c: -diagonal,
                d: diagonal,
                e: 40.0,
                f: 20.0,
            }),
            ..LayoutStyle::default()
        });
        wrapper
            .computed_style
            .insert("overflow".into(), "hidden".into());
        wrapper.children[0].bounds = Rect {
            x: -40.0,
            y: -40.0,
            width: 100.0,
            height: 100.0,
        };
        assert_overflow_pixels(
            &value,
            &[
                (50, 30, [0, 0, 0, 255]),
                // Inside the diamond's AABB but outside its transformed edges.
                (37, 17, [255, 255, 255, 255]),
            ],
        );
        assert_eq!(value.root.hit_test(37.5, 17.5).unwrap().id, "root");
        assert_eq!(
            value.root.hit_test(50.5, 30.5).unwrap().id,
            "overflowing-child"
        );
        value.root.children[0]
            .computed_style
            .insert("overflow".into(), "clip visible".into());
        assert_overflow_pixels(
            &value,
            &[(37, 37, [0, 0, 0, 255]), (37, 17, [255, 255, 255, 255])],
        );
    }

    #[test]
    fn overflow_paint_ignores_scroll_metadata_and_skips_hidden_or_singular_subtrees() {
        let mut value = overflow_paint_frame();
        value.root.children[0]
            .computed_style
            .insert("overflow".into(), "hidden".into());
        value.root.children[0].scroll_offset = Some(ScrollOffset {
            scroll_left: 100.0,
            scroll_top: 100.0,
        });
        assert_overflow_pixels(
            &value,
            &[(15, 15, [0, 0, 0, 255]), (30, 30, [255, 255, 255, 255])],
        );
        value.root.children[0].style = Some(LayoutStyle {
            display: DisplayMode::None,
            ..LayoutStyle::default()
        });
        assert_overflow_pixels(&value, &[(15, 15, [255, 255, 255, 255])]);
        value.root.children[0].style = Some(LayoutStyle {
            transform: Some(Transform2D {
                a: 0.0,
                ..Transform2D::IDENTITY
            }),
            ..LayoutStyle::default()
        });
        assert_overflow_pixels(&value, &[(15, 15, [255, 255, 255, 255])]);
    }

    #[test]
    fn rectangular_overflow_clips_reduce_to_a_shared_scissor_without_shape_masks() {
        let mut state = RasterClipState::new(100, 100);
        state.push(
            OverflowClip {
                bounds: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 20.0,
                    height: 20.0,
                },
                radii: [CornerRadius::ZERO; 4],
                clip_x: true,
                clip_y: true,
            },
            Transform2D {
                a: 2.0,
                d: 3.0,
                f: 5.0,
                ..Transform2D::IDENTITY
            },
        );
        assert_eq!(
            (
                state.bounds.left,
                state.bounds.top,
                state.bounds.right,
                state.bounds.bottom
            ),
            (0, 5, 40, 65)
        );
        assert!(state.shapes.is_empty());
        state.push(
            OverflowClip {
                bounds: Rect {
                    x: 10.8,
                    y: 10.8,
                    width: 10.0,
                    height: 10.0,
                },
                radii: [CornerRadius::ZERO; 4],
                clip_x: true,
                clip_y: true,
            },
            Transform2D::IDENTITY,
        );
        assert_eq!(
            (
                state.bounds.left,
                state.bounds.top,
                state.bounds.right,
                state.bounds.bottom
            ),
            (11, 11, 21, 21)
        );
        assert!(state.shapes.is_empty());
    }

    #[test]
    fn reflected_overflow_pixel_centres_follow_inverse_hit_endpoint_ownership() {
        for (reflect_x, reflect_y, mode, points) in [
            (
                true,
                false,
                "clip visible",
                vec![
                    (16, 20, false),
                    (17, 20, true),
                    (48, 20, true),
                    (49, 20, false),
                ],
            ),
            (
                false,
                true,
                "visible clip",
                vec![
                    (20, 16, false),
                    (20, 17, true),
                    (20, 48, true),
                    (20, 49, false),
                ],
            ),
            (
                true,
                true,
                "hidden",
                vec![
                    (16, 48, false),
                    (48, 16, false),
                    (48, 48, true),
                    (49, 49, false),
                ],
            ),
        ] {
            let mut value = overflow_paint_frame();
            let wrapper = &mut value.root.children[0];
            wrapper.bounds = Rect {
                x: 12.0,
                y: 12.0,
                width: 32.0,
                height: 32.0,
            };
            let matrix = Transform2D {
                a: if reflect_x { -1.0 } else { 1.0 },
                d: if reflect_y { -1.0 } else { 1.0 },
                e: if reflect_x { 60.5 } else { 0.0 },
                f: if reflect_y { 60.5 } else { 0.0 },
                ..Transform2D::IDENTITY
            };
            wrapper.style = Some(LayoutStyle {
                transform: Some(matrix),
                // Origin lengths are relative to bounds. Cancel that offset
                // so the exact example matrix remains the world transform.
                transform_origin: Some(TransformOrigin {
                    x: TransformOriginValue {
                        value: -12.0,
                        unit: TransformOriginUnit::Px,
                    },
                    y: TransformOriginValue {
                        value: -12.0,
                        unit: TransformOriginUnit::Px,
                    },
                }),
                ..LayoutStyle::default()
            });
            assert_eq!(wrapper.local_transform(), matrix);
            wrapper
                .computed_style
                .insert("overflow".into(), mode.into());
            wrapper.children[0].bounds = value.viewport;
            let clip = wrapper.descendant_clip([CornerRadius::ZERO; 4]).unwrap();
            let mut clip_state = RasterClipState::new(100, 100);
            clip_state.push(clip, matrix);
            assert_eq!(
                clip_state.shapes.len(),
                1,
                "reflected clip retains inverse containment"
            );
            let mut software = SoftwareRenderer::new();
            software.commit(value.clone()).unwrap();
            let snapshot = software.snapshot().unwrap();
            // [12,44) reflected by x'=-x+60.5 is (16.5,48.5].
            // These exact pixel centres establish the software/hit contract;
            // native raster edge coverage is deliberately not inferred here.
            for (x, y, inside) in points {
                let offset = ((y * snapshot.width + x) * 4) as usize;
                assert_eq!(
                    &snapshot.pixels[offset..offset + 4],
                    if inside {
                        &[0, 0, 0, 255]
                    } else {
                        &[255, 255, 255, 255]
                    },
                    "reflection ({reflect_x}, {reflect_y}), pixel ({x}, {y})"
                );
                assert_eq!(
                    value
                        .root
                        .hit_test(x as f32 + 0.5, y as f32 + 0.5)
                        .unwrap()
                        .id,
                    if inside { "overflowing-child" } else { "root" }
                );
            }
        }
    }

    #[test]
    fn rotated_overflow_aabb_preserves_inclusive_local_edges_until_inverse_containment() {
        for (b, c, e, f, points) in [
            (
                1.0,
                -1.0,
                60.5,
                0.0,
                vec![(16, 20, false), (48, 20, true), (49, 20, false)],
            ),
            (
                -1.0,
                1.0,
                0.0,
                60.5,
                vec![(20, 16, false), (20, 48, true), (20, 49, false)],
            ),
            (
                -1.0,
                -1.0,
                60.5,
                60.5,
                vec![(16, 48, false), (48, 16, false), (48, 48, true)],
            ),
        ] {
            let mut value = overflow_paint_frame();
            let wrapper = &mut value.root.children[0];
            wrapper.bounds = Rect {
                x: 12.0,
                y: 12.0,
                width: 32.0,
                height: 32.0,
            };
            let matrix = Transform2D {
                a: 0.0,
                b,
                c,
                d: 0.0,
                e,
                f,
            };
            wrapper.style = Some(LayoutStyle {
                transform: Some(matrix),
                transform_origin: Some(TransformOrigin {
                    x: TransformOriginValue {
                        value: -12.0,
                        unit: TransformOriginUnit::Px,
                    },
                    y: TransformOriginValue {
                        value: -12.0,
                        unit: TransformOriginUnit::Px,
                    },
                }),
                ..LayoutStyle::default()
            });
            assert_eq!(wrapper.local_transform(), matrix);
            wrapper
                .computed_style
                .insert("overflow".into(), "hidden".into());
            wrapper.children[0].bounds = value.viewport;
            let inverse = matrix.inverse().unwrap();
            let clip = wrapper.descendant_clip([CornerRadius::ZERO; 4]).unwrap();
            let mut software = SoftwareRenderer::new();
            software.commit(value.clone()).unwrap();
            let snapshot = software.snapshot().unwrap();
            // Exact quarter turns (and their reflected composition) put the
            // inclusive local minimum onto the AABB's maximum. A scan bound
            // cannot reject that centre before checking the inverse shape.
            // This tests the software/target contract, not native AA rules.
            for (x, y, inside) in points {
                let local = inverse.apply((x as f32 + 0.5, y as f32 + 0.5));
                assert_eq!(clip.contains(local.0, local.1), inside);
                let offset = ((y * snapshot.width + x) * 4) as usize;
                assert_eq!(
                    &snapshot.pixels[offset..offset + 4],
                    if inside {
                        &[0, 0, 0, 255]
                    } else {
                        &[255, 255, 255, 255]
                    },
                    "matrix {matrix:?}, pixel ({x}, {y})"
                );
                assert_eq!(
                    value
                        .root
                        .hit_test(x as f32 + 0.5, y as f32 + 0.5)
                        .unwrap()
                        .id,
                    if inside { "overflowing-child" } else { "root" }
                );
            }
        }
    }

    #[test]
    fn rounded_backgrounds_exclude_corner_hit_targets() {
        let mut root = RenderNode::new(
            "root",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
        );
        let mut card = RenderNode::new(
            "card",
            Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
        );
        card.style = Some(LayoutStyle {
            border_radius: [CornerRadius { x: 2.0, y: 2.0 }; 4],
            ..LayoutStyle::default()
        });
        root.children.push(card);
        assert_eq!(
            root.hit_test(0.5, 0.5).map(|node| node.id.as_str()),
            Some("root")
        );
        assert_eq!(
            root.hit_test(1.5, 1.5).map(|node| node.id.as_str()),
            Some("card")
        );
    }

    #[test]
    fn old_frame_json_deserializes_with_hit_testing_enabled() {
        let json = r#"{"id":"root","bounds":{"x":0,"y":0,"width":1,"height":1},"background":null,"opacity":1,"children":[]}"#;
        let node: RenderNode = serde_json::from_str(json).unwrap();
        assert!(node.hit_testable);
        assert_eq!(node.style, None);
    }

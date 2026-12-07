use super::*;
use container_render_skia::{
    ImageMode, ImageResource, PageFrameTargetPolicy, RenderImage, RenderNode,
};

const DISPLAY_CANVAS: &str = "game";

impl Session {
    /// Publish the game display canvas on the host's normal frame lane. The
    /// independent canvas keeps its drawing history when the host reattaches
    /// or the frame is presented at a different physical density.
    pub fn prepare_game_presentation(&mut self, force: bool) -> Result<bool, BridgeError> {
        if !self.manifest.is_game() {
            return Err(BridgeError::invalid(
                "game presentation requires a game pack",
            ));
        }
        let host = &self.config.host;
        let viewport = Rect {
            x: 0.,
            y: 0.,
            width: host.window_width as f32,
            height: host.window_height as f32,
        };
        let scale = host
            .display_metrics
            .as_ref()
            .map_or(1., |metrics| metrics.pixel_ratio);
        let renderer = self.skia_backend.renderer.ensure_mut();
        let snapshot = renderer.canvas_snapshot_ref(DISPLAY_CANVAS);
        let frame_id = snapshot.map_or(0, |value| value.frame_id);
        if !force
            && renderer
                .last_frame()
                .is_some_and(|frame| frame.frame_id == frame_id && frame.viewport == viewport)
            && renderer.accepted_render_scale() == Some(scale)
        {
            return Ok(false);
        }

        // A game may wait for its first animation callback before drawing. A
        // transparent initial frame lets the native surface attach and present
        // without encountering a missing drawable and tearing down the GPU.
        let mut root = RenderNode::new(DISPLAY_CANVAS, viewport);
        let mut images = BTreeMap::new();
        if let Some(snapshot) = snapshot {
            // Canvas pixels are premultiplied. Frame image resources use
            // straight RGBA and get premultiplied at the presentation edge.
            let mut pixels = snapshot.pixels.clone();
            for rgba in pixels.as_chunks_mut::<4>().0 {
                let alpha = u32::from(rgba[3]);
                if (1..255).contains(&alpha) {
                    for channel in &mut rgba[..3] {
                        *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                    }
                }
            }
            root.image = Some(RenderImage {
                resource: DISPLAY_CANVAS.into(),
                mode: ImageMode::ScaleToFill,
            });
            images.insert(
                DISPLAY_CANVAS.into(),
                Arc::new(ImageResource {
                    width: snapshot.width,
                    height: snapshot.height,
                    pixels,
                }),
            );
        }
        let frame = RenderFrame {
            frame_id,
            viewport,
            root,
            images,
        };
        let accepted = renderer
            .prepare_page_frame(frame, PageFrameTargetPolicy::Development { scale })
            .map_err(|error| BridgeError::new(BridgeErrorCode::Render, error.to_string()))?
            .accept();
        drop(accepted);
        self.view.last_frame_id = Some(frame_id);
        self.pending_presentation = Some((None, frame_id, false));
        Ok(true)
    }
}

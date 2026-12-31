use super::*;
use container_core::native_webgl::{encode_rgba_base64, MetalFrame, Reply};
use container_ir::PresentationKey;

/// Only an acknowledged read is safe to reuse. A stale placement should not
/// be exported as a bitmap or advance the last presented revision either.
pub enum MetalDisposition {
    Presented,
    Bitmap,
    Cancelled,
}

/// A frame can be consumed exactly once per geometry revision without an
/// additional pixel export. Obscured canvases use the ordinary ordered host.
pub enum MetalPresentation {
    Current,
    Composited(u64, Option<BridgeEnvelope>),
    PageBitmap(u64, BridgeEnvelope),
    GameBitmap(u64, RenderSnapshot),
}

impl Session {
    /// Invoke the native consumer synchronously, without passing the texture
    /// through a bridge. A WebView cannot nominate another page's canvas by ID.
    pub fn present_metal_canvas(
        &mut self,
        key: Option<&PresentationKey>,
        occurrence: &str,
        previous: u64,
        compose: impl FnOnce(&MetalFrame<'_>, bool) -> Result<MetalDisposition, String>,
    ) -> Result<Option<MetalPresentation>, String> {
        let (context, previous_bitmap) = match key {
            None if self.manifest.is_game()
                && occurrence == "game"
                && !self.engine_execution_is_faulted() =>
            {
                (0, None)
            }
            Some(key) if self.presented_browser_key() == Some(key) => {
                let Some(id) = self
                    .owned_canvases
                    .contexts
                    .iter_mut()
                    .find_map(|(id, context)| {
                        let owner = context.binding.as_ref()?;
                        (context.native.is_some()
                            && owner.page_id == key.page_id
                            && owner.node_identity == occurrence
                            && context.node_generation == Some(owner.node_generation))
                        .then_some((*id, Some(&mut context.metal_bitmap)))
                    })
                else {
                    return Ok(None);
                };
                id
            }
            _ => return Ok(None),
        };
        let Some(engine) = self.quickjs_engine.as_ref() else {
            return Ok(None);
        };
        let Some(output) = engine.with_metal_canvas(context, |canvas, revision, premultiplied| {
            if revision == previous { return Ok(MetalPresentation::Current); }
            let frame = canvas.metal_frame()?;
            let (width, height) = (frame.width(), frame.height());
            let direct = match compose(&frame, premultiplied)? {
                MetalDisposition::Presented => true,
                MetalDisposition::Bitmap => false,
                MetalDisposition::Cancelled => return Ok(MetalPresentation::Current),
            };
            let clear_bitmap = previous_bitmap.is_some_and(|was_bitmap| std::mem::replace(was_bitmap, !direct));
            if direct && !clear_bitmap {
                return Ok(MetalPresentation::Composited(revision, None));
            }
            let frame_id = self.canvas_frame_sequence.max(self.view.last_frame_id.unwrap_or_default())
                .checked_add(1).ok_or("canvas frame identity exhausted")?;
            self.canvas_frame_sequence = frame_id;
            if direct {
                // Retire the last browser replacement before a transparent
                // overlay reveals it. The newer id also fences late downloads.
                let reset = key.map(|key| BridgeEnvelope::event(key.session_id.clone(), op::VIEW_CANVAS_DRAW, json!({
                    "key": key, "version":"1.0", "occurrenceId": occurrence, "frameId":frame_id.to_string(),
                    "width":width, "height":height, "reserve":false, "commands":[], "bitmaps":[],
                })));
                return Ok(MetalPresentation::Composited(revision, reset));
            }
            let Reply::Pixels(mut pixels) = canvas.execute(r#"{"op":"read"}"#, &[])? else {
                return Err("missing WebGL bitmap for native layer fallback".to_string());
            };
            if let Some(key) = key {
                let mut commands = vec![json!({"op":"setTransform","args":[1,0,0,-1,0,height]}),
                    json!({"op":"setImageSmoothing","args":[false]})];
                let mut bitmaps = Vec::new();
                let rows = 1024 * 1024 / width;
                for y in (0..height).step_by(rows as usize) {
                    let h = rows.min(height - y);
                    let id = bitmaps.len() + 1;
                    let rgba = encode_rgba_base64(&pixels, premultiplied, (y * width * 4) as usize, (h * width * 4) as usize)?;
                    bitmaps.push(json!({"id":id,"width":width,"height":h,"rgba":rgba}));
                    commands.push(json!({"op":"drawImage","args":["bitmap",id,0,0,width,h,0,y,width,h]}));
                }
                let event = BridgeEnvelope::event(key.session_id.clone(), op::VIEW_CANVAS_DRAW, json!({
                    "key": key, "version":"1.0", "occurrenceId": occurrence, "frameId":frame_id.to_string(),
                    "width":width, "height":height, "webgl":true, "reserve":false, "commands":commands, "bitmaps":bitmaps,
                }));
                return Ok(MetalPresentation::PageBitmap(revision, event));
            }
            // Game snapshots are top-left. Keep the original alpha convention.
            let stride = width as usize * 4;
            for y in 0..height as usize / 2 {
                let opposite = (height as usize - y - 1) * stride;
                let (top, bottom) = pixels.split_at_mut(opposite);
                top[y * stride..][..stride].swap_with_slice(&mut bottom[..stride]);
            }
            Ok(MetalPresentation::GameBitmap(revision, RenderSnapshot {
                frame_id, width, height, stride: width * 4,
                format: if premultiplied { "rgba8-premultiplied" } else { "rgba8" }.into(), pixels,
            }))
        }) else { return Ok(None) };
        output.map(Some)
    }
}

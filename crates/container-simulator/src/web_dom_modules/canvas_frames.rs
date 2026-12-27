// Only full WebGL replacements may leave the ordered SSE lane. Incremental
// 2D batches must be replayed in order, including across presentation ACKs.
use base64::Engine as _;
use std::collections::VecDeque;

#[derive(Debug, Clone)]
struct CachedCanvasFrame {
    id: u64,
    bytes: Arc<Vec<u8>>,
    notice: Value,
}

#[derive(Debug, Default)]
struct CanvasFrames(VecDeque<CachedCanvasFrame>);

impl WebSurfaceHandle {
    /// Reissue only the last complete frame of a generation that the runtime
    /// retained. Its HTTP request may have been cancelled by a setData swap.
    pub fn restore_webgl_frames(
        &self,
        key: &PresentationKey,
        retained: impl Fn(u64) -> bool,
        messages: &mut Vec<container_bridge::BridgeEnvelope>,
    ) {
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        let dom = &mut shared.dom;
        let (Some(old), Some(next)) = (&dom.accepted, &mut dom.pending) else {
            return;
        };
        if next.key != *key
            || old.key.session_id != key.session_id
            || old.key.surface_generation != key.surface_generation
            || old.key.page_id != key.page_id
        {
            return;
        }
        for frame in &old.frames.0 {
            if !retained(frame.id) {
                continue;
            }
            let mut frame = frame.clone();
            frame.notice["key"] = json!(key);
            messages.push(container_bridge::BridgeEnvelope::event(
                key.session_id.clone(),
                container_bridge::op::VIEW_CANVAS_DRAW,
                frame.notice.clone(),
            ));
            next.frames.0.push_back(frame);
        }
    }
}

impl DomState {
    fn canvas_view(&self, key: &PresentationKey) -> Option<&CachedView> {
        if !self.enabled
            || self.session_id != key.session_id
            || self.generation != key.surface_generation
        {
            return None;
        }
        self.accepted
            .iter()
            .chain(&self.pending)
            .find(|view| view.key == *key)
    }

    pub(super) fn canvas_bytes(&self, key: &PresentationKey, id: u64) -> Option<Arc<Vec<u8>>> {
        self.canvas_view(key)?
            .frames
            .0
            .iter()
            .find(|frame| frame.id == id)
            .map(|frame| Arc::clone(&frame.bytes))
    }
}

impl super::Shared {
    pub(super) fn detach_webgl_frames(&mut self, batch: &mut Value) {
        let Some(messages) = batch.get_mut("messages").and_then(Value::as_array_mut) else {
            return;
        };
        for message in messages {
            if message["op"] != "view.canvas.draw"
                || message["kind"] != "event"
                || message["payload"]["webgl"] != true
                || message["payload"]["reserve"] != false
            {
                continue;
            }
            // Do not rewrite anything until all strips are valid and retained.
            // Inline payloads remain usable by hosts without a cached DOM view.
            let draw = &mut message["payload"];
            self.cache_canvas_frame(draw);
        }
    }

    fn cache_canvas_frame(&mut self, draw: &mut Value) -> Option<()> {
        let key: PresentationKey = serde_json::from_value(draw["key"].clone()).ok()?;
        let id = draw["frameId"].as_str()?.parse::<u64>().ok()?;
        let view = self.dom.canvas_view(&key)?;
        if view.frames.0.back().is_some_and(|last| id <= last.id) {
            return None;
        }
        let width = draw["width"].as_u64()?;
        let height = draw["height"].as_u64()?;
        let size = width.checked_mul(height)?.checked_mul(4)?;
        let size = usize::try_from(size).ok()?;
        let strips = draw["bitmaps"].as_array()?;
        if size == 0 || size > MAX_FRAME_BYTES || strips.is_empty() || strips.len() > 32 {
            return None;
        }
        // Retain a short replay window. Outstanding HTTP readers still count
        // against the existing weak capacity ledger after eviction.
        let frames = &mut self
            .dom
            .accepted
            .iter_mut()
            .chain(&mut self.dom.pending)
            .find(|view| view.key == key)?
            .frames
            .0;
        while frames.len() >= 8
            || frames.iter().map(|frame| frame.bytes.len()).sum::<usize>() + size
                > MAX_FRAME_BYTES * 2
        {
            frames.pop_front()?;
        }
        self.ensure_frame_capacity(size, 0, 0).ok()?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(size).ok()?;
        pixels.resize(size, 0);
        let mut rest = pixels.as_mut_slice();
        for strip in strips {
            if strip["width"] != width {
                return None;
            }
            let length = usize::try_from(
                width
                    .checked_mul(strip["height"].as_u64()?)?
                    .checked_mul(4)?,
            )
            .ok()?;
            if length == 0 || length > rest.len() {
                return None;
            }
            let (out, tail) = rest.split_at_mut(length);
            if base64::engine::general_purpose::STANDARD
                .decode_slice(strip["rgba"].as_str()?, out)
                .ok()?
                != length
            {
                return None;
            }
            rest = tail;
        }
        if !rest.is_empty() {
            return None;
        }
        let bytes = Arc::new(pixels);
        self.track_response(&bytes);
        self.ensure_frame_capacity(0, 0, 0).ok()?;
        let view = self
            .dom
            .accepted
            .iter_mut()
            .chain(&mut self.dom.pending)
            .find(|view| view.key == key)?;
        for bitmap in draw["bitmaps"].as_array_mut()? {
            bitmap.as_object_mut()?.remove("rgba");
        }
        draw["rgbaBytes"] = json!(size);
        view.frames.0.push_back(CachedCanvasFrame {
            id,
            bytes,
            notice: draw.clone(),
        });
        Some(())
    }
}

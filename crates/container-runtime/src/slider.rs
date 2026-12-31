//! A slider is controlled by its rendered value. Only the captured native
//! contact owns the drag; the page may publish a new layout between samples.
use super::*;

pub(super) struct SliderAction {
    scene: u64,
    page: Option<PageId>,
    kind: &'static str,
    value: f64,
}

impl Session {
    /// Called with either a paint hit or the current path of a validated
    /// contact. Explicit protocol routes never arm a slider.
    pub(super) fn slider_action(
        &self,
        path: &[&RenderNode],
        kind: &'static str,
        point: (f32, f32),
    ) -> Option<SliderAction> {
        let node = *path.last()?;
        let slider = node.slider()?;
        if slider.disabled || node.bounds.width <= 0.0 || node.bounds.height <= 0.0 {
            return None;
        }
        let x = self.pointer_inverse(path)?.apply(point).0;
        let local_x = x - node.bounds.x;
        if !local_x.is_finite() {
            return None;
        }
        Some(SliderAction {
            scene: self.skia_input_scene_revision()?,
            page: self.app_service.pages().current().map(|page| page.id),
            kind,
            value: slider.value_at(local_x),
        })
    }

    /// Hosts supply pointer facts, never a slider value or a change route.
    /// Other controls retain their existing explicit-event protocol.
    pub(super) fn is_host_slider_notification(&self, value: &Value) -> bool {
        if !matches!(value.get("type").and_then(Value::as_str), Some("changing" | "change")) {
            return false;
        }
        let Some(frame) = self.skia_backend.renderer.last_frame() else {
            return false;
        };
        let slider = |id: &str| {
            find_render_node(&frame.root, id).is_some_and(|node| node.tag.as_deref() == Some("slider"))
        };
        value.get("target").and_then(Value::as_str).is_some_and(slider)
            || value.get("path").and_then(Value::as_array).is_some_and(|path| {
                path.iter().filter_map(Value::as_str).any(slider)
            })
    }
}

impl SliderAction {
    pub(super) fn notification(
        self,
        session: &Session,
        event: &EventInput,
        result: Option<&Value>,
    ) -> Option<Value> {
        // Recheck after the original tap/touch handler, before entering JS a
        // second time. Do not inherit host detail, handler or page hints.
        if scrolling::default_prevented(result)
            || !session.is_current_frame_presented()
            || session.skia_input_scene_revision() != Some(self.scene)
            || session.app_service.pages().current().map(|page| page.id) != self.page
        {
            return None;
        }
        Some(json!({
            "type": self.kind,
            "target": event.target,
            "path": event.path,
            "pageId": self.page.map(|page| page.0),
            "detail": {"value": self.value},
            "bubbles": false
        }))
    }
}

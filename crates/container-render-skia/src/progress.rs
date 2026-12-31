//! 普通小程序的进度轨道与前景属于同一节点，跟随页面变换、裁切和透明度。
use super::{Rect, RenderNode};

fn number(node: &RenderNode, name: &str, default: f32) -> f32 {
    node.attributes
        .get(name)
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(default)
}

impl RenderNode {
    /// 以逻辑像素返回进度条固有高度；显式 WXSS 高度由布局层优先处理。
    pub fn progress_stroke(&self) -> Option<f32> {
        (self.tag.as_deref() == Some("progress"))
            .then(|| number(self, "stroke-width", 6.0).max(0.0))
    }
}

pub(super) fn paint(node: &RenderNode, mut fill: impl FnMut(Rect, f32, [u8; 4])) {
    let Some(stroke) = node.progress_stroke() else {
        return;
    };
    let content = node.style.unwrap_or_default().content_box(node.bounds);
    let height = content.height.min(stroke);
    if content.width <= 0.0 || height <= 0.0 {
        return;
    }
    let track = Rect {
        y: content.y + (content.height - height) * 0.5,
        height,
        ..content
    };
    let color = |key: &str| {
        node.attributes
            .get(key)
            .and_then(|value| container_ir::parse_wxss_color(value))
    };
    let radius = number(node, "border-radius", 0.0).clamp(0.0, height * 0.5);
    let fraction = number(node, "percent", 0.0).clamp(0.0, 100.0) / 100.0;
    let active = (fraction > 0.0).then(|| {
        color("active-color")
            .or_else(|| color("activeColor"))
            .or_else(|| color("color"))
            .unwrap_or([9, 187, 7, 255])
    });
    // 完全覆盖时只绘一次，避免圆角抗锯齿边缘叠出浅色底边。
    if fraction < 1.0 || active.is_some_and(|rgba| rgba[3] < 255) {
        let background = color("background-color")
            .or_else(|| color("backgroundColor"))
            .unwrap_or([235, 235, 235, 255]);
        fill(track, radius.min(track.width * 0.5), background);
    }
    if let Some(active) = active {
        let width = track.width * fraction;
        fill(Rect { width, ..track }, radius.min(width * 0.5), active);
    }
}

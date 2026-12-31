//! Ordinary WXML sliders use the committed node for both paint and input.
use super::{Rect, RenderNode};

#[derive(Debug, Clone, Copy)]
pub struct Slider {
    pub disabled: bool,
    /// Intrinsic diameter in logical pixels, before the author sizes the box.
    pub block_size: f32,
    min: f64,
    max: f64,
    step: f64,
    value: f64,
    radius: f32,
    travel: f32,
}

impl RenderNode {
    pub fn slider(&self) -> Option<Slider> {
        if self.tag.as_deref() != Some("slider") {
            return None;
        }
        let number = |name: &str, default: f64| {
            self.attributes
                .get(name)
                .and_then(|value| value.trim().parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .unwrap_or(default)
        };
        let min = number("min", 0.0);
        let max = number("max", 100.0).max(min);
        let max = if (max - min).is_finite() { max } else { min };
        let step = number("step", 1.0);
        let block_size = number("block-size", 28.0).clamp(12.0, 28.0) as f32;
        let diameter = block_size.min(self.bounds.width).min(self.bounds.height);
        Some(Slider {
            disabled: self
                .attributes
                .get("disabled")
                .is_some_and(|value| !matches!(value.as_str(), "false" | "0")),
            block_size,
            min,
            max,
            step: if step > 0.0 { step } else { 1.0 },
            value: number("value", 0.0).clamp(min, max),
            radius: diameter * 0.5,
            // WeChat places the thumb center at each end of the full track.
            travel: if self.bounds.width > diameter { self.bounds.width } else { 0.0 },
        })
    }
}

impl Slider {
    fn snap(&self, value: f64) -> f64 {
        if value <= self.min || value >= self.max {
            return value.clamp(self.min, self.max);
        }
        let ticks = ((value - self.min) / self.step).round();
        if !ticks.is_finite() {
            return value;
        }
        (self.min + ticks * self.step).clamp(self.min, self.max)
    }

    /// `local_x` starts at the node's left edge after undoing world transforms.
    pub fn value_at(&self, local_x: f32) -> f64 {
        if self.travel <= 0.0 || !local_x.is_finite() {
            return self.snap(self.value);
        }
        let fraction = f64::from(local_x) / f64::from(self.travel);
        if fraction <= 0.0 {
            return self.min;
        }
        if fraction >= 1.0 {
            return self.max;
        }
        self.snap(self.min + fraction * (self.max - self.min))
    }

    pub(crate) fn thumb_contains(&self, x: f32, y: f32) -> bool {
        let dx = x - self.thumb_offset();
        dx * dx + y * y <= self.radius * self.radius
    }

    fn thumb_offset(&self) -> f32 {
        if self.travel == 0.0 {
            return self.radius;
        }
        if self.max == self.min {
            return 0.0;
        }
        let fraction = (self.snap(self.value) - self.min) / (self.max - self.min);
        self.travel * fraction as f32
    }
}

/// Emit local rounded rectangles inside the existing content phase. No child
/// nodes, extra opacity layers or independently hit-testable parts are needed.
pub(super) fn paint(node: &RenderNode, mut fill: impl FnMut(Rect, f32, [u8; 4])) {
    let Some(slider) = node.slider() else { return };
    let radius = slider.radius;
    if radius <= 0.0 {
        return;
    }
    let color = |name: &str| {
        node.attributes
            .get(name)
            .and_then(|value| container_ir::parse_wxss_color(value))
    };
    let (active, background, block) = if slider.disabled {
        ([178, 178, 178, 255], [233, 233, 233, 255], None)
    } else {
        (
            color("active-color").unwrap_or([26, 173, 25, 255]),
            color("background-color").unwrap_or([233, 233, 233, 255]),
            color("block-color"),
        )
    };
    let start = node.bounds.x;
    let middle = node.bounds.y + node.bounds.height * 0.5;
    let offset = slider.thumb_offset();
    let center = start + offset;
    let half = radius.min(1.0);
    for (x, width, color) in [
        (start, offset, active),
        (center, slider.travel - offset, background),
    ] {
        if width > 0.0 {
            fill(
                Rect {
                    x,
                    y: middle - half,
                    width,
                    height: half * 2.0,
                },
                half,
                color,
            );
        }
    }
    let mut disc = |r: f32, color| {
        fill(
            Rect {
                x: center - r,
                y: middle - r,
                width: r * 2.0,
                height: r * 2.0,
            },
            r,
            color,
        );
    };
    if let Some(block) = block {
        disc(radius, block);
    } else {
        // Keep the default light thumb visible against a white page.
        disc(radius, [215, 215, 215, 255]);
        if radius > 1.0 {
            let shade = if slider.disabled { 240 } else { 255 };
            disc(radius - 1.0, [shade, shade, shade, 255]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node() -> RenderNode {
        let mut node = RenderNode::new(
            "scale",
            Rect {
                x: 70.0,
                y: 10.0,
                width: 118.0,
                height: 28.0,
            },
        );
        node.tag = Some("slider".into());
        for (name, value) in [
            ("block-size", "18"),
            ("min", "-3"),
            ("max", "7"),
            ("step", "2.5"),
            ("value", "4"),
        ] {
            node.attributes.insert(name.into(), value.into());
        }
        node
    }

    #[test]
    fn slider_snaps_across_the_full_track_with_the_thumb_centered_at_the_value() {
        let slider = node().slider().unwrap();
        assert_eq!(slider.value_at(-50.0), -3.0);
        assert_eq!(slider.value_at(14.0), -3.0);
        assert_eq!(slider.value_at(15.0), -0.5);
        assert_eq!(slider.value_at(59.0), 2.0);
        assert_eq!(slider.value_at(109.0), 7.0);
        assert_eq!(slider.value_at(200.0), 7.0);
        assert_eq!(slider.thumb_offset(), 88.5);
        assert_eq!(slider.value_at(84.0), 4.5);
    }
    #[test]
    fn slider_disabled_and_collapsed_ranges_keep_the_committed_value_bounded() {
        let mut node = node();
        node.attributes.insert("disabled".into(), String::new());
        node.bounds.width = 10.0;
        let slider = node.slider().unwrap();
        assert!(slider.disabled);
        assert_eq!(slider.value_at(8.0), 4.5);
        node.attributes.insert("disabled".into(), "false".into());
        node.attributes.insert("max".into(), "-3".into());
        node.bounds.width = 118.0;
        let slider = node.slider().unwrap();
        assert!(!slider.disabled);
        assert_eq!(slider.value_at(90.0), -3.0);
        assert_eq!(slider.thumb_offset(), 0.0);
        node.tag = Some("view".into());
        assert!(node.slider().is_none());
    }
}

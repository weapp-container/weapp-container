use super::{Target, Vertex, MAX_VARYINGS};

fn edge(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

fn fixed(value: f64) -> f64 {
    // Math.round 在负半整数处也向正无穷取整。
    let scaled = value * 256.0;
    let lower = scaled.floor();
    if scaled - lower >= 0.5 {
        lower + 1.0
    } else {
        lower
    }
}

fn inclusive([x, y]: [f64; 2], [u, v]: [f64; 2], ccw: bool) -> bool {
    (if v == y { u > x } else { v < y }) == ccw
}

fn write_pixel(target: &Target, dst: &mut [u8; 4], color: [f64; 4]) -> Option<()> {
    if color.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let keep = if target.over {
        1.0 - color[3].clamp(0.0, 1.0)
    } else {
        0.0
    };
    for (i, byte) in dst.iter_mut().enumerate() {
        if target.mask & (1 << i) == 0 {
            continue;
        }
        let mut value = color[i].clamp(0.0, 1.0);
        if keep != 0.0 {
            value = (value + f64::from(*byte) / 255.0 * keep).min(1.0);
        }
        *byte = (value * 255.0).round() as u8;
    }
    Some(())
}

pub(super) fn render(
    target: &Target,
    vertices: &[Vertex],
    pixels: &mut [u8],
    mut budget: usize,
    mut shade: impl FnMut(&[[f64; 4]]) -> Option<[f64; 4]>,
) -> Option<usize> {
    let (pixels, _) = pixels.as_chunks_mut::<4>();
    let mut scratch = [[0.0; 4]; MAX_VARYINGS];
    let mut shaded = 0;
    let [left, bottom, right, top] = target.rect;
    let stride = right - left;
    for [v0, v1, v2] in vertices.as_chunks::<3>().0 {
        let area = edge(v0.xy, v1.xy, v2.xy);
        if !area.is_finite() {
            return None;
        }
        if area.abs() <= 1e-8 {
            continue;
        }
        // 只量化覆盖判定，绕序也由量化后的面积决定。
        let [a, b, c] = [v0.xy, v1.xy, v2.xy].map(|xy| xy.map(fixed));
        let coverage_area = edge(a, b, c);
        if !coverage_area.is_finite() {
            return None;
        }
        if coverage_area == 0.0 {
            continue;
        }
        let bounds = |axis: usize, start: usize, end: usize| {
            let (u, v, w) = (v0.xy[axis], v1.xy[axis], v2.xy[axis]);
            (
                start.max(u.min(v).min(w).floor() as usize),
                end.min(u.max(v).max(w).ceil() as usize),
            )
        };
        let (x0, x1) = bounds(0, left, right);
        let (y0, y1) = bounds(1, bottom, top);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        // 遍历前扣除整个包围盒，包括未被三角形覆盖的候选像素。
        budget = budget.checked_sub((x1 - x0).checked_mul(y1 - y0)?)?;
        let ccw = coverage_area > 0.0;
        let edge0 = inclusive(b, c, ccw);
        let edge1 = inclusive(c, a, ccw);
        let edge2 = inclusive(a, b, ccw);
        let inside = |e: f64, owns| if e == 0.0 { owns } else { (e > 0.0) == ccw };
        let varyings = &mut scratch[..v0.varyings.len()];
        for y in y0..y1 {
            let row = (y - bottom) * stride;
            for x in x0..x1 {
                let p = [x as f64 + 0.5, y as f64 + 0.5];
                let q = p.map(|n| n * 256.0);
                if !inside(edge(b, c, q), edge0)
                    || !inside(edge(c, a, q), edge1)
                    || !inside(edge(a, b, q), edge2)
                {
                    continue;
                }
                // 与 JS 保持相同的除法和求和顺序，避免采样坐标跨过纹素边界。
                let w0 = edge(v1.xy, v2.xy, p) / area * v0.inv_w;
                let w1 = edge(v2.xy, v0.xy, p) / area * v1.inv_w;
                let w2 = edge(v0.xy, v1.xy, p) / area * v2.inv_w;
                let sum = w0 + w1 + w2;
                if sum == 0.0 {
                    continue;
                }
                if !sum.is_finite() {
                    return None;
                }
                for (i, out) in varyings.iter_mut().enumerate() {
                    let (a, b, c) = (&v0.varyings[i], &v1.varyings[i], &v2.varyings[i]);
                    *out = std::array::from_fn(|k| (w0 * a[k] + w1 * b[k] + w2 * c[k]) / sum);
                    if out.iter().any(|v| !v.is_finite()) {
                        return None;
                    }
                }
                write_pixel(target, &mut pixels[row + (x - left)], shade(varyings)?)?;
                shaded += 1;
            }
        }
    }
    Some(shaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIXEL: Target = Target {
        rect: [0, 0, 1, 1],
        mask: 15,
        over: false,
    };

    fn vertex(xy: [f64; 2]) -> Vertex {
        Vertex {
            xy,
            inv_w: 1.0,
            varyings: Vec::new(),
        }
    }

    #[test]
    fn clipped_shared_edge_belongs_to_one_face_in_either_winding() {
        let target = Target {
            rect: [1, 1, 3, 4],
            ..PIXEL
        };
        let start = [0.0, -1.0 / 512.0];
        let end = [4.0, 4.0 - 1.0 / 1024.0];
        let lower = [start, [4.0, 0.0], end].map(vertex);
        let upper = [start, [0.0, 4.0], end].map(vertex);
        let mut pixels = [0; 24];
        assert_eq!(
            render(&target, &lower, &mut pixels, 6, |_| Some([
                1.0, 0.0, 0.0, 1.0
            ])),
            Some(3)
        );
        assert_eq!(
            render(&target, &upper, &mut pixels, 6, |_| Some([
                0.0, 1.0, 0.0, 1.0
            ])),
            Some(3)
        );
        let (r, g) = ([255, 0, 0, 255], [0, 255, 0, 255]);
        assert_eq!(pixels.as_chunks::<4>().0, [r, r, g, r, g, g]);
    }

    #[test]
    fn quantization_can_reverse_the_coverage_winding() {
        let lo = 0.5 - 0.45 / 256.0;
        let mid = 0.5 + 0.45 / 256.0;
        let hi = 0.5 + 0.55 / 256.0;
        let tri = [[mid, mid], [hi, lo], [lo, hi]].map(vertex);
        let mut pixel = [0; 4];
        assert_eq!(
            render(&PIXEL, &tri, &mut pixel, 1, |_| Some([1.0; 4])),
            Some(1)
        );
        assert_eq!(pixel, [255; 4]);
    }

    #[test]
    fn perspective_uses_unrounded_positions() {
        let dx = 1.0 / 1024.0;
        let mut tri = [[-dx, 0.0], [2.0 - dx, 0.0], [-dx, 2.0]].map(vertex);
        for (i, v) in tri.iter_mut().enumerate() {
            v.inv_w = [1.0, 2.0, 4.0][i];
            let mut color = [0.0, 0.0, 0.0, 1.0];
            color[i] = 1.0;
            v.varyings.push(color);
        }
        let mut pixel = [0; 4];
        assert_eq!(render(&PIXEL, &tri, &mut pixel, 1, |v| Some(v[0])), Some(1));
        assert_eq!(pixel, [64, 64, 127, 255]);
    }

    #[test]
    fn horizontal_edge_is_inclusive_but_zero_weight_is_skipped() {
        let y = 0.5 + 1.0 / 1024.0;
        let mut tri = [[0.0, y], [1.0, y], [0.0, y + 1.0]].map(vertex);
        let mut pixel = [0; 4];
        assert_eq!(
            render(&PIXEL, &tri, &mut pixel, 1, |_| Some([0.5; 4])),
            Some(1)
        );
        tri[2].inv_w = 1025.0;
        assert_eq!(render(&PIXEL, &tri, &mut pixel, 1, |_| None), Some(0));
        assert_eq!(pixel, [128; 4]);
    }

    #[test]
    fn source_over_clamps_before_blending_and_respects_mask() {
        let target = Target {
            over: true,
            mask: 0b1101,
            ..PIXEL
        };
        let tri = [[0.0, 0.0], [2.0, 0.0], [0.0, 2.0]].map(vertex);
        let mut pixel = [192, 42, 128, 0];
        assert_eq!(
            render(&target, &tri, &mut pixel, 1, |_| Some([
                0.75, 1.0, -1.0, 0.5
            ])),
            Some(1)
        );
        assert_eq!(pixel, [255, 42, 64, 128]);
    }

    #[test]
    fn budget_counts_all_candidate_pixels_before_entering_each_box() {
        let target = Target {
            rect: [0, 0, 2, 2],
            ..PIXEL
        };
        let tri = [[0.0, 0.0], [2.0, 0.0], [0.0, 2.0]];
        let faces = [tri.map(vertex), tri.map(vertex)];
        let vertices = faces.as_flattened();
        let mut pixels = [0; 16];
        let mut calls = 0;
        assert_eq!(
            render(&target, vertices, &mut pixels, 7, |_| {
                calls += 1;
                Some([1.0; 4])
            }),
            None
        );
        assert!(calls <= 1);
        assert_eq!(
            render(&target, vertices, &mut pixels, 8, |_| Some([1.0; 4])),
            Some(2)
        );
    }

    #[test]
    fn degenerate_faces_spend_no_budget_and_failures_propagate() {
        let t = 0.5 + 1.0 / 512.0;
        let tiny = [[t, t], [t - 1e-6, t], [t, t - 1e-6]].map(vertex);
        let flat = [[0.0, 0.0], [0.001, 0.0], [0.0, 1.0]].map(vertex);
        let tri = [[0.0, 0.0], [2.0, 0.0], [0.0, 2.0]].map(vertex);
        let mut pixel = [0; 4];
        assert_eq!(render(&PIXEL, &tiny, &mut pixel, 0, |_| None), Some(0));
        assert_eq!(render(&PIXEL, &flat, &mut pixel, 0, |_| None), Some(0));
        assert_eq!(render(&PIXEL, &tri, &mut pixel, 1, |_| None), None);
        assert_eq!(
            render(&PIXEL, &tri, &mut pixel, 1, |_| Some([f64::NAN; 4])),
            None
        );
    }
}

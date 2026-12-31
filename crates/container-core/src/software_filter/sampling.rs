const CLAMP_TO_EDGE: u32 = 33071;
const REPEAT: u32 = 10497;
const MIRRORED_REPEAT: u32 = 33648;

pub(super) struct Texture<'a> {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) wrap_s: u32,
    pub(super) wrap_t: u32,
    pub(super) linear: bool,
    pub(super) pixels: &'a [u8],
}

impl Texture<'_> {
    pub(super) fn sample(&self, u: f64, v: f64) -> Option<[f64; 4]> {
        let rgba = if self.linear {
            let (left, right, fx) = linear_axis(u, self.width, self.wrap_s)?;
            let (bottom, top, fy) = linear_axis(v, self.height, self.wrap_t)?;
            // 只在精确对齐时省略该轴插值；环绕后索引相同也要保留 JS 的舍入顺序。
            let row = |y| {
                let a = self.texel(left, y);
                if fx == 0.0 {
                    a
                } else {
                    mix(a, self.texel(right, y), fx)
                }
            };
            let a = row(bottom);
            if fy == 0.0 {
                a
            } else {
                mix(a, row(top), fy)
            }
        } else {
            if !u.is_finite() || !v.is_finite() {
                return None;
            }
            self.texel(
                nearest(u, self.width, self.wrap_s),
                nearest(v, self.height, self.wrap_t),
            )
        };
        Some(rgba.map(|c| c / 255.0))
    }

    fn texel(&self, x: usize, y: usize) -> [f64; 4] {
        self.pixels.as_chunks::<4>().0[y * self.width + x].map(f64::from)
    }
}

fn mix(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    std::array::from_fn(|i| a[i] * (1.0 - t) + b[i] * t)
}

// 最近点先环绕归一化坐标，再取整，不能对取整后的索引做镜像。
fn nearest(norm: f64, size: usize, mode: u32) -> usize {
    let w = if (0.0..1.0).contains(&norm) {
        norm
    } else if mode == CLAMP_TO_EDGE {
        return if norm < 0.0 { 0 } else { size - 1 };
    } else if mode == MIRRORED_REPEAT {
        let w = norm.rem_euclid(2.0);
        w.min(2.0 - w)
    } else {
        norm.rem_euclid(1.0)
    };
    let index = (w * size as f64) as usize;
    // 极小的负数取余再加一可能舍入到 1。
    if mode == REPEAT && index >= size {
        0
    } else {
        index.min(size - 1)
    }
}

// 线性采样先平移到纹素中心，再分别环绕相邻索引。
fn linear_axis(norm: f64, size: usize, mode: u32) -> Option<(usize, usize, f64)> {
    let p = norm * size as f64 - 0.5;
    if !p.is_finite() {
        return None;
    }
    let base = p.floor();
    let t = p - base;
    let first = wrap_index(base, size, mode);
    let next = if t == 0.0 {
        first
    } else {
        wrap_index(base + 1.0, size, mode)
    };
    Some((first, next, t))
}

fn wrap_index(index: f64, size: usize, mode: u32) -> usize {
    if index >= 0.0 && index < size as f64 {
        return index as usize;
    }
    if mode == CLAMP_TO_EDGE {
        return if index < 0.0 { 0 } else { size - 1 };
    }
    if mode == MIRRORED_REPEAT {
        let period = size * 2;
        let i = index.rem_euclid(period as f64) as usize;
        return i.min(period - 1 - i);
    }
    index.rem_euclid(size as f64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: Texture<'static> = Texture {
        width: 3,
        height: 2,
        wrap_s: CLAMP_TO_EDGE,
        wrap_t: CLAMP_TO_EDGE,
        linear: false,
        pixels: &[
            7, 0, 0, 0, 0, 155, 0, 0, 0, 0, 255, 0, 0, 0, 0, 95, 0, 0, 51, 0, 1, 2, 3, 4,
        ],
    };

    fn rgba(bytes: [f64; 4]) -> Option<[f64; 4]> {
        Some(bytes.map(|c| c / 255.0))
    }

    #[test]
    fn nearest_wraps_before_selecting_the_texel() {
        assert_eq!(IMAGE.sample(-0.2, 0.0), rgba([7.0, 0.0, 0.0, 0.0]));
        assert_eq!(IMAGE.sample(1.0, 2.0), rgba([1.0, 2.0, 3.0, 4.0]));
        let image = Texture {
            wrap_s: REPEAT,
            wrap_t: MIRRORED_REPEAT,
            ..IMAGE
        };
        assert_eq!(image.sample(-0.125, -0.5), rgba([1.0, 2.0, 3.0, 4.0]));
        assert_eq!(image.sample(1.0, 1.0), rgba([0.0, 0.0, 0.0, 95.0]));
        assert_eq!(image.sample(-1e-20, 2.0), rgba([7.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn linear_keeps_center_single_axis_and_four_tap_weights() {
        let image = Texture {
            linear: true,
            ..IMAGE
        };
        assert_eq!(image.sample(0.5, 0.25), rgba([0.0, 155.0, 0.0, 0.0]));
        assert_eq!(image.sample(1.0 / 3.0, 0.25), rgba([3.5, 77.5, 0.0, 0.0]));
        assert_eq!(image.sample(0.5, 0.5), rgba([0.0, 77.5, 25.5, 0.0]));
        assert_eq!(
            image.sample(0.25, 0.625),
            rgba([1.3125, 9.6875, 9.5625, 53.4375])
        );
        assert!(image.sample(0.5 + f64::EPSILON, 0.25).unwrap()[2] > 0.0);
    }

    #[test]
    fn single_column_wraps_each_linear_tap_at_the_seam() {
        let mut image = Texture {
            width: 1,
            height: 3,
            wrap_s: MIRRORED_REPEAT,
            wrap_t: REPEAT,
            linear: false,
            pixels: &[255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 255, 0],
        };
        assert_eq!(image.sample(-1.25, -0.125), Some([0.0, 0.0, 1.0, 0.0]));
        image.linear = true;
        assert_eq!(image.sample(-1.25, 0.0), Some([0.5, 0.0, 0.5, 0.0]));
        image.wrap_t = MIRRORED_REPEAT;
        assert_eq!(image.sample(0.5, -1.0 / 3.0), Some([0.5, 0.5, 0.0, 0.0]));
        image.wrap_t = CLAMP_TO_EDGE;
        assert_eq!(image.sample(0.5, -1.0 / 3.0), Some([1.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn declines_nonfinite_coordinates_and_overflowed_texel_positions() {
        for linear in [false, true] {
            let image = Texture { linear, ..IMAGE };
            for coord in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                assert_eq!(image.sample(coord, 0.5), None);
                assert_eq!(image.sample(0.5, coord), None);
            }
        }
        let image = Texture {
            linear: true,
            ..IMAGE
        };
        assert_eq!(image.sample(f64::MAX, 0.5), None);
    }
}

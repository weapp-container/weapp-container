//! 软件 WebGL 的受限纹理绘制。命令只描述当前 draw，不存储来宾地址或跨帧状态。
//! 解码、取样或工作量校验失败时丢弃整个结果，JS 从原始目标继续执行。

mod raster;
mod sampling;

use sampling::Texture;

const MAX_VARYINGS: usize = 8;
const MAX_REGISTERS: usize = 256;
const MAX_TEXELS: usize = 1_048_576;
const MAX_WORK: usize = 64 * 1024 * 1024;
const MAX_VERTICES: usize = 1536;
const MAX_TAPE: usize = 256 * 1024;
type Value = [f64; 4];

struct Target {
    rect: [usize; 4],
    mask: u8,
    over: bool,
}
struct Vertex {
    xy: [f64; 2],
    inv_w: f64,
    varyings: Vec<Value>,
}

/// 只在显式开启且包含原生桥的本地运行时安装，不依赖 GPU 开关。
pub fn enabled() -> bool {
    std::env::var_os("WEAPP_CONTAINER_WEBGL_CPU_FILTERS").as_deref()
        == Some(std::ffi::OsStr::new("1"))
}

// 与 webgl-filter.ts 共用小端 f64 字流。寄存器用单赋值编号，宽度仅在解码时推断。
struct Words<'a>(&'a [u8]);
impl Words<'_> {
    fn number(&mut self) -> Option<f64> {
        let (n, rest) = self.0.split_at_checked(8)?;
        self.0 = rest;
        let value = f64::from_le_bytes(n.try_into().ok()?);
        value.is_finite().then_some(value)
    }
    fn index(&mut self, max: usize) -> Option<usize> {
        let n = self.number()?;
        (n >= 0. && n <= max as f64 && n.fract() == 0.).then_some(n as usize)
    }
    fn width(&mut self) -> Option<usize> {
        self.index(4).filter(|&n| n != 0)
    }
    fn data(&mut self, width: usize) -> Option<Value> {
        let mut value = [0.; 4];
        for item in &mut value[..width] {
            *item = self.number()?;
        }
        Some(value)
    }
    fn wrap(&mut self) -> Option<u32> {
        let mode = self.index(33648)? as u32;
        matches!(mode, 10497 | 33071 | 33648).then_some(mode)
    }
    fn channel(&mut self, widths: &[usize]) -> Option<(usize, usize)> {
        let reg = self.index(widths.len().checked_sub(1)?)?;
        Some((reg, self.index(widths[reg] - 1)?))
    }
    fn register(&mut self, widths: &[usize], width: usize) -> Option<usize> {
        let index = self.index(widths.len().checked_sub(1)?)?;
        (widths[index] == width).then_some(index)
    }
}

#[derive(Clone, Copy)]
enum Op {
    Gather([(usize, usize); 4]),
    Neg(usize),
    Math(u8, usize, usize, usize),
    Compare(u8, (usize, usize), (usize, usize)),
    Logic(u8, usize, usize),
    Select(usize, usize, usize),
    Sample {
        source: usize,
        uv: usize,
        guard: Guard,
        border: usize,
    },
}
#[derive(Clone, Copy)]
enum Guard {
    Always,
    Test(usize),
    Rect { bounds: Value, offset: [f64; 2] },
}
struct Step {
    out: usize,
    width: usize,
    op: Op,
}
struct Plan {
    registers: Vec<Value>,
    steps: Vec<Step>,
    color: usize,
    cost: usize,
}
impl Step {
    fn inputs(&self, mut read: impl FnMut(usize)) {
        match self.op {
            Op::Gather(parts) => {
                for &(reg, _) in &parts[..self.width] {
                    read(reg)
                }
            }
            Op::Neg(a) => read(a),
            Op::Math(kind, a, b, c) => {
                read(a);
                read(b);
                if kind >= 10 {
                    read(c);
                }
            }
            Op::Compare(_, (a, _), (b, _)) | Op::Logic(18 | 19, a, b) => {
                read(a);
                read(b);
            }
            Op::Logic(_, a, _) => read(a),
            Op::Select(c, a, b) => {
                read(c);
                read(a);
                read(b);
            }
            Op::Sample {
                uv, guard, border, ..
            } => {
                read(uv);
                if let Guard::Test(id) = guard {
                    read(id);
                }
                if border != 0 {
                    read(border - 1);
                }
            }
        }
    }
}

// 每次最多访问 16 个谓词节点。解码后的操作数只能引用更早的寄存器，
// 因而没有循环。只有采样独占的子树才能删除，共享的比较仍由原路径执行。
const MAX_PREDICATES: usize = 16;
struct Rectangle {
    bounds: Value,
    uv_reads: u16,
    consumed: [usize; MAX_PREDICATES],
    len: usize,
}

struct Definitions<'a> {
    writers: [Option<usize>; MAX_REGISTERS],
    uses: [u16; MAX_REGISTERS],
    values: &'a [Value],
    varying_count: usize,
}

impl Definitions<'_> {
    fn constant_offset(
        &self,
        steps: &[Step],
        uv: usize,
        uv_reads: u16,
    ) -> Option<(usize, [f64; 2])> {
        // 条件比较之外只允许采样本身读取一次。
        if self.uses[uv] != uv_reads + 1 {
            return None;
        }
        let Op::Math(kind @ (3 | 4), base, delta, _) = steps[self.writers[uv]?].op else {
            return None;
        };
        if delta < self.varying_count || self.writers[delta].is_some() {
            return None;
        }
        let [u, v, _, _] = self.values[delta];
        Some((base, if kind == 4 { [-u, -v] } else { [u, v] }))
    }

    fn rectangle(&self, steps: &[Step], root: usize, uv: usize) -> Option<Rectangle> {
        let mut rect = Rectangle {
            bounds: [
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::INFINITY,
            ],
            uv_reads: 0,
            consumed: [0; MAX_PREDICATES],
            len: 0,
        };
        let mut pending = [(root, true); MAX_PREDICATES];
        let mut len = 1;
        while len > 0 {
            len -= 1;
            let (reg, positive) = pending[len];
            if self.uses[reg] != 1 {
                return None;
            }
            *rect.consumed.get_mut(rect.len)? = reg;
            rect.len += 1;
            match steps[self.writers[reg]?].op {
                Op::Logic(20, a, _) => {
                    pending[len] = (a, !positive);
                    len += 1;
                }
                // 合取的闭区间或它的德摩根等价形式，拒绝开区间和非矩形并集。
                Op::Logic(code, a, b) if matches!((code, positive), (18, true) | (19, false)) => {
                    pending[len] = (a, positive);
                    *pending.get_mut(len + 1)? = (b, positive);
                    len += 2;
                }
                Op::Compare(code, a, b) => {
                    let (axis, (id, channel), reverse) = if a.0 == uv {
                        (a.1, b, false)
                    } else if b.0 == uv {
                        (b.1, a, true)
                    } else {
                        return None;
                    };
                    // 没有写指令的寄存器还包括插值输入；两者必须区分。
                    if id < self.varying_count || self.writers[id].is_some() {
                        return None;
                    }
                    rect.uv_reads += 1;
                    let limit = self.values[id][channel];
                    let lower = match (code, positive) {
                        (12, false) | (15, true) => true,  // !(uv < k) 或 uv >= k
                        (13, false) | (14, true) => false, // !(uv > k) 或 uv <= k
                        _ => return None,
                    } ^ reverse;
                    if lower {
                        rect.bounds[axis] = rect.bounds[axis].max(limit);
                    } else {
                        rect.bounds[axis + 2] = rect.bounds[axis + 2].min(limit);
                    }
                }
                _ => return None,
            }
        }
        (rect.len >= 3).then_some(rect)
    }
}

fn fold_bounds(steps: &mut Vec<Step>, values: &[Value], varying_count: usize, color: usize) {
    if !steps.iter().any(|s| {
        matches!(
            s.op,
            Op::Sample {
                guard: Guard::Test(_),
                ..
            }
        )
    }) {
        return;
    }
    let mut defs = Definitions {
        writers: [None; MAX_REGISTERS],
        uses: [0; MAX_REGISTERS],
        values,
        varying_count,
    };
    defs.uses[color] = 1;
    for (idx, step) in steps.iter().enumerate() {
        defs.writers[step.out] = Some(idx);
        step.inputs(|reg| defs.uses[reg] += 1);
    }
    let mut removed = [false; MAX_REGISTERS];
    for i in 0..steps.len() {
        let Op::Sample {
            uv,
            guard: Guard::Test(root),
            source,
            border,
        } = steps[i].op
        else {
            continue;
        };
        if let Some(rect) = defs.rectangle(steps, root, uv) {
            for &reg in &rect.consumed[..rect.len] {
                removed[reg] = true;
            }
            // 常量偏移只有在保护条件和该采样独占时才能合入取样。
            let (input, offset) = if let Some(pair) = defs.constant_offset(steps, uv, rect.uv_reads)
            {
                removed[uv] = true;
                pair
            } else {
                (uv, [0.; 2])
            };
            steps[i].op = Op::Sample {
                source,
                uv: input,
                guard: Guard::Rect {
                    bounds: rect.bounds,
                    offset,
                },
                border,
            };
        }
    }
    steps.retain(|step| !removed[step.out]);
}

impl Plan {
    fn decode(words: &mut Words<'_>, mut widths: Vec<usize>, texture_count: usize) -> Option<Self> {
        let varying_count = widths.len();
        let count = words.index(MAX_REGISTERS - widths.len())?;
        widths.reserve(count);
        let mut registers = vec![[0.; 4]; widths.len() + count];
        let mut steps = Vec::with_capacity(count);
        let mut cost = 8 + widths.len() * 2;
        for _ in 0..count {
            let kind = words.index(22)? as u8;
            let out = widths.len();
            if kind == 0 {
                let width = words.width()?;
                registers[out] = words.data(width)?;
                widths.push(width);
                continue;
            }
            let last = out.checked_sub(1)?;
            let (width, op) = match kind {
                1 => {
                    let n = words.width()?;
                    let mut inputs = [(0, 0); 4];
                    for r in &mut inputs[..n] {
                        *r = words.channel(&widths)?;
                    }
                    (n, Op::Gather(inputs))
                }
                2 => {
                    let a = words.index(last)?;
                    (widths[a], Op::Neg(a))
                }
                3..=11 => {
                    let a = words.index(last)?;
                    let b = words.index(last)?;
                    let c = if kind >= 10 { words.index(last)? } else { a };
                    let (l, r, k) = (widths[a], widths[b], widths[c]);
                    let n = l.max(r).max(k);
                    if [l, r, k].iter().any(|&w| w != 1 && w != n) || (kind == 9 && l != r) {
                        return None;
                    }
                    (if kind == 9 { 1 } else { n }, Op::Math(kind, a, b, c))
                }
                12..=17 => (
                    1,
                    Op::Compare(kind, words.channel(&widths)?, words.channel(&widths)?),
                ),
                18..=20 => {
                    let a = words.register(&widths, 1)?;
                    let b = if kind == 20 {
                        a
                    } else {
                        words.register(&widths, 1)?
                    };
                    (1, Op::Logic(kind, a, b))
                }
                22 => {
                    let condition = words.register(&widths, 1)?;
                    let yes = words.index(last)?;
                    let no = words.register(&widths, widths[yes])?;
                    (widths[yes], Op::Select(condition, yes, no))
                }
                21 => {
                    let source = words.index(texture_count.checked_sub(1)?)?;
                    let uv = words.register(&widths, 2)?;
                    // 掩码和边界色编号加一，零分别表示无条件取样及透明色。
                    let guard = words.index(out)?;
                    let border = words.index(out)?;
                    if guard != 0 && widths[guard - 1] != 1
                        || border != 0 && widths[border - 1] != 4
                    {
                        return None;
                    }
                    cost += 12;
                    (
                        4,
                        Op::Sample {
                            source,
                            uv,
                            guard: guard.checked_sub(1).map_or(Guard::Always, Guard::Test),
                            border,
                        },
                    )
                }
                _ => return None,
            };
            widths.push(width);
            steps.push(Step { out, width, op });
            cost += 1;
        }
        let color = words.register(&widths, 4)?;
        // 标量广播在寄存器写入时完成，dot 始终使用输入的实际分量数。
        for step in &mut steps {
            if let Op::Math(9, a, _, _) = step.op {
                step.width = widths[a];
            }
        }
        for (v, &n) in registers.iter_mut().zip(&widths) {
            if n == 1 {
                *v = [v[0]; 4];
            }
        }
        // 仍按原始程序计费；优化不能使本应触发工作上限的绘制绕过回退。
        fold_bounds(&mut steps, &registers, varying_count, color);
        Some(Self {
            registers,
            steps,
            color,
            cost,
        })
    }

    fn shade(&mut self, varyings: &[Value], textures: &[Texture<'_>]) -> Option<Value> {
        let regs = &mut self.registers;
        regs[..varyings.len()].copy_from_slice(varyings);
        for step in &self.steps {
            let n = step.width;
            let mut d = [0.; 4];
            match step.op {
                Op::Gather(src) => {
                    for i in 0..n {
                        d[i] = regs[src[i].0][src[i].1]
                    }
                }
                Op::Neg(a) => {
                    for (i, item) in d.iter_mut().enumerate().take(n) {
                        *item = -regs[a][i];
                    }
                }
                Op::Math(9, a, b, _) => {
                    let mut sum = 0.;
                    for i in 0..n {
                        sum += regs[a][i] * regs[b][i];
                    }
                    d = [sum; 4];
                }
                // 完整 RGBA 的逐通道加乘可定长执行；标量广播和有限值检查仍共用。
                Op::Math(3, a, b, _) if n == 4 => {
                    d = std::array::from_fn(|i| regs[a][i] + regs[b][i])
                }
                Op::Math(5, a, b, _) if n == 4 => {
                    d = std::array::from_fn(|i| regs[a][i] * regs[b][i])
                }
                Op::Math(code, a, b, c) => {
                    for (i, item) in d.iter_mut().enumerate().take(n) {
                        let (x, y) = (regs[a][i], regs[b][i]);
                        *item = match code {
                            3 => x + y,
                            4 => x - y,
                            5 => x * y,
                            6 => {
                                if y == 0. {
                                    0.
                                } else {
                                    x / y
                                }
                            }
                            7 => x.min(y),
                            8 => x.max(y),
                            10 => {
                                let w = regs[c][i];
                                x * (1. - w) + y * w
                            }
                            11 => {
                                let q = (regs[c][i] - x) / (y - x);
                                let t = if q > 0. { q.min(1.) } else { 0. };
                                t * t * (3. - 2. * t)
                            }
                            _ => return None,
                        };
                    }
                }
                Op::Compare(code, (a, i), (b, j)) => {
                    let (x, y) = (regs[a][i], regs[b][j]);
                    d[0] = f64::from(u8::from(match code {
                        12 => x < y,
                        13 => x > y,
                        14 => x <= y,
                        15 => x >= y,
                        16 => x == y,
                        _ => x != y,
                    }));
                }
                Op::Select(condition, yes, no) => {
                    d = regs[if regs[condition][0] != 0. { yes } else { no }];
                }
                Op::Logic(code, a, b) => {
                    let x = regs[a][0] != 0.;
                    let y = regs[b][0] != 0.;
                    d[0] = f64::from(u8::from(match code {
                        18 => x && y,
                        19 => x || y,
                        _ => !x,
                    }));
                }
                Op::Sample {
                    source,
                    uv,
                    guard,
                    border,
                } => {
                    let [mut x, mut y, _, _] = regs[uv];
                    let accept = match guard {
                        Guard::Always => true,
                        Guard::Test(index) => regs[index][0] != 0.,
                        Guard::Rect {
                            bounds: [left, bottom, right, top],
                            offset,
                        } => {
                            x += offset[0];
                            y += offset[1];
                            if !x.is_finite() || !y.is_finite() {
                                return None;
                            }
                            x >= left && x <= right && y >= bottom && y <= top
                        }
                    };
                    if accept {
                        d = textures[source].sample(x, y)?;
                    } else if border != 0 {
                        d = regs[border - 1];
                    }
                }
            }
            if n == 1 {
                d = [d[0]; 4];
            }
            if !d.iter().all(|v| v.is_finite()) {
                return None;
            }
            regs[step.out] = d;
        }
        Some(regs[self.color])
    }
}

// v2 返回按行紧密排列的局部图像；临时区与原图隔离，拒绝执行时原图不变。
fn seed_region(input: &[u8], width: usize, [x0, y0, x1, y1]: [usize; 4]) -> Vec<u8> {
    let stride = width * 4;
    if x0 == 0 && x1 == width {
        return input[y0 * stride..y1 * stride].to_vec();
    }
    let mut tile = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for row in input[y0 * stride..y1 * stride].chunks_exact(stride) {
        tile.extend_from_slice(&row[x0 * 4..x1 * 4]);
    }
    tile
}

// 不透明写满所有通道时，只有能证明两面沿同一对角线拼成整张图，才省去旧色读取。
// 不能只数着色像素：重叠的两个半屏三角形也可能刚好写入相同次数。
fn replaces_image(vertices: &[Vertex], width: usize, height: usize) -> bool {
    if vertices.len() != 6 {
        return false;
    }
    let mut faces = [0u8; 2];
    for (idx, v) in vertices.iter().enumerate() {
        let [x, y] = v.xy;
        if !(x == 0.0 || x == width as f64) || !(y == 0.0 || y == height as f64) {
            return false;
        }
        let corner = usize::from(x != 0.0) + 2 * usize::from(y != 0.0);
        faces[idx / 3] |= 1 << corner;
    }
    faces[0].count_ones() == 3
        && faces[1].count_ones() == 3
        && matches!(faces[0] & faces[1], 0b1001 | 0b0110)
}

/// 在独立缓冲中绘制并返回紧密排列的矩形 RGBA8，失败不回写目标或保留输入切片。
pub fn execute(command: &[u8], images: &[&[u8]]) -> Option<Vec<u8>> {
    let output = render(command, images);
    if output.is_none() && super::native_webgl::env_trace_enabled() {
        eprintln!("software-filter: rejected; using JS");
    }
    output
}

fn render(command: &[u8], images: &[&[u8]]) -> Option<Vec<u8>> {
    if command.len() > MAX_TAPE || images.is_empty() || images.len() > 9 {
        return None;
    }
    let mut words = Words(command);
    if words.index(2)? != 2 {
        return None;
    }
    let width = words.index(2048)?;
    let height = words.index(2048)?;
    if width * height > MAX_TEXELS || images[0].len() != width * height * 4 {
        return None;
    }
    let rect = [
        words.index(width)?,
        words.index(height)?,
        words.index(width)?,
        words.index(height)?,
    ];
    if rect[0] >= rect[2] || rect[1] >= rect[3] {
        return None;
    }
    let target = Target {
        rect,
        mask: words.index(15)? as u8,
        over: words.index(1)? == 1,
    };
    let count = words.index(MAX_VARYINGS)?;
    let mut slots = [0; MAX_VARYINGS];
    let varying = &mut slots[..count];
    for slot in varying.iter_mut() {
        *slot = words.width()?;
    }
    let mut textures = Vec::with_capacity(images.len() - 1);
    for pixels in &images[1..] {
        let (width, height) = (words.index(2048)?, words.index(2048)?);
        if width == 0 || height == 0 || pixels.len() != width * height * 4 {
            return None;
        }
        textures.push(Texture {
            width,
            height,
            wrap_s: words.wrap()?,
            wrap_t: words.wrap()?,
            linear: words.index(1)? == 1,
            pixels,
        });
    }
    let mut plan = Plan::decode(&mut words, varying.to_vec(), textures.len())?;
    let count = words.index(MAX_VERTICES)?;
    if count == 0 || count % 3 != 0 {
        return None;
    }
    let mut vertices = Vec::with_capacity(count);
    for _ in 0..count {
        let xy = [words.number()?, words.number()?];
        let inv_w = words.number()?;
        if inv_w <= 0. || xy.iter().any(|x| x.abs() > 65536.) {
            return None;
        }
        let mut varyings = Vec::with_capacity(varying.len());
        for &width in varying.iter() {
            let value = words.data(width)?;
            varyings.push(if width == 1 { [value[0]; 4] } else { value });
        }
        vertices.push(Vertex {
            xy,
            inv_w,
            varyings,
        });
    }
    if !words.0.is_empty() {
        return None;
    }
    let bytes = (rect[2] - rect[0]) * (rect[3] - rect[1]) * 4;
    let replace = !target.over && target.mask == 15 && replaces_image(&vertices, width, height);
    let mut pixels = if replace {
        vec![0; bytes]
    } else {
        seed_region(images[0], width, rect)
    };
    let shaded = raster::render(
        &target,
        &vertices,
        &mut pixels,
        MAX_WORK / plan.cost,
        |input| plan.shade(input, &textures),
    )?;
    if replace && shaded != bytes / 4 {
        return None;
    }
    if super::native_webgl::env_trace_enabled() {
        let seeded = if replace { 0 } else { bytes };
        eprintln!(
            "software-filter: rust pixels={shaded} steps={} vertices={count} target_bytes={} result_bytes={bytes} seeded_bytes={seeded}",
            plan.steps.len(),images[0].len()
        );
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TARGET: [u8; 8] = [4, 6, 8, 10, 1, 2, 3, 4];
    const STRIP: [u8; 8] = [255, 20, 0, 255, 0, 80, 255, 0];
    fn bytes(words: &[f64]) -> Vec<u8> {
        words.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    fn draw(steps: &[f64]) -> Vec<f64> {
        let mut words = vec![
            2., 2., 1., 0., 0., 2., 1., 15., 0., 1., 2., 2., 1., 33071., 33071., 0.,
        ];
        words.extend_from_slice(steps);
        words.extend_from_slice(&[
            3., 0., 0., 1., 0., 0., 4., 0., 1., 2., 0., 0., 2., 1., 0., 2.,
        ]);
        words
    }
    #[test]
    fn conditionally_samples_and_preserves_the_masked_destination() {
        // x < .5 取纹理，另一半取边界色；保留绿色通道。
        let mut words = draw(&[
            4., 0., 1., 0.5, 12., 0., 0., 1., 0., 0., 4., 0.5, 0.4, 0.3, 1., 21., 0., 0., 3., 4.,
            4.,
        ]);
        words[7] = 13.;
        let pixels = execute(&bytes(&words), &[&TARGET, &STRIP]).unwrap();
        assert_eq!(pixels, [255, 6, 0, 255, 128, 2, 77, 255]);
        assert_eq!(TARGET, [4, 6, 8, 10, 1, 2, 3, 4]);
    }
    #[test]
    fn condition_preserves_the_prior_color_in_unselected_pixels() {
        let tape = draw(&[
            5., 21., 0., 0., 0., 0., 0., 1., 0.5, 12., 0., 0., 2., 0., 0., 4., 0., 1., 1., 1., 22.,
            3., 4., 1., 5.,
        ]);
        assert_eq!(
            execute(&bytes(&tape), &[&TARGET, &STRIP]).unwrap(),
            [0, 255, 255, 255, 0, 80, 255, 0]
        );
    }
    #[test]
    fn both_forms_of_closed_uv_bounds_keep_edges_and_reject_outside_samples() {
        let images: &[&[u8]] = &[&TARGET, &STRIP];
        // 两个像素的 UV 为 (.25,.5)、(.75,.5)。混合常量在左和在右的比较，
        // 同时覆盖闭区间、外部条件取反以及相交结果为空的情况。
        for (low, high, expected) in [
            (0.25, 0.25, [255, 20, 0, 255, 0, 0, 0, 0]),
            (0.75, 0.75, [0, 0, 0, 0, 0, 80, 255, 0]),
            (0.25, 0.75, STRIP),
            (0.75, 0.25, [0; 8]),
        ] {
            for outside in [false, true] {
                let (ge, le, join) = if outside {
                    (12., 13., 19.)
                } else {
                    (15., 14., 18.)
                };
                let mut words = vec![
                    9., 0., 4., low, 0.5, high, 0.5, ge, 0., 0., 1., 0., ge, 1., 2., 0., 0., join,
                    2., 3., le, 1., 1., 0., 1., le, 0., 1., 1., 3., join, 5., 6., join, 4., 7.,
                ];
                if outside {
                    words[0] += 1.;
                    words.extend([20., 8.]);
                }
                let guard = words[0];
                words.extend([21., 0., 0., guard, 0., guard]);
                assert_eq!(execute(&bytes(&draw(&words)), images).unwrap(), expected);
            }
        }
    }

    #[test]
    fn dynamic_strict_and_shared_predicates_keep_per_pixel_semantics() {
        let images: &[&[u8]] = &[&TARGET, &STRIP];
        // 严格边界不能变为闭区间，两个端点都应走透明分支。
        let strict = draw(&[
            5., 0., 2., 0.25, 0.75, 13., 0., 0., 1., 0., 12., 0., 0., 1., 1., 18., 2., 3., 21., 0.,
            0., 5., 0., 5.,
        ]);
        assert_eq!(execute(&bytes(&strict), images).unwrap(), [0; 8]);
        // 上限从另一个动态寄存器读，解码时还没有该值。
        let moving = draw(&[
            6., 0., 1., 0., 1., 1., 0., 1., 15., 0., 0., 1., 0., 14., 0., 0., 2., 0., 18., 3., 4.,
            21., 0., 0., 6., 0., 6.,
        ]);
        assert_eq!(
            execute(&bytes(&moving), images).unwrap(),
            [255, 20, 0, 255, 0, 0, 0, 0]
        );
        // UV 比较结果还要供另一个通道使用，不能连同合并的保护条件一起删除。
        let shared = draw(&[
            6., 0., 2., 0.25, 0.5, 15., 0., 0., 1., 0., 14., 0., 0., 1., 1., 18., 2., 3., 21., 0.,
            0., 5., 0., 1., 4., 5., 0., 5., 1., 5., 2., 2., 0., 6.,
        ]);
        assert_eq!(
            execute(&bytes(&shared), images).unwrap(),
            [255, 20, 0, 255, 0, 0, 0, 255]
        );
    }

    #[test]
    fn offset_samples_preserve_shared_coordinates_and_guarded_overflow() {
        let render = |prefix: &[f64], shared: bool| {
            // r2 是待采样 UV。仅当 .5 <= x <= .75 时取纹理，否则输出绿色。
            let mut tape = vec![if shared { 9. } else { 8. }];
            tape.extend_from_slice(prefix);
            tape.extend([
                0., 2., 0.5, 0.75, 15., 2., 0., 3., 0., 14., 2., 0., 3., 1., 18., 4., 5., 0., 4.,
                0., 1., 0., 1., 21., 0., 2., 7., 8.,
            ]);
            if shared {
                // 采样之后还要用 r2.x 写入红色，不能吃掉该寄存器。
                tape.extend([1., 4., 2., 0., 8., 1., 8., 2., 8., 3.]);
            }
            tape.push(tape[0]);
            execute(&bytes(&draw(&tape)), &[&TARGET, &STRIP])
        };
        let add = [0., 2., 0.25, 0., 3., 0., 1.];
        let sub = [0., 2., 0.25, 0., 4., 0., 1.];
        assert_eq!(
            render(&add, false).unwrap(),
            [0, 80, 255, 0, 0, 255, 0, 255]
        );
        assert_eq!(
            render(&sub, false).unwrap(),
            [0, 255, 0, 255, 0, 80, 255, 0]
        );
        assert_eq!(
            render(&add, true).unwrap(),
            [128, 80, 255, 0, 255, 255, 0, 255]
        );
        // 右操作数是插值输入而非常量；两次相加后 x 为 .5、1.5。
        let dynamic = [0., 2., 0., 0., 3., 0., 0.];
        assert_eq!(
            render(&dynamic, false).unwrap(),
            [0, 80, 255, 0, 0, 255, 0, 255]
        );
        // 即使后续保护条件会截掉这个样本，UV 溢出仍要整次回退。
        let overflow = [0., 2., f64::MAX, 0., 3., 1., 1.];
        assert_eq!(render(&overflow, false), None);
    }

    fn region_draw(mask: u8, blend: bool, corners: &[[f64; 2]]) -> Vec<u8> {
        // 5×4 的图像，非零原点处的 3×2 区域，统一写入半透明红色。
        let mut words = vec![
            2.,
            5.,
            4.,
            1.,
            1.,
            4.,
            3.,
            f64::from(mask),
            f64::from(u8::from(blend)),
            0.,
            1.,
            0.,
            4.,
            0.5,
            0.,
            0.,
            0.5,
            0.,
            corners.len() as f64,
        ];
        for &[x, y] in corners {
            words.extend([x, y, 1.]);
        }
        bytes(&words)
    }

    #[test]
    fn patch_preserves_holes_masks_and_blending_in_source_coordinates() {
        let source: Vec<_> = (0u8..80).collect();
        let a = [0., 0.];
        let b = [5., 0.];
        let c = [0., 4.];
        let d = [5., 4.];
        let quad = [a, b, c, c, b, d];
        let full = execute(&region_draw(15, false, &quad), &[&source]).unwrap();
        assert_eq!(full, [128, 0, 0, 128].repeat(6));
        let masked = execute(&region_draw(1, false, &quad), &[&source]).unwrap();
        assert_eq!(
            masked,
            [
                128, 25, 26, 27, 128, 29, 30, 31, 128, 33, 34, 35, 128, 45, 46, 47, 128, 49, 50,
                51, 128, 53, 54, 55
            ]
        );
        let blended = execute(&region_draw(15, true, &quad), &[&source]).unwrap();
        assert_eq!(&blended[0..4], &[140, 13, 13, 141]);
        assert_eq!(&blended[20..24], &[154, 27, 27, 155]);
        // 两个三角形重叠，着色次数不足以证明覆盖了整个矩形。
        let half = execute(&region_draw(15, false, &[a, b, c, a, c, b]), &[&source]).unwrap();
        assert_eq!(&half[..4], &[128, 0, 0, 128]);
        assert_eq!(&half[20..24], &source[52..56]);
        assert_eq!(source, (0u8..80).collect::<Vec<_>>());
    }

    #[test]
    fn full_width_strips_are_tight_and_empty_rectangles_are_rejected() {
        let mut tape = draw(&[1., 21., 0., 0., 0., 0., 1.]);
        tape[2] = 3.;
        tape[4] = 1.;
        tape[6] = 2.;
        tape[7] = 0.;
        let data: Vec<_> = (0..24u8).collect();
        assert_eq!(
            execute(&bytes(&tape), &[&data, &STRIP]).unwrap(),
            data[8..16]
        );
        tape[4] = 2.;
        assert!(execute(&bytes(&tape), &[&data, &STRIP]).is_none());
    }

    #[test]
    fn rejects_truncation_bad_operands_and_storage_mismatch() {
        let words = draw(&[1., 21., 0., 0., 0., 0., 1.]);
        let good = bytes(&words);
        let inputs: &[&[u8]] = &[&TARGET, &STRIP];
        assert_eq!(execute(&good, inputs).unwrap(), STRIP);
        for len in 0..good.len() {
            assert!(execute(&good[..len], inputs).is_none());
        }
        assert!(execute(&good, &[&TARGET, &STRIP[..7]]).is_none());
        assert!(execute(&good, &[&TARGET[..7], &STRIP]).is_none());
        for (offset, value) in [
            (0, 1.),
            (1, 2049.),
            (3, -1.),
            (5, 3.),
            (7, 16.),
            (10, 5.),
            (13, 1.),
            (16, 256.),
            (17, 22.),
            (18, 1.),
            (19, 1.),
            (20, 1.),
            (21, 1.),
            (22, 0.),
            (23, 4.),
            (24, f64::NAN),
            (26, -1.),
            (27, f64::INFINITY),
        ] {
            let mut invalid = words.clone();
            invalid[offset] = value;
            assert!(
                execute(&bytes(&invalid), inputs).is_none(),
                "offset {offset}"
            );
        }
    }
    #[test]
    fn runs_scalar_broadcast_and_guards_without_stale_registers() {
        // UV → 颜色；交换分量，乘以标量，第二像素也必须重新计算。
        let words = draw(&[
            4., 21., 0., 0., 0., 0., 1., 4., 1., 2., 1., 1., 1., 0., 1., 3., 0., 1., 0.5, 5., 2.,
            3., 4.,
        ]);
        assert_eq!(
            execute(&bytes(&words), &[&TARGET, &STRIP]).unwrap(),
            [0, 10, 128, 128, 128, 40, 0, 0]
        );
    }
}

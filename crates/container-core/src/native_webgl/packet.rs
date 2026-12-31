use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Command {
    Resize {
        width: i32,
        height: i32,
        #[serde(default)]
        antialias: bool,
        #[serde(default)]
        stencil: bool,
    },
    Read,
    Target {
        id: u32,
        color: Texture,
        depth: Option<u32>,
    },
    DeleteTarget {
        id: u32,
    },
    ReadTarget {
        id: u32,
        rect: [i32; 4],
    },
    Depth {
        format: PlaneFormat,
        id: u32,
        width: i32,
        height: i32,
    },
    DeleteDepth {
        id: u32,
    },
    Mipmap {
        color: Texture,
    },
    Compile {
        vertex: bool,
        source: String,
    },
    Link {
        vertex: String,
        fragment: String,
        bindings: std::collections::BTreeMap<String, u32>,
    },
    Delete {
        program: u32,
    },
    DeleteBuffer {
        id: u32,
    },
    DeleteTexture {
        id: u32,
    },
    Finish,
    Flush,
}

pub(super) struct Clear {
    pub target: u32,
    pub mask: u32,
    pub color: [f32; 4],
    pub depth: f32,
    pub stencil: u8,
    pub stencil_mask: u8,
    pub depth_mask: bool,
    pub color_mask: [bool; 4],
    pub scissor: Option<[i32; 4]>,
}

// WebGL requires both faces to share the reference and masks.
pub(super) struct Stencil {
    pub reference: u8,
    pub read_mask: u8,
    pub write_mask: u8,
    pub faces: [StencilFace; 2],
}

pub(super) struct StencilFace {
    pub func: u32,
    pub fail: u32,
    pub depth_fail: u32,
    pub pass: u32,
}

impl StencilFace {
    fn valid(&self) -> bool {
        (glow::NEVER..=glow::ALWAYS).contains(&self.func)
            && [self.fail, self.depth_fail, self.pass]
                .into_iter()
                .all(|op| {
                    matches!(
                        op,
                        glow::ZERO
                            | glow::KEEP
                            | glow::REPLACE
                            | glow::INCR
                            | glow::DECR
                            | glow::INVERT
                            | glow::INCR_WRAP
                            | glow::DECR_WRAP
                    )
                })
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum PlaneFormat {
    Depth16,
    Stencil8,
    Packed,
}

pub(super) struct Draw {
    pub target: u32,
    pub program: u32,
    pub depth_range: [f64; 2],
    pub mode: u32,
    pub first: i32,
    pub count: i32,
    pub instances: i32,
    pub indices: Option<Indices>,
    pub viewport: [i32; 4],
    pub scissor: Option<[i32; 4]>,
    pub color_mask: [bool; 4],
    pub depth_func: Option<u32>,
    pub stencil: Option<Stencil>,
    pub depth_mask: bool,
    pub cull_face: Option<u32>,
    pub front_face: u32,
    pub blend: Option<[u32; 4]>,
    pub attributes: Vec<Attribute>,
    pub uniforms: Vec<f32>,
    pub textures: Vec<Texture>,
}

#[derive(PartialEq, Eq)]
pub(super) struct BufferRef {
    pub id: u32,
    pub version: u64,
    pub upload: Option<usize>,
}

pub(super) struct Attribute {
    pub location: u32,
    pub buffer: Option<BufferRef>,
    pub size: i32,
    pub kind: u32,
    pub normalized: bool,
    pub stride: i32,
    pub offset: i32,
    pub divisor: u32,
    pub value: [f32; 4],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Texture {
    pub unit: u32,
    pub id: u32,
    pub alloc_version: u64,
    pub data_version: u64,
    pub upload: Option<usize>,
    #[serde(default)]
    pub float: bool,
    pub width: i32,
    pub height: i32,
    pub min: u32,
    pub mag: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
}

pub(super) struct Indices {
    pub buffer: BufferRef,
    pub offset: i32,
    pub kind: u32,
}

pub(super) trait ResourceLookup {
    fn buffer_len(&self, id: u32, version: u64) -> Option<usize>;
    fn max_index(
        &self,
        id: u32,
        version: u64,
        kind: u32,
        offset: usize,
        count: usize,
    ) -> Option<usize>;
    fn texture_ready(&self, t: &Texture) -> bool;
}

pub(super) fn slice_max_index(data: &[u8], kind: u32, start: usize, count: usize) -> Option<usize> {
    match kind {
        glow::UNSIGNED_BYTE => data
            .get(start..start.checked_add(count)?)?
            .iter()
            .max()
            .copied()
            .map(usize::from),
        glow::UNSIGNED_SHORT if start.is_multiple_of(2) => data
            .get(start..start.checked_add(count.checked_mul(2)?)?)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| usize::from(u16::from_le_bytes(*c)))
            .max(),
        glow::UNSIGNED_INT if start.is_multiple_of(4) => data
            .get(start..start.checked_add(count.checked_mul(4)?)?)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c) as usize)
            .max(),
        _ => None,
    }
}

fn rect([x, y, w, h]: [i32; 4]) -> bool {
    (-16384..=16384).contains(&x)
        && (-16384..=16384).contains(&y)
        && (0..=16384).contains(&w)
        && (0..=16384).contains(&h)
}

impl Clear {
    pub fn valid(&self) -> bool {
        self.mask & !(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT)
            == 0
            && self.scissor.is_none_or(rect)
            && self.color.iter().all(|n| n.is_finite())
            && self.depth.is_finite()
    }
}

pub(super) fn name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && !s.starts_with("gl_")
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

// 仅支持常量上界整数循环。函数内按嵌套乘积计费，独立函数共享静态展开预算。
fn bounded_loop(tail: &str, limit: i64) -> Option<u32> {
    let (header, rest) = tail.split_once(')')?;
    if !rest.trim_start().starts_with('{') {
        return None;
    }
    let compact: String = header
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    let (index, remainder) = compact.strip_prefix("(int")?.split_once('=')?;
    let (start, cond) = remainder.split_once(';')?;
    let (bound, inc) = cond
        .strip_prefix(index)?
        .strip_prefix('<')?
        .split_once(';')?;
    let inclusive = bound.strip_prefix('=');
    let end = inclusive.unwrap_or(bound).parse::<i32>().ok()?;
    let start = start.parse::<i32>().ok()?;
    let steps = i64::from(end) - i64::from(start) + i64::from(inclusive.is_some());
    if !name(index)
        || !(0..=limit).contains(&steps)
        || (inc != format!("++{index}") && inc != format!("{index}++"))
    {
        return None;
    }
    Some(steps as u32)
}

// 来宾已展开预处理器。限定符按完整标识符转换，保留 GLSL 内建函数和局部变量名。
pub(super) fn desktop(source: &str, vertex: bool, extended: bool) -> Result<String, String> {
    if source.len() > 65536
        || !source.is_ascii()
        || source.contains(['#', '\0', '\\'])
        || source.contains("//")
        || source.contains("/*")
    {
        return Err("invalid native shader source".into());
    }
    let mut depth = 0usize;
    // 仅显式启用的本地片元后处理允许更大的静态采样核。仍逐循环插入独立
    // 保护，限制每个函数的嵌套和整段着色器的乘积预算；不改变顶点路径。
    let (limit, mut budget) = if !vertex && extended {
        (64, 256)
    } else {
        (32, 32)
    };
    let mut loops = 0;
    let mut expansion = 1;
    let mut guard = String::new();
    let mut guard_start = None;
    let mut guard_end = None;
    let mut result = String::from("#version 150 core\n");
    if !vertex {
        result.push_str("out vec4 wc_frag_color;\n");
    }
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if guard_start == Some(i) {
            result.push_str(&guard);
        }
        if guard_end == Some(i) {
            result.push(')');
        }
        if !bytes[i].is_ascii_alphabetic() && bytes[i] != b'_' {
            if bytes[i] == b'{' {
                depth += 1;
            } else if bytes[i] == b'}' {
                depth = depth.checked_sub(1).ok_or("unbalanced shader braces")?;
                if depth == 0 && loops > 0 {
                    budget -= expansion;
                    loops = 0;
                    expansion = 1;
                }
            }
            result.push(bytes[i] as char);
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        let token = match &source[start..i] {
            "lowp" | "mediump" | "highp" => " ",
            "attribute" if vertex => "in",
            "varying" if vertex => "out",
            "varying" => "in",
            "gl_FragColor" if !vertex => "wc_frag_color",
            "texture2D" => "texture",
            "gl_PointCoord" if !vertex => "gl_PointCoord",
            s @ ("gl_InstanceID" | "gl_VertexID") if vertex => s,
            "for" if depth > 0 && loops < 2 => {
                // 独立计数器不能被来宾变量的写入重置，两个循环的保护变量互不遮蔽。
                let steps =
                    bounded_loop(&source[i..], limit).ok_or("unbounded native shader loop")?;
                expansion *= steps.max(1);
                if expansion > budget {
                    return Err("native shader loop budget exceeded".into());
                }
                let mut semis = source[i..].match_indices(';');
                guard_start = Some(i + semis.next().ok_or("missing loop condition")?.0 + 1);
                guard_end = Some(i + semis.next().ok_or("missing loop update")?.0);
                guard = format!("wc_loop_guard{loops}++ < {steps} && (");
                result.push_str(&format!("int wc_loop_guard{loops}=0; "));
                loops += 1;
                "for"
            }
            s if s.starts_with("wc_loop_guard") => return Err("reserved loop guard".into()),
            "for" | "do" | "while" | "switch" | "layout" | "buffer" | "wc_frag_color" | "in"
            | "out" | "inout" => return Err("unsupported native GLSL token".into()),
            s if s.starts_with("gl_")
                && !matches!(
                    s,
                    "gl_Position" | "gl_PointSize" | "gl_FrontFacing" | "gl_FragCoord"
                ) =>
            {
                return Err("unsupported native GLSL built-in".into())
            }
            s => s,
        };
        result.push_str(token);
    }
    Ok(result)
}

impl Texture {
    fn same_texture(&self, other: &Self) -> bool {
        self.alloc_version == other.alloc_version
            && self.data_version == other.data_version
            && self.upload == other.upload
            && self.float == other.float
            && self.width == other.width
            && self.height == other.height
            && self.min == other.min
            && self.mag == other.mag
            && self.wrap_s == other.wrap_s
            && self.wrap_t == other.wrap_t
    }

    pub(super) fn validate(
        &self,
        buffers: &[&[u8]],
        lookup: &dyn ResourceLookup,
    ) -> Result<(), String> {
        let bpp = if self.float { 16usize } else { 4usize };
        let expected = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|px| px.checked_mul(bpp));
        if self.unit >= super::MAX_TEXTURE_UNITS
            || self.alloc_version == 0
            || self.data_version == 0
            || !(1..=4096).contains(&self.width)
            || !(1..=4096).contains(&self.height)
            || expected.is_none_or(|n| n > 16 * 1024 * 1024)
            || !matches!(
                self.min,
                glow::NEAREST
                    | glow::LINEAR
                    | glow::NEAREST_MIPMAP_NEAREST
                    | glow::LINEAR_MIPMAP_NEAREST
                    | glow::NEAREST_MIPMAP_LINEAR
                    | glow::LINEAR_MIPMAP_LINEAR
            )
            || !matches!(self.mag, glow::NEAREST | glow::LINEAR)
            || (self.float && (self.min != glow::NEAREST || self.mag != glow::NEAREST))
            || [self.wrap_s, self.wrap_t].iter().any(|v| {
                !matches!(
                    *v,
                    glow::REPEAT | glow::MIRRORED_REPEAT | glow::CLAMP_TO_EDGE
                )
            })
        {
            return Err("invalid native texture".into());
        }
        if let Some(slot) = self.upload {
            if buffers
                .get(slot)
                .is_none_or(|bytes| Some(bytes.len()) != expected)
            {
                return Err("invalid native texture".into());
            }
        } else if !lookup.texture_ready(self) {
            return Err("missing cached native texture".into());
        }
        Ok(())
    }
}

impl Draw {
    fn max_index(&self, buffers: &[&[u8]], lookup: &dyn ResourceLookup) -> Option<usize> {
        let Some(idx) = &self.indices else {
            return self
                .first
                .checked_add(self.count)?
                .checked_sub(1)?
                .try_into()
                .ok();
        };
        let start = usize::try_from(idx.offset).ok()?;
        let count = self.count as usize;
        if let Some(slot) = idx.buffer.upload {
            let data = buffers.get(slot)?;
            slice_max_index(data, idx.kind, start, count)
        } else {
            lookup.max_index(idx.buffer.id, idx.buffer.version, idx.kind, start, count)
        }
    }

    // 在交给驱动前独立核对最后一次顶点与实例读取，不能信任来宾的属性或索引范围。
    pub fn validate(&self, buffers: &[&[u8]], lookup: &dyn ResourceLookup) -> Result<(), String> {
        if !matches!(
            self.mode,
            glow::POINTS
                | glow::LINES
                | glow::LINE_LOOP
                | glow::LINE_STRIP
                | glow::TRIANGLES
                | glow::TRIANGLE_STRIP
                | glow::TRIANGLE_FAN
        ) || self.first < 0
            || self.count < 1
            || self.instances < 1
            || i64::from(self.count) * i64::from(self.instances) > 4_194_304
            || self.attributes.len() > 16
            || !self.depth_range.iter().all(|v| (0.0..=1.0).contains(v))
            || self.depth_range[0] > self.depth_range[1]
            || self.textures.len() > super::MAX_TEXTURE_UNITS as usize
            || !rect(self.viewport)
            || !self.scissor.is_none_or(rect)
            || !matches!(self.front_face, glow::CW | glow::CCW)
            || !matches!(
                self.cull_face,
                None | Some(glow::FRONT | glow::BACK | glow::FRONT_AND_BACK)
            )
            || self
                .stencil
                .as_ref()
                .is_some_and(|state| state.faces.iter().any(|face| !face.valid()))
            || self
                .depth_func
                .is_some_and(|f| !(glow::NEVER..=glow::ALWAYS).contains(&f))
            || self
                .blend
                .is_some_and(|b| b.iter().any(|v| !matches!(*v, 0 | 1 | 768..=775)))
        {
            return Err("invalid native draw state".into());
        }
        let last = self
            .max_index(buffers, lookup)
            .ok_or("invalid element range")?;
        // Upload slots are bounded by the decoder and may be shared by aliases.
        let mut uploads = 0u64;
        if let Some(slot) = self.indices.as_ref().and_then(|idx| idx.buffer.upload) {
            uploads |= 1 << slot;
        }
        let mut slots = 0u32;
        for (i, a) in self.attributes.iter().enumerate() {
            if a.location >= 16
                || slots & (1 << a.location) != 0
                || !(1..=4).contains(&a.size)
                || !(0..=255).contains(&a.stride)
                || a.offset < 0
                || !a.value.iter().all(|v| v.is_finite())
            {
                return Err("invalid native attribute".into());
            }
            slots |= 1 << a.location;
            let Some(buf_ref) = &a.buffer else { continue };
            // All pointers for an ID must see the very same store validated below. A
            // later, shorter upload to the same GL name would invalidate earlier checks.
            if self.attributes[..i]
                .iter()
                .filter_map(|a| a.buffer.as_ref())
                .chain(self.indices.as_ref().map(|idx| &idx.buffer))
                .any(|other| other.id == buf_ref.id && other != buf_ref)
            {
                return Err("conflicting native buffer references".into());
            }
            let data_len = if let Some(slot) = buf_ref.upload {
                let data = buffers.get(slot).ok_or("missing attribute buffer")?;
                uploads |= 1 << slot;
                data.len()
            } else {
                lookup
                    .buffer_len(buf_ref.id, buf_ref.version)
                    .ok_or("missing cached attribute buffer")?
            };
            let component = match a.kind {
                glow::BYTE | glow::UNSIGNED_BYTE => 1,
                glow::UNSIGNED_SHORT => 2,
                glow::FLOAT => 4,
                _ => return Err("invalid component type".into()),
            };
            let width = component * a.size as usize;
            let stride = if a.stride == 0 {
                width
            } else {
                a.stride as usize
            };
            let element = if a.divisor == 0 {
                last
            } else {
                (self.instances as usize - 1) / a.divisor as usize
            };
            let start = a.offset as usize;
            if !start.is_multiple_of(component)
                || !stride.is_multiple_of(component)
                || start
                    .checked_add(stride.checked_mul(element).ok_or("attribute overflow")?)
                    .and_then(|end| end.checked_add(width))
                    .is_none_or(|end| end > data_len)
            {
                return Err("attribute outside buffer".into());
            }
        }
        for (i, t) in self.textures.iter().enumerate() {
            t.validate(buffers, lookup)?;
            if self.textures[..i]
                .iter()
                .any(|other| other.id == t.id && !other.same_texture(t))
            {
                return Err("conflicting native texture references".into());
            }
            if let Some(slot) = t.upload {
                uploads |= 1 << slot;
            }
        }
        if uploads.count_ones() as usize != buffers.len() {
            return Err("unexpected draw uploads".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::draw::Pipeline;

    fn triangle() -> Draw {
        Draw {
            target: 0,
            program: 1,
            mode: glow::TRIANGLES,
            count: 3,
            first: 0,
            instances: 2,
            indices: Some(Indices {
                buffer: BufferRef {
                    id: 2,
                    version: 1,
                    upload: Some(1),
                },
                kind: glow::UNSIGNED_SHORT,
                offset: 0,
            }),
            depth_range: [0.0, 1.0],
            viewport: [0, 0, 4, 4],
            scissor: None,
            color_mask: [true; 4],
            depth_func: None,
            stencil: None,
            depth_mask: true,
            cull_face: None,
            front_face: glow::CCW,
            blend: None,
            attributes: vec![Attribute {
                location: 0,
                buffer: Some(BufferRef {
                    id: 1,
                    version: 1,
                    upload: Some(0),
                }),
                size: 2,
                kind: glow::FLOAT,
                normalized: false,
                stride: 8,
                offset: 0,
                divisor: 0,
                value: [0.0, 0.0, 0.0, 1.0],
            }],
            uniforms: Vec::new(),
            textures: Vec::new(),
        }
    }

    #[test]
    fn rejects_aliases_that_replace_an_already_validated_store() {
        let mut draw = triangle();
        let mut attr = triangle().attributes.pop().unwrap();
        attr.location = 1;
        attr.size = 1;
        attr.stride = 4;
        attr.buffer.as_mut().unwrap().upload = Some(2);
        draw.attributes.push(attr);
        let uploads: &[&[u8]] = &[&[0; 24], &[0, 0, 1, 0, 2, 0], &[0; 12]];
        assert!(draw.validate(uploads, &Pipeline::new()).is_err());
        draw.attributes[1].buffer.as_mut().unwrap().upload = Some(0);
        assert!(draw.validate(uploads, &Pipeline::new()).is_err()); // unused upload
        let shared = &uploads[..2];
        assert!(draw.validate(shared, &Pipeline::new()).is_ok());
        draw.indices.as_mut().unwrap().buffer.id = 1;
        assert!(draw.validate(shared, &Pipeline::new()).is_err());
    }

    #[test]
    fn webgl2_element_ranges_and_shader_stage_are_checked_before_dispatch() {
        let data = [0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0];
        let mut draw = triangle();
        draw.indices.as_mut().unwrap().kind = glow::UNSIGNED_INT;
        let vertices = [0; 24];
        assert!(draw.validate(&[&vertices, &data], &Pipeline::new()).is_ok());
        assert!(draw
            .validate(&[&vertices, &data[..11]], &Pipeline::new())
            .is_err());
        assert!(draw
            .validate(&[&vertices, &[255; 12]], &Pipeline::new())
            .is_err());
        assert_eq!(slice_max_index(&data, glow::UNSIGNED_INT, 2, 1), None);
        assert_eq!(
            slice_max_index(&data, glow::UNSIGNED_INT, 0, usize::MAX),
            None
        );
        let ids = "void main(){int id = gl_VertexID + gl_InstanceID;}";
        assert!(desktop(ids, true, false).is_ok());
        assert!(desktop(ids, false, false).is_err());
    }

    #[test]
    fn validates_both_stencil_faces_before_driver_submission() {
        let mut draw = triangle();
        let buffers: &[&[u8]] = &[&[0; 24], &[0, 0, 1, 0, 2, 0]];
        draw.stencil = Some(Stencil {
            reference: 5,
            read_mask: 255,
            write_mask: 15,
            faces: [glow::ALWAYS, glow::LESS].map(|func| StencilFace {
                func,
                fail: glow::KEEP,
                depth_fail: glow::ZERO,
                pass: glow::REPLACE,
            }),
        });
        assert!(draw.validate(buffers, &Pipeline::new()).is_ok());
        draw.stencil.as_mut().unwrap().faces[1].pass = glow::ALWAYS;
        assert!(draw.validate(buffers, &Pipeline::new()).is_err());
        draw.stencil.as_mut().unwrap().faces[1].pass = glow::INCR_WRAP;
        draw.stencil.as_mut().unwrap().faces[0].func = glow::REPLACE;
        assert!(draw.validate(buffers, &Pipeline::new()).is_err());
    }

    #[test]
    fn rejects_short_element_buffers_large_indices_and_instance_overruns() {
        let mut draw = triangle();
        let vertices = [0; 24];
        let valid = [0, 0, 1, 0, 2, 0];
        assert!(draw
            .validate(&[&vertices, &valid], &Pipeline::new())
            .is_ok());
        assert!(draw
            .validate(&[&vertices, &valid[..5]], &Pipeline::new())
            .is_err());
        assert!(draw
            .validate(&[&vertices, &[0, 0, 1, 0, 3, 0]], &Pipeline::new())
            .is_err());
        draw.attributes[0].divisor = 2;
        draw.instances = 6;
        assert!(draw
            .validate(&[&vertices, &valid], &Pipeline::new())
            .is_ok());
        draw.instances = 7;
        assert!(draw
            .validate(&[&vertices, &valid], &Pipeline::new())
            .is_err());
        draw.attributes[0].offset = i32::MAX;
        assert!(draw
            .validate(&[&vertices, &valid], &Pipeline::new())
            .is_err());
    }
    #[test]
    fn uint_indices_check_alignment_range_and_high_bits_before_drawing() {
        let mut draw = triangle();
        let vertices = [0; 24];
        let indices = [0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0];
        let elements = draw.indices.as_mut().unwrap();
        elements.kind = glow::UNSIGNED_INT;
        elements.offset = 4;
        assert!(draw
            .validate(&[&vertices, &indices], &Pipeline::new())
            .is_ok());
        assert!(draw
            .validate(&[&vertices, &indices[..15]], &Pipeline::new())
            .is_err());
        draw.indices.as_mut().unwrap().offset = 2;
        assert!(draw
            .validate(&[&vertices, &[0; 16]], &Pipeline::new())
            .is_err());
        draw.indices.as_mut().unwrap().offset = 0;
        // The leading index is 65536, not 0 as a truncated u16 read would give.
        assert!(draw
            .validate(&[&vertices, &indices], &Pipeline::new())
            .is_err());
    }

    #[test]
    fn bounded_filter_kernels_keep_fragment_inputs_and_iteration_limits() {
        let kernel = "void main(){for(int y=-1;y<=1;++y){for(int x=-1;x<=1;x++){gl_FragColor=vec4(gl_PointCoord,0.,1.);}}}";
        let shader = desktop(kernel, false, false).unwrap();
        assert_eq!(shader.matches("++ < 3 &&").count(), 2);
        assert!(desktop(kernel, true, false).is_err());
        assert!(desktop(&kernel.replace("<=1", "<=4"), false, false).is_err());
        assert!(desktop(&kernel.replace("x++", "x--"), false, false).is_err());
        assert!(desktop(
            &kernel.replace("gl_FragColor", "wc_loop_guard1"),
            false,
            false
        )
        .is_err());
        // The light loop and the shadow helper do not share a lexical scope.
        let helper = "float shadow(){float s=0.;for(int i=0;i<3;i++){for(int j=0;j<3;j++){s+=1.;}}return s;}";
        let scene = format!(
            "{helper}void main(){{for(int i=0;i<6;++i){{if(i==0)gl_FragColor=vec4(shadow());}}}}"
        );
        assert_eq!(
            desktop(&scene, false, false)
                .unwrap()
                .matches("++ < ")
                .count(),
            3
        );
        assert!(desktop(&scene.replace("i<6", "i<24"), false, false).is_err());
    }
    #[test]
    fn trusted_fragment_sampling_still_rejects_excessive_or_unbounded_work() {
        let ray =
            "void main(){for(int i=0;i<48;++i){for(int j=0;j<4;++j){gl_FragColor=vec4(1.);}}}";
        assert!(desktop(ray, false, false).is_err());
        assert!(desktop(ray, true, true).is_err());
        let compiled = desktop(ray, false, true).unwrap();
        assert!(compiled.contains("wc_loop_guard0++ < 48"));
        assert!(compiled.contains("wc_loop_guard1++ < 4"));
        for invalid in [
            ray.replace("j<4", "j<6"),
            ray.replace("i<48", "i<65"),
            ray.replace("++i", "i--"),
        ] {
            assert!(desktop(&invalid, false, true).is_err());
        }
    }

    #[test]
    fn rejects_unbounded_control_and_invalid_texture_lengths() {
        assert!(desktop("void main(){while(true){}}", true, false).is_err());
        assert!(desktop("void main(){for(int i=0;i<1000;++i){}}", true, false).is_err());
        assert!(desktop("#version 410\nvoid main(){}", true, false).is_err());
        let vtf = desktop(
            "uniform sampler2D uBones; attribute vec2 aPos; void main(){ vec4 b = texture2D(uBones, aPos); gl_Position = b; }",
            true,
            false,
        )
        .unwrap();
        assert!(vtf.contains("texture(uBones, aPos)"));
        let mut draw = triangle();
        draw.textures.push(Texture {
            unit: 0,
            id: 1,
            alloc_version: 1,
            data_version: 1,
            upload: Some(2),
            float: false,
            width: 1,
            height: 1,
            min: 9728,
            mag: 9728,
            wrap_s: 33071,
            wrap_t: 33071,
        });
        assert!(draw
            .validate(&[&[0; 24], &[0; 6], &[0; 3]], &Pipeline::new())
            .is_err());
        assert!(draw
            .validate(&[&[0; 24], &[0; 6], &[0; 4]], &Pipeline::new())
            .is_ok());
        // Float RGBA32F texture requires 16 bytes per texel and NEAREST filtering.
        draw.textures.push(Texture {
            unit: 1,
            id: 2,
            alloc_version: 1,
            data_version: 1,
            upload: Some(3),
            float: true,
            width: 4,
            height: 2,
            min: 9728,
            mag: 9728,
            wrap_s: 33071,
            wrap_t: 33071,
        });
        assert!(draw
            .validate(&[&[0; 24], &[0; 6], &[0; 4], &[0; 127]], &Pipeline::new())
            .is_err());
        assert!(draw
            .validate(&[&[0; 24], &[0; 6], &[0; 4], &[0; 128]], &Pipeline::new())
            .is_ok());
        draw.textures[1].mag = glow::LINEAR;
        assert!(draw
            .validate(&[&[0; 24], &[0; 6], &[0; 4], &[0; 128]], &Pipeline::new())
            .is_err());
    }
}

use serde::Deserialize;
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Command {
    Resize {
        width: i32,
        height: i32,
    },
    Clear(Clear),
    Draw(Box<Draw>),
    Read,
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
    Finish,
    Flush,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Clear {
    pub mask: u32,
    pub color: [f32; 4],
    pub depth: f32,
    pub depth_mask: bool,
    pub color_mask: [bool; 4],
    pub scissor: Option<[i32; 4]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Draw {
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
    pub depth_mask: bool,
    pub cull_face: Option<u32>,
    pub front_face: u32,
    pub blend: Option<[u32; 4]>,
    pub attributes: Vec<Attribute>,
    pub uniforms: Vec<Uniform>,
    pub textures: Vec<Texture>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Attribute {
    pub name: String,
    pub location: u32,
    pub buffer: Option<usize>,
    pub size: i32,
    #[serde(rename = "type")]
    pub kind: u32,
    pub normalized: bool,
    pub stride: i32,
    pub offset: i32,
    pub divisor: u32,
    pub value: [f32; 4],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Uniform {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub data: Vec<f32>,
    pub unit: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Texture {
    pub unit: u32,
    pub buffer: usize,
    pub width: i32,
    pub height: i32,
    pub min: u32,
    pub mag: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Indices {
    pub buffer: usize,
    pub offset: i32,
    #[serde(rename = "type")]
    pub kind: u32,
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

// 开发者显式信任的本地包仍限制循环：仅一段从零递增的常量有界循环。
fn bounded_loop(tail: &str) -> bool {
    let compact: String = tail.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let Some((header, rest)) = compact.split_once(')') else {
        return false;
    };
    let Some((index, remainder)) = header
        .strip_prefix("(int")
        .and_then(|h| h.split_once("=0;"))
    else {
        return false;
    };
    let Some((limit, inc)) = remainder
        .strip_prefix(index)
        .and_then(|r| r.strip_prefix('<'))
        .and_then(|r| r.split_once(';'))
    else {
        return false;
    };
    name(index)
        && limit.parse::<u32>().is_ok_and(|n| n <= 32)
        && (inc == format!("++{index}") || inc == format!("{index}++"))
        && rest.starts_with('{')
}

// 来宾已展开预处理器。限定符按完整标识符转换，保留 GLSL 内建函数和局部变量名。
pub(super) fn desktop(source: &str, vertex: bool) -> Result<String, String> {
    if source.len() > 65536
        || !source.is_ascii()
        || source.contains(['#', '\0', '\\'])
        || source.contains("//")
        || source.contains("/*")
    {
        return Err("invalid native shader source".into());
    }
    let mut loop_seen = false;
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
            result.push_str("wc_loop_guard++ < 32 && (");
        }
        if guard_end == Some(i) {
            result.push(')');
        }
        if !bytes[i].is_ascii_alphabetic() && bytes[i] != b'_' {
            result.push(bytes[i] as char);
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        result.push_str(match &source[start..i] {
            "lowp" | "mediump" | "highp" => "",
            "attribute" if vertex => "in",
            "varying" if vertex => "out",
            "varying" => "in",
            "gl_FragColor" if !vertex => "wc_frag_color",
            "texture2D" => "texture",
            "for" if !loop_seen && bounded_loop(&source[i..]) => {
                // 宿主独立计数，来宾即使在循环内修改原计数器也不能无限绘制。
                let mut semis = source[i..].match_indices(';');
                guard_start = Some(i + semis.next().ok_or("missing loop condition")?.0 + 1);
                guard_end = Some(i + semis.next().ok_or("missing loop update")?.0);
                loop_seen = true;
                "int wc_loop_guard=0; for"
            }
            "for" | "do" | "while" | "switch" | "layout" | "buffer" | "wc_loop_guard"
            | "wc_frag_color" | "in" | "out" | "inout" => {
                return Err("unsupported native GLSL token".into())
            }
            s if s.starts_with("gl_")
                && !matches!(
                    s,
                    "gl_Position" | "gl_PointSize" | "gl_FrontFacing" | "gl_FragCoord"
                ) =>
            {
                return Err("unsupported native GLSL built-in".into())
            }
            s => s,
        });
    }
    Ok(result)
}

impl Draw {
    fn max_index(&self, buffers: &[&[u8]]) -> Option<usize> {
        let Some(idx) = &self.indices else {
            return self
                .first
                .checked_add(self.count)?
                .checked_sub(1)?
                .try_into()
                .ok();
        };
        let data = buffers.get(idx.buffer)?;
        let start = usize::try_from(idx.offset).ok()?;
        let count = self.count as usize;
        match idx.kind {
            glow::UNSIGNED_BYTE => data
                .get(start..start + count)?
                .iter()
                .max()
                .copied()
                .map(usize::from),
            glow::UNSIGNED_SHORT if start.is_multiple_of(2) => data
                .get(start..start + count * 2)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| usize::from(u16::from_le_bytes(*c)))
                .max(),
            _ => None,
        }
    }

    // 在交给驱动前独立核对最后一次顶点与实例读取，不能信任来宾的属性或索引范围。
    pub fn validate(&self, buffers: &[&[u8]]) -> Result<(), String> {
        if !matches!(
            self.mode,
            glow::TRIANGLES | glow::TRIANGLE_STRIP | glow::TRIANGLE_FAN
        ) || self.first < 0
            || self.count < 1
            || self.instances < 1
            || i64::from(self.count) * i64::from(self.instances) > 4_194_304
            || self.attributes.len() > 16
            || self.uniforms.len() > 128
            || self.textures.len() > 8
            || !rect(self.viewport)
            || !self.scissor.is_none_or(rect)
            || !matches!(self.front_face, glow::CW | glow::CCW)
            || !matches!(
                self.cull_face,
                None | Some(glow::FRONT | glow::BACK | glow::FRONT_AND_BACK)
            )
            || self
                .depth_func
                .is_some_and(|f| !(glow::NEVER..=glow::ALWAYS).contains(&f))
            || self
                .blend
                .is_some_and(|b| b.iter().any(|v| !matches!(*v, 0 | 1 | 768..=775)))
        {
            return Err("invalid native draw state".into());
        }
        let last = self.max_index(buffers).ok_or("invalid element range")?;
        let mut slots = 0u32;
        let mut names = HashSet::new();
        for a in &self.attributes {
            if !name(&a.name)
                || !names.insert(&a.name)
                || a.location >= 16
                || slots & (1 << a.location) != 0
                || !(1..=4).contains(&a.size)
                || !(0..=255).contains(&a.stride)
                || a.offset < 0
                || !a.value.iter().all(|v| v.is_finite())
            {
                return Err("invalid native attribute".into());
            }
            slots |= 1 << a.location;
            let Some(index) = a.buffer else { continue };
            let data = buffers.get(index).ok_or("missing attribute buffer")?;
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
                || start + stride * element + width > data.len()
            {
                return Err("attribute outside buffer".into());
            }
        }
        let mut units = 0u32;
        for t in &self.textures {
            if t.unit >= 8
                || units & (1 << t.unit) != 0
                || !(1..=2048).contains(&t.width)
                || !(1..=2048).contains(&t.height)
                || !matches!(t.min, glow::NEAREST | glow::LINEAR)
                || !matches!(t.mag, glow::NEAREST | glow::LINEAR)
                || [t.wrap_s, t.wrap_t].iter().any(|v| {
                    !matches!(
                        *v,
                        glow::REPEAT | glow::MIRRORED_REPEAT | glow::CLAMP_TO_EDGE
                    )
                })
                || buffers
                    .get(t.buffer)
                    .is_none_or(|bytes| bytes.len() != (t.width * t.height * 4) as usize)
            {
                return Err("invalid native texture".into());
            }
            units |= 1 << t.unit;
        }
        for u in &self.uniforms {
            let width = match u.kind.as_str() {
                "float" | "int" | "bool" => 1,
                "vec2" => 2,
                "vec3" => 3,
                "vec4" => 4,
                "mat2" => 4,
                "mat3" => 9,
                "mat4" => 16,
                "sampler2D" if u.unit < 8 && units & (1 << u.unit) != 0 => 1,
                _ => return Err("unsupported uniform type or missing texture".into()),
            };
            if !name(&u.name)
                || !names.insert(&u.name)
                || u.data.is_empty()
                || u.data.len() > width * 128
                || u.data.len() % width != 0
                || !u.data.iter().all(|v| v.is_finite())
            {
                return Err("invalid native uniform".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn triangle() -> Box<Draw> {
        let Command::Draw(draw) = serde_json::from_value(json!({
            "op":"draw", "program":1, "mode":4, "count":3, "first":0,"instances":2,
            "indices":{"buffer":1,"type":5123,"offset":0},"depthRange":[0,1],
            "viewport":[0,0,4,4],"colorMask":[true,true,true,true],"frontFace":2305,"depthMask":true,
            "attributes":[{"name":"pos","location":0,"buffer":0,"size":2,"type":5126,
            "normalized":false,"stride":8,"offset":0,"divisor":0,"value":[0,0,0,1]}],
            "uniforms":[],"textures":[]
        })).unwrap() else { unreachable!() };
        draw
    }
    #[test]
    fn rejects_short_element_buffers_large_indices_and_instance_overruns() {
        let mut draw = triangle();
        let vertices = [0; 24];
        let valid = [0, 0, 1, 0, 2, 0];
        assert!(draw.validate(&[&vertices, &valid]).is_ok());
        assert!(draw.validate(&[&vertices, &valid[..5]]).is_err());
        assert!(draw.validate(&[&vertices, &[0, 0, 1, 0, 3, 0]]).is_err());
        draw.attributes[0].divisor = 2;
        draw.instances = 6;
        assert!(draw.validate(&[&vertices, &valid]).is_ok());
        draw.instances = 7;
        assert!(draw.validate(&[&vertices, &valid]).is_err());
        draw.attributes[0].offset = i32::MAX;
        assert!(draw.validate(&[&vertices, &valid]).is_err());
    }
    #[test]
    fn rejects_unbounded_control_and_invalid_texture_lengths() {
        assert!(desktop("void main(){while(true){}}", true).is_err());
        assert!(desktop("void main(){for(int i=0;i<1000;++i){}}", true).is_err());
        assert!(desktop("#version 410\nvoid main(){}", true).is_err());
        let mut draw = triangle();
        draw.textures.push(Texture {
            unit: 0,
            width: 1,
            height: 1,
            min: 9728,
            mag: 9728,
            wrap_s: 33071,
            wrap_t: 33071,
            buffer: 2,
        });
        assert!(draw.validate(&[&[0; 24], &[0; 6], &[0; 3]]).is_err());
        assert!(draw.validate(&[&[0; 24], &[0; 6], &[0; 4]]).is_ok());
    }
}

//! 零 JSON 热路径二进制 WebGL 命令缓冲区解码器，覆盖清屏、绘制与纹理区域更新。
//! 所有字段均按小端序严格边界检查解码，并复用 `Clear::valid` 与 `Draw::validate` 安全校验。

use super::packet::{Attribute, BufferRef, Clear, Draw, Indices, Texture};

pub(super) const MAGIC: u8 = b'W';
pub(super) const VERSION: u8 = 1;
pub(super) const OP_CLEAR: u8 = 1;
pub(super) const OP_DRAW: u8 = 2;
pub(super) const OP_PATCH: u8 = 3;

pub(super) const FLAG_HAS_INDICES: u8 = 1 << 0;
pub(super) const FLAG_HAS_SCISSOR: u8 = 1 << 1;
pub(super) const FLAG_HAS_DEPTH_FUNC: u8 = 1 << 2;
pub(super) const FLAG_DEPTH_MASK: u8 = 1 << 3;
pub(super) const FLAG_HAS_CULL_FACE: u8 = 1 << 4;
pub(super) const FLAG_HAS_BLEND: u8 = 1 << 5;

pub(super) enum BinaryCommand {
    Clear(Clear),
    Draw(Box<Draw>),
    Patch {
        id: u32,
        allocation: u64,
        version: u64,
        rect: [i32; 4],
    },
}

/// Driver reflection in the wire order supplied at link. No per-draw name copies.
#[derive(Default)]
pub(super) struct ProgramLayout {
    pub attributes: Vec<u32>,
    pub uniforms: Vec<(u32, usize)>, // GL type and scalar count, including arrays
    pub uniform_floats: usize,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let end = self.pos.checked_add(N).ok_or("binary command overflow")?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or("truncated binary command")?;
        self.pos = end;
        slice.try_into().map_err(|_| "binary read error".into())
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take::<2>()?))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take::<4>()?))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.take::<4>()?))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take::<8>()?))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take::<4>()?))
    }

    fn f64(&mut self) -> Result<f64, String> {
        Ok(f64::from_le_bytes(self.take::<8>()?))
    }

    fn i32x4(&mut self) -> Result<[i32; 4], String> {
        Ok([self.i32()?, self.i32()?, self.i32()?, self.i32()?])
    }

    fn u32x4(&mut self) -> Result<[u32; 4], String> {
        Ok([self.u32()?, self.u32()?, self.u32()?, self.u32()?])
    }

    fn f32x4(&mut self) -> Result<[f32; 4], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?])
    }

    fn flag(&mut self) -> Result<bool, String> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("invalid binary flag".into()),
        }
    }

    fn padding<const N: usize>(&mut self) -> Result<(), String> {
        if self.take::<N>()? != [0; N] {
            return Err("invalid binary padding".into());
        }
        Ok(())
    }

    fn upload(&mut self) -> Result<Option<usize>, String> {
        match self.i32()? {
            -1 => Ok(None),
            slot if (0..super::MAX_UPLOADS as i32).contains(&slot) => Ok(Some(slot as usize)),
            _ => Err("invalid binary upload slot".into()),
        }
    }

    fn buffer_ref(&mut self) -> Result<BufferRef, String> {
        let id = self.u32()?;
        let version = self.u64()?;
        if id == 0 || version == 0 {
            return Err("invalid binary buffer reference".into());
        }
        let upload = self.upload()?;
        Ok(BufferRef {
            id,
            version,
            upload,
        })
    }

    fn ensure_eof(&self) -> Result<(), String> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err("trailing bytes in binary command".into())
        }
    }
}

/// 解码单条二进制原生 WebGL 命令。
pub(super) fn decode<'a>(
    bytes: &[u8],
    lookup: impl FnOnce(u32) -> Option<&'a ProgramLayout>,
) -> Result<BinaryCommand, String> {
    if bytes.len() > 256 * 1024 {
        return Err("binary command budget exceeded".into());
    }
    let mut r = Reader::new(bytes);
    if r.u8()? != MAGIC || r.u8()? != VERSION {
        return Err("invalid binary command header".into());
    }
    let op = r.u8()?;
    // 零标记仍是默认画布；非零标记只携带当前上下文中的逻辑 ID，不接受 GL 名称。
    let target = match r.u8()? {
        0 => 0,
        1 => {
            let id = r.u32()?;
            if id == 0 {
                return Err("invalid offscreen target".into());
            }
            id
        }
        _ => return Err("invalid binary target flag".into()),
    };
    match op {
        OP_PATCH if target == 0 => {
            let id = r.u32()?;
            let allocation = r.u64()?;
            let version = r.u64()?;
            let rect = r.i32x4()?;
            r.ensure_eof()?;
            Ok(BinaryCommand::Patch {
                id,
                allocation,
                version,
                rect,
            })
        }
        OP_CLEAR => {
            let mask = r.u32()?;
            let color = r.f32x4()?;
            let depth = r.f32()?;
            let depth_mask = r.flag()?;
            let color_mask = [r.flag()?, r.flag()?, r.flag()?, r.flag()?];
            let has_scissor = r.flag()?;
            r.padding::<2>()?;
            let scissor = if has_scissor { Some(r.i32x4()?) } else { None };
            r.ensure_eof()?;
            Ok(BinaryCommand::Clear(Clear {
                target,
                mask,
                color,
                depth,
                depth_mask,
                color_mask,
                scissor,
            }))
        }
        OP_DRAW => {
            let program = r.u32()?;
            let layout = lookup(program).ok_or("unknown native program")?;
            let mode = r.u32()?;
            let first = r.i32()?;
            let count = r.i32()?;
            let instances = r.i32()?;
            let depth_range = [r.f64()?, r.f64()?];
            let viewport = r.i32x4()?;
            let flags = r.u8()?;
            let color_bits = r.u8()?;
            let attr_count = r.u8()? as usize;
            let tex_count = r.u8()? as usize;
            let uniform_count = r.u16()? as usize;
            r.padding::<2>()?;
            let front_face = r.u32()?;
            if flags & !0x3f != 0
                || color_bits & !0x0f != 0
                || attr_count != layout.attributes.len()
                || uniform_count != layout.uniforms.len()
                || attr_count > 16
                || uniform_count > 128
                || tex_count > 8
            {
                return Err("binary draw layout mismatch".into());
            }
            let color_mask = [
                color_bits & 1 != 0,
                color_bits & 2 != 0,
                color_bits & 4 != 0,
                color_bits & 8 != 0,
            ];
            let indices = if flags & FLAG_HAS_INDICES != 0 {
                let buffer = r.buffer_ref()?;
                let offset = r.i32()?;
                let kind = r.u32()?;
                Some(Indices {
                    buffer,
                    offset,
                    kind,
                })
            } else {
                None
            };
            let scissor = if flags & FLAG_HAS_SCISSOR != 0 {
                Some(r.i32x4()?)
            } else {
                None
            };
            let depth_func = if flags & FLAG_HAS_DEPTH_FUNC != 0 {
                Some(r.u32()?)
            } else {
                None
            };
            let depth_mask = flags & FLAG_DEPTH_MASK != 0;
            let cull_face = if flags & FLAG_HAS_CULL_FACE != 0 {
                Some(r.u32()?)
            } else {
                None
            };
            let blend = if flags & FLAG_HAS_BLEND != 0 {
                Some(r.u32x4()?)
            } else {
                None
            };
            let mut attributes = Vec::with_capacity(attr_count);
            for &location in &layout.attributes {
                if r.u32()? != location {
                    return Err("attribute binding mismatch".into());
                }
                let has_buf = r.flag()?;
                let size = r.u8()? as i32;
                let normalized = r.flag()?;
                r.padding::<1>()?;
                let kind = r.u32()?;
                let stride = r.i32()?;
                let offset = r.i32()?;
                let divisor = r.u32()?;
                let (buffer, value) = if has_buf {
                    (Some(r.buffer_ref()?), [0.0, 0.0, 0.0, 1.0])
                } else {
                    (None, r.f32x4()?)
                };
                attributes.push(Attribute {
                    location,
                    buffer,
                    size,
                    kind,
                    normalized,
                    stride,
                    offset,
                    divisor,
                    value,
                });
            }
            let mut textures = Vec::with_capacity(tex_count);
            for _ in 0..tex_count {
                let unit = r.u32()?;
                let id = r.u32()?;
                let alloc_version = r.u64()?;
                let data_version = r.u64()?;
                let upload = r.upload()?;
                let float = r.flag()?;
                r.padding::<3>()?;
                let width = r.i32()?;
                let height = r.i32()?;
                let min = r.u32()?;
                let mag = r.u32()?;
                let wrap_s = r.u32()?;
                let wrap_t = r.u32()?;
                textures.push(Texture {
                    unit,
                    id,
                    alloc_version,
                    data_version,
                    upload,
                    float,
                    width,
                    height,
                    min,
                    mag,
                    wrap_s,
                    wrap_t,
                });
            }
            if bytes.len() - r.pos != 4 * (uniform_count + layout.uniform_floats) {
                return Err("binary uniform payload size mismatch".into());
            }
            let mut uniforms = Vec::with_capacity(layout.uniform_floats);
            for &(kind, expected) in &layout.uniforms {
                let len = r.u16()? as usize;
                let unit = r.u8()? as u32;
                r.padding::<1>()?;
                if len != expected {
                    return Err("invalid binary uniform length".into());
                }
                if kind == glow::SAMPLER_2D && !textures.iter().any(|t| t.unit == unit) {
                    return Err("missing sampler texture".into());
                }
                for _ in 0..len {
                    let value = r.f32()?;
                    if !value.is_finite() {
                        return Err("invalid uniform value".into());
                    }
                    uniforms.push(if kind == glow::SAMPLER_2D {
                        unit as f32
                    } else {
                        value
                    });
                }
            }
            r.ensure_eof()?;
            Ok(BinaryCommand::Draw(Box::new(Draw {
                target,
                program,
                depth_range,
                mode,
                first,
                count,
                instances,
                indices,
                viewport,
                scissor,
                color_mask,
                depth_func,
                depth_mask,
                cull_face,
                front_face,
                blend,
                attributes,
                uniforms,
                textures,
            })))
        }
        _ => Err("unsupported binary command opcode".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(bytes: &[u8]) -> Result<BinaryCommand, String> {
        let layout = ProgramLayout {
            attributes: vec![0],
            uniforms: vec![(glow::FLOAT_VEC4, 4)],
            uniform_floats: 4,
        };
        super::decode(bytes, |id| (id == 1).then_some(&layout))
    }

    #[test]
    fn patch_requires_exact_shape_and_no_framebuffer() {
        let mut buf = vec![MAGIC, VERSION, OP_PATCH, 0];
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&9u64.to_le_bytes());
        buf.extend_from_slice(&(u32::MAX as u64 + 3).to_le_bytes());
        for n in [2i32, 3, 4, 5] {
            buf.extend_from_slice(&n.to_le_bytes());
        }
        let BinaryCommand::Patch {
            id,
            allocation,
            version,
            rect,
        } = decode(&buf).unwrap()
        else {
            panic!("expected texture patch");
        };
        assert_eq!(
            (id, allocation, version, rect),
            (1, 9, 4294967298, [2, 3, 4, 5])
        );
        for end in 0..buf.len() {
            assert!(decode(&buf[..end]).is_err());
        }
        buf.push(0);
        assert!(decode(&buf).is_err());
        buf.pop();
        buf[3] = 1;
        buf.splice(4..4, 1u32.to_le_bytes());
        assert!(decode(&buf).is_err());
    }

    #[test]
    fn decodes_clear_and_rejects_malformed_binary_packets() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&[MAGIC, VERSION, OP_CLEAR, 0]);
        buf.extend_from_slice(&glow::COLOR_BUFFER_BIT.to_le_bytes());
        for c in [0.25f32, 0.5, 0.75, 1.0] {
            buf.extend_from_slice(&c.to_le_bytes());
        }
        buf.extend_from_slice(&1.0f32.to_le_bytes());
        buf.extend_from_slice(&[1, 1, 1, 1, 1, 0, 0, 0]);
        let BinaryCommand::Clear(clear) = decode(&buf).unwrap() else {
            panic!("expected clear");
        };
        assert_eq!(clear.mask, glow::COLOR_BUFFER_BIT);
        assert_eq!(clear.color, [0.25, 0.5, 0.75, 1.0]);
        assert!(clear.valid());
        assert_eq!(clear.target, 0);
        let mut offscreen = buf.clone();
        offscreen[3] = 1;
        assert!(decode(&offscreen).is_err());
        offscreen.splice(4..4, 17u32.to_le_bytes());
        let BinaryCommand::Clear(clear) = decode(&offscreen).unwrap() else {
            panic!("expected offscreen clear");
        };
        assert_eq!(clear.target, 17);
        offscreen[4] = 0;
        assert!(decode(&offscreen).is_err());
        offscreen[3] = 2;
        assert!(decode(&offscreen).is_err());
        assert!(decode(&buf[..buf.len() - 1]).is_err());
        let mut bad_magic = buf.clone();
        bad_magic[0] = b'X';
        assert!(decode(&bad_magic).is_err());
    }

    #[test]
    fn decodes_draw_and_rejects_layout_mismatch() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&[MAGIC, VERSION, OP_DRAW, 0]);
        buf.extend_from_slice(&1u32.to_le_bytes()); // program
        buf.extend_from_slice(&glow::TRIANGLES.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes()); // first
        buf.extend_from_slice(&3i32.to_le_bytes()); // count
        buf.extend_from_slice(&1i32.to_le_bytes()); // instances
        buf.extend_from_slice(&0.0f64.to_le_bytes());
        buf.extend_from_slice(&1.0f64.to_le_bytes());
        for v in [0i32, 0, 4, 4] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.extend_from_slice(&[FLAG_DEPTH_MASK, 0x0f, 1, 0]); // flags, colorMask, attr=1, tex=0
        buf.extend_from_slice(&1u16.to_le_bytes()); // uniform=1
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&glow::CCW.to_le_bytes());
        // attr 0
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&[1, 2, 0, 0]); // hasBuf=1, size=2, norm=0
        buf.extend_from_slice(&glow::FLOAT.to_le_bytes());
        buf.extend_from_slice(&8i32.to_le_bytes());
        buf.extend_from_slice(&0i32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes()); // buf id
        buf.extend_from_slice(&1u64.to_le_bytes()); // buf version
        buf.extend_from_slice(&0i32.to_le_bytes()); // upload slot 0
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&[0, 0]);
        for f in [1.0f32, 0.0, 0.0, 1.0] {
            buf.extend_from_slice(&f.to_le_bytes());
        }
        let BinaryCommand::Draw(draw) = decode(&buf).unwrap() else {
            panic!("expected draw");
        };
        assert_eq!(draw.attributes[0].location, 0);
        assert_eq!(draw.uniforms, vec![1.0, 0.0, 0.0, 1.0]);
        for cut in 0..buf.len() {
            assert!(decode(&buf[..cut]).is_err(), "accepted truncation at {cut}");
        }
        for (offset, value) in [
            (56, 0x80), // unknown flags
            (57, 0x10), // reserved mask bit
            (58, 2),    // attribute count
            (59, 9),    // texture count
            (60, 2),    // uniform count
            (62, 1),    // reserved padding
            (68, 1),    // attribute location
            (72, 2),    // non-boolean buffer flag
            (92, 0),    // zero buffer ID
            (96, 0),    // zero version
            (104, 25),  // out-of-range upload slot
            (108, 3),   // uniform size mismatch
        ] {
            let mut bad = buf.clone();
            bad[offset] = value;
            assert!(decode(&bad).is_err(), "accepted invalid field at {offset}");
        }
        let mut trailing = buf.clone();
        trailing.push(0);
        assert!(decode(&trailing).is_err());
        assert!(decode(&vec![0; 256 * 1024 + 1]).is_err());
        // Unknown program rejected
        let mut bad_prog = buf.clone();
        bad_prog[4..8].copy_from_slice(&99u32.to_le_bytes());
        assert!(decode(&bad_prog).is_err());
    }
}

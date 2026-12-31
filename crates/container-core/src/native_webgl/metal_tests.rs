use super::super::{binary, packet::Command, Canvas, MetalFrame, PrewarmedSurface, Reply};
use glow::HasContext;
use objc2_metal::{MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLTexture, MTLTextureType};
use std::{cell::Cell, ptr::NonNull, rc::Rc};

#[test]
fn guest_commands_cannot_import_or_export_a_surface() {
    for packet in [
        r#"{"op":"resize","width":1,"height":1,"iosurface":1}"#,
        r#"{"op":"metalframe"}"#,
        r#"{"op":"enablemetalsurface"}"#,
    ] {
        assert!(serde_json::from_str::<Command>(packet).is_err());
    }
}

// Read the Metal view independently of WebGL's explicitly requested RGBA reads.
fn bgra(frame: &MetalFrame<'_>, x: usize, y: usize) -> [u8; 4] {
    let mut pixel = [0u8; 4];
    assert!(x < frame.width() as usize && y < frame.height() as usize);
    assert_eq!(frame.texture().pixelFormat(), MTLPixelFormat::BGRA8Unorm);
    let region = MTLRegion {
        origin: MTLOrigin { x, y, z: 0 },
        size: MTLSize {
            width: 1,
            height: 1,
            depth: 1,
        },
    };
    // SAFETY: one in-bounds BGRA8 pixel, and metal_frame has completed all GL writes.
    unsafe {
        frame.texture().getBytes_bytesPerRow_fromRegion_mipmapLevel(
            NonNull::from(&mut pixel).cast(),
            4,
            region,
            0,
        );
    }
    pixel
}

fn read(canvas: &mut Canvas, command: &str) -> Vec<u8> {
    let Reply::Pixels(bytes) = canvas.execute(command, &[]).unwrap() else {
        panic!("expected GL pixels");
    };
    bytes
}

// A single depth-tested red point centered on a one-pixel viewport.
fn point(canvas: &mut Canvas, program: u32, x: u32, y: u32) {
    let mut bytes = vec![binary::MAGIC, binary::VERSION, binary::OP_DRAW, 0];
    for v in [program, glow::POINTS, 0, 1, 1] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend(0f64.to_le_bytes());
    bytes.extend(1f64.to_le_bytes());
    for v in [x, y, 1, 1] {
        bytes.extend(v.to_le_bytes());
    }
    let flags = binary::FLAG_HAS_DEPTH_FUNC | binary::FLAG_DEPTH_MASK;
    bytes.extend([flags, 15, 0, 0, 0, 0, 0, 0]);
    bytes.extend(glow::CCW.to_le_bytes());
    bytes.extend(glow::LESS.to_le_bytes());
    canvas.execute_binary(&bytes, &[]).unwrap();
}

#[test]
#[ignore = "requires accelerated CGL and a Metal device"]
fn default_draws_alias_metal_across_fbo_switches_and_explicit_reads() {
    let live = Rc::new(Cell::new(0));
    let mut canvas = Canvas::open(&live, false, true).unwrap();
    assert!(!canvas.has_metal_surface());
    assert!(canvas.metal_frame().is_err());
    canvas.enable_metal_surface().unwrap();
    let resize = r#"{"op":"resize","width":3,"height":2}"#;
    canvas.execute(resize, &[]).unwrap();
    let link = r#"{"op":"link","bindings":{},
        "vertex":"void main(){gl_Position=vec4(0.0,0.0,0.0,1.0);gl_PointSize=1.0;}",
        "fragment":"void main(){gl_FragColor=vec4(1.0,0.0,0.0,1.0);}"}"#;
    let Reply::Shader(linked) = canvas.execute(link, &[]).unwrap() else {
        panic!("expected program");
    };
    let program = linked.unwrap()["id"].as_u64().unwrap() as u32;
    point(&mut canvas, program, 0, 0);
    let frame = canvas.metal_frame().unwrap();
    let texture = std::ptr::from_ref(frame.texture());
    assert_eq!((frame.width(), frame.height()), (3, 2));
    assert_eq!(frame.texture().textureType(), MTLTextureType::Type2D);
    let storage = frame.texture().iosurface().unwrap();
    let bound = &canvas.surface.attachments.metal.as_ref().unwrap().storage;
    assert_eq!(storage.id(), bound.id());
    assert_eq!(storage.pixel_format(), u32::from_be_bytes(*b"BGRA"));
    assert_eq!(storage.bytes_per_element(), 4);
    assert_eq!(bgra(&frame, 0, 0), [0, 0, 255, 255]);
    assert_eq!(bgra(&frame, 0, 1), [0; 4]);
    assert_eq!(canvas.reads, 0);

    let target = r#"{"op":"target","id":7,"color":{"id":1,"unit":0,
        "allocVersion":1,"dataVersion":1,"upload":0,"width":1,"height":1,
        "min":9728,"mag":9728,"wrapS":33071,"wrapT":33071}}"#;
    canvas.execute(target, &[&[0, 0, 255, 255]]).unwrap();
    assert_eq!(
        read(
            &mut canvas,
            r#"{"op":"readtarget","id":7,"rect":[0,0,1,1]}"#
        ),
        [0, 0, 255, 255]
    );
    assert!(canvas
        .execute(r#"{"op":"readtarget","id":7,"rect":[0,0,2,1]}"#, &[])
        .is_err());
    point(&mut canvas, program, 2, 1);
    canvas.enable_metal_surface().unwrap();
    let frame = canvas.metal_frame().unwrap();
    assert_eq!(texture, std::ptr::from_ref(frame.texture()));
    assert_eq!(bgra(&frame, 0, 0), [0, 0, 255, 255]);
    assert_eq!(bgra(&frame, 2, 1), [0, 0, 255, 255]);
    assert_eq!(canvas.reads, 1);
    assert_eq!(
        read(
            &mut canvas,
            r#"{"op":"readtarget","id":0,"rect":[2,1,1,1]}"#
        ),
        [255, 0, 0, 255]
    );
    let mut expected = [0; 24];
    expected[..4].copy_from_slice(&[255, 0, 0, 255]);
    expected[20..].copy_from_slice(&[255, 0, 0, 255]);
    assert_eq!(read(&mut canvas, r#"{"op":"read"}"#), expected);

    for invalid in [
        r#"{"op":"resize","width":0,"height":2}"#,
        r#"{"op":"resize","width":3,"height":2049}"#,
    ] {
        assert!(canvas.execute(invalid, &[]).is_err());
    }
    assert_eq!(bgra(&canvas.metal_frame().unwrap(), 2, 1), [0, 0, 255, 255]);
    canvas.execute(resize, &[]).unwrap();
    let frame = canvas.metal_frame().unwrap();
    assert_eq!(texture, std::ptr::from_ref(frame.texture()));
    assert_eq!(bgra(&frame, 2, 1), [0; 4]);
    point(&mut canvas, program, 2, 1);
    assert_eq!(bgra(&canvas.metal_frame().unwrap(), 2, 1), [0, 0, 255, 255]);

    let old = &canvas.surface.attachments;
    let (color, depth) = (old.color, old.depth);
    canvas
        .execute(r#"{"op":"resize","width":2,"height":3}"#, &[])
        .unwrap();
    let frame = canvas.metal_frame().unwrap();
    assert_eq!((frame.width(), frame.height()), (2, 3));
    assert_ne!(texture, std::ptr::from_ref(frame.texture()));
    assert_ne!(storage.id(), frame.texture().iosurface().unwrap().id());
    assert_eq!(bgra(&frame, 1, 2), [0; 4]);
    {
        let _guard = canvas.surface.current().unwrap();
        let gl = &canvas.surface.gl;
        unsafe {
            assert!(!gl.is_texture(color));
            assert!(!gl.is_renderbuffer(depth));
            // DEPTH_COMPONENT24 may be promoted to 32 bits by Apple GL.
            let bits = gl.get_framebuffer_attachment_parameter_i32(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::FRAMEBUFFER_ATTACHMENT_DEPTH_SIZE,
            );
            assert!(
                bits >= 24,
                "insufficient depth precision after resize: {bits}"
            );
        }
    }
    drop(canvas);
    assert_eq!(live.get(), 0);
}

#[test]
#[ignore = "requires accelerated CGL and a Metal device"]
fn prewarmed_msaa_resolves_the_whole_canvas_to_metal_before_readback() {
    let mut prewarm = PrewarmedSurface::spawn(true);
    let mut canvas =
        Canvas::open_with_prewarm(&Rc::default(), false, true, Some(&mut prewarm)).unwrap();
    canvas.enable_metal_surface().unwrap();
    let resize = r#"{"op":"resize","width":2,"height":2,"antialias":true,"stencil":true}"#;
    canvas.execute(resize, &[]).unwrap();
    {
        let _guard = canvas.surface.current().unwrap();
        let gl = &canvas.surface.gl;
        unsafe {
            assert_eq!(gl.get_parameter_i32(glow::SAMPLES), 4);
            assert_eq!(
                gl.get_framebuffer_attachment_parameter_i32(
                    glow::FRAMEBUFFER,
                    glow::STENCIL_ATTACHMENT,
                    glow::FRAMEBUFFER_ATTACHMENT_STENCIL_SIZE,
                ),
                8
            );
        }
    }

    // A scissored second clear must not clip the still-pending resolve of the first.
    let mut clear = vec![binary::MAGIC, binary::VERSION, binary::OP_CLEAR, 0];
    clear.extend((glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT).to_le_bytes());
    for value in [1.0f32, 0.0, 0.0, 1.0, 1.0] {
        clear.extend(value.to_le_bytes());
    }
    clear.extend([1, 1, 1, 1, 1, 0, 7, 255]);
    canvas.execute_binary(&clear, &[]).unwrap();
    clear[8..12].copy_from_slice(&0f32.to_le_bytes());
    clear[12..16].copy_from_slice(&1f32.to_le_bytes());
    clear[33] = 1;
    for value in [0i32, 0, 2, 1] {
        clear.extend(value.to_le_bytes());
    }
    canvas.execute_binary(&clear, &[]).unwrap();
    let frame = canvas.metal_frame().unwrap();
    assert_eq!(bgra(&frame, 0, 0), [0, 255, 0, 255]);
    assert_eq!(bgra(&frame, 0, 1), [0, 0, 255, 255]);
    assert_eq!(canvas.reads, 0);
    assert_eq!(
        read(
            &mut canvas,
            r#"{"op":"readtarget","id":0,"rect":[0,1,1,1]}"#
        ),
        [255, 0, 0, 255]
    );

    canvas.execute(resize, &[]).unwrap();
    assert_eq!(bgra(&canvas.metal_frame().unwrap(), 0, 1), [0; 4]);
    canvas
        .execute(r#"{"op":"resize","width":2,"height":2}"#, &[])
        .unwrap();
    canvas.execute_binary(&clear, &[]).unwrap();
    assert_eq!(bgra(&canvas.metal_frame().unwrap(), 0, 0), [0, 255, 0, 255]);
}

#[test]
#[ignore = "requires accelerated CGL and a Metal device"]
fn failed_shared_install_preserves_private_pixels_and_resize_can_downgrade() {
    let mut canvas = Canvas::open(&Rc::default(), false, true).unwrap();
    {
        let _guard = canvas.surface.current().unwrap();
        let gl = &canvas.surface.gl;
        unsafe {
            gl.clear_color(0.0, 1.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            // A GL name already bound as TEXTURE_2D cannot become a rectangle.
            gl.bind_texture(
                glow::TEXTURE_RECTANGLE,
                Some(canvas.surface.attachments.color),
            );
        }
    }
    assert!(canvas.enable_metal_surface().is_err());
    assert!(!canvas.has_metal_surface());
    assert_eq!(read(&mut canvas, r#"{"op":"read"}"#), [0, 255, 0, 255]);
    canvas.enable_metal_surface().unwrap();
    assert!(canvas.has_metal_surface());
    {
        let _guard = canvas.surface.current().unwrap();
        unsafe {
            canvas
                .surface
                .gl
                .bind_texture(glow::TEXTURE_2D, Some(canvas.surface.attachments.color));
        }
    }
    canvas
        .execute(r#"{"op":"resize","width":2,"height":1}"#, &[])
        .unwrap();
    assert!(!canvas.has_metal_surface());
    assert!(canvas.metal_frame().is_err());
    assert_eq!(read(&mut canvas, r#"{"op":"read"}"#), [0; 8]);
}

//! The only storage shared with the compositor is the default color attachment.
use objc2::{
    rc::{autoreleasepool, Retained},
    runtime::ProtocolObject,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained};
use objc2_io_surface::{
    kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth,
    IOSurfaceRef,
};
use objc2_metal::{
    MTLCreateSystemDefaultDevice, MTLDevice, MTLPixelFormat, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage,
};

pub(super) struct MetalSurface {
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    pub(super) storage: CFRetained<IOSurfaceRef>,
}

impl MetalSurface {
    pub(super) fn new((width, height): (i32, i32)) -> Result<Self, String> {
        autoreleasepool(|_| {
            let device = MTLCreateSystemDefaultDevice().ok_or("Metal device unavailable")?;
            // IOSurface computes the aligned row stride. Never publish a global surface ID.
            // SAFETY: These SDK keys all take CFNumber values; 'BGRA' is an OSType.
            let storage = unsafe {
                let properties = CFDictionary::from_slices(
                    &[
                        kIOSurfaceWidth,
                        kIOSurfaceHeight,
                        kIOSurfaceBytesPerElement,
                        kIOSurfacePixelFormat,
                    ],
                    &[
                        &*CFNumber::new_i32(width),
                        &*CFNumber::new_i32(height),
                        &*CFNumber::new_i32(4),
                        &*CFNumber::new_i32(i32::from_be_bytes(*b"BGRA")),
                    ],
                );
                IOSurfaceRef::new(properties.as_opaque())
            }
            .ok_or("IOSurface allocation failed")?;
            // SAFETY: The canvas bounds both dimensions to 1..=2048 before allocation.
            let descriptor = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    MTLPixelFormat::BGRA8Unorm,
                    width as usize,
                    height as usize,
                    false,
                )
            };
            descriptor.setUsage(MTLTextureUsage::ShaderRead);
            let texture = device
                .newTextureWithDescriptor_iosurface_plane(&descriptor, &storage, 0)
                .ok_or("Metal cannot import the canvas IOSurface")?;
            Ok(Self { texture, storage })
        })
    }
}

/// Read-only view of the synchronized WebGL drawing buffer. Metal row 0 is GL's bottom row.
/// Finish all GPU reads before releasing this borrow, including on presentation errors.
#[must_use]
pub struct MetalFrame<'a>(pub(super) &'a MetalSurface);

impl MetalFrame<'_> {
    /// Sample on the texture's device. Do not retain it for use after the frame.
    pub fn texture(&self) -> &ProtocolObject<dyn MTLTexture> {
        &self.0.texture
    }

    /// Drawing buffer width in pixels.
    pub fn width(&self) -> u32 {
        self.texture().width() as u32
    }

    /// Drawing buffer height in pixels.
    pub fn height(&self) -> u32 {
        self.texture().height() as u32
    }
}

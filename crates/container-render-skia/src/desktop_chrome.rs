//! Host chrome painted around a mini-program page on the desktop simulator.
//! Layout and hit testing stay in the simulator; this module only paints.

#[cfg(any(
    feature = "skia-gpu-gles",
    all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    )
))]
use super::images;
use super::{native_raster, NativeFonts, RenderError, RenderSnapshot, SkiaRenderer};
use skia_safe as skia;

/// Pixel paint description for the desktop navigation bar and tab bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopChromePaint {
    pub nav_height: u32,
    pub tab_height: u32,
    pub nav_background: [u8; 3],
    pub nav_front: [u8; 3],
    pub title: String,
    pub can_go_back: bool,
    pub tab_background: [u8; 3],
    pub tab_border: [u8; 3],
    pub tab_color: [u8; 3],
    pub tab_selected_color: [u8; 3],
    pub tabs: Vec<DesktopChromeTab>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopChromeTab {
    pub text: String,
    pub selected: bool,
}

impl DesktopChromePaint {
    pub fn extra_height(&self) -> u32 {
        self.nav_height.saturating_add(self.tab_height)
    }

    pub fn is_empty(&self) -> bool {
        self.nav_height == 0 && self.tab_height == 0
    }
}

fn parse_rgb_paint(color: [u8; 3]) -> skia::Paint {
    let mut paint = skia::Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(skia::Color::from_rgb(color[0], color[1], color[2]));
    paint
}

fn measure_text(text: &str, size: f32, fonts: &mut NativeFonts) -> f32 {
    let paint = skia::Paint::default();
    let mut width = 0.0;
    for character in text.chars() {
        if let Some(font) = fonts.for_character(character, size) {
            let mut encoded = [0; 4];
            width += font
                .measure_str(character.encode_utf8(&mut encoded), Some(&paint))
                .0;
        } else {
            width += size * 0.75;
        }
    }
    width
}

pub(crate) fn paint_desktop_chrome(
    canvas: &skia::Canvas,
    width: u32,
    height: u32,
    chrome: &DesktopChromePaint,
    fonts: &mut NativeFonts,
) {
    if chrome.nav_height > 0 {
        let nav_h = chrome.nav_height.min(height) as f32;
        canvas.draw_rect(
            skia::Rect::from_xywh(0.0, 0.0, width as f32, nav_h),
            &parse_rgb_paint(chrome.nav_background),
        );
        let front = parse_rgb_paint(chrome.nav_front);
        let title_size = (nav_h * 0.38).clamp(12.0, 18.0);
        if chrome.can_go_back {
            let cx = nav_h * 0.42;
            let cy = nav_h * 0.50;
            let arm = nav_h * 0.16;
            let mut stroke = front.clone();
            stroke.set_style(skia::PaintStyle::Stroke);
            stroke.set_stroke_width((nav_h * 0.06).max(1.5));
            stroke.set_stroke_cap(skia::PaintCap::Round);
            canvas.draw_line((cx + arm, cy - arm), (cx - arm * 0.2, cy), &stroke);
            canvas.draw_line((cx - arm * 0.2, cy), (cx + arm, cy + arm), &stroke);
        }
        let title_width = measure_text(&chrome.title, title_size, fonts);
        let title_x = ((width as f32 - title_width) * 0.5).max(nav_h * 0.7);
        native_raster::draw_native_text(
            canvas,
            &chrome.title,
            (title_x, nav_h * 0.64),
            title_size,
            fonts,
            &front,
        );
    }
    if chrome.tab_height > 0 && !chrome.tabs.is_empty() {
        let tab_h = chrome.tab_height.min(height) as f32;
        let top = height.saturating_sub(chrome.tab_height) as f32;
        canvas.draw_rect(
            skia::Rect::from_xywh(0.0, top, width as f32, tab_h),
            &parse_rgb_paint(chrome.tab_background),
        );
        canvas.draw_rect(
            skia::Rect::from_xywh(0.0, top, width as f32, 1.0_f32.max(tab_h * 0.02)),
            &parse_rgb_paint(chrome.tab_border),
        );
        let slot = width as f32 / chrome.tabs.len() as f32;
        let label_size = (tab_h * 0.28).clamp(10.0, 13.0);
        for (index, tab) in chrome.tabs.iter().enumerate() {
            let color = if tab.selected {
                chrome.tab_selected_color
            } else {
                chrome.tab_color
            };
            let paint = parse_rgb_paint(color);
            let text_width = measure_text(&tab.text, label_size, fonts);
            let x = slot * index as f32 + ((slot - text_width) * 0.5).max(4.0);
            native_raster::draw_native_text(
                canvas,
                &tab.text,
                (x, top + tab_h * 0.62),
                label_size,
                fonts,
                &paint,
            );
        }
    }
}

/// Composite a page snapshot with navigation and tab chrome.
pub fn composite_snapshot_with_chrome(
    snapshot: &RenderSnapshot,
    chrome: &DesktopChromePaint,
) -> Result<RenderSnapshot, RenderError> {
    if chrome.is_empty() {
        return Ok(snapshot.clone());
    }
    if snapshot.width == 0 || snapshot.height == 0 {
        return Err(RenderError::InvalidViewport);
    }
    let height = snapshot
        .height
        .checked_add(chrome.extra_height())
        .ok_or(RenderError::InvalidViewport)?;
    let mut surface = skia::surfaces::raster_n32_premul((snapshot.width as i32, height as i32))
        .ok_or(RenderError::Unsupported("desktop-chrome-raster"))?;
    {
        let canvas = surface.canvas();
        canvas.clear(skia::Color::BLACK);
        let mut fonts = NativeFonts::new();
        paint_desktop_chrome(canvas, snapshot.width, height, chrome, &mut fonts);
        let info = skia::ImageInfo::new(
            (snapshot.width as i32, snapshot.height as i32),
            skia::ColorType::RGBA8888,
            skia::AlphaType::Premul,
            None,
        );
        if let Some(image) = skia::images::raster_from_data(
            &info,
            skia::Data::new_copy(&snapshot.pixels),
            snapshot.stride as usize,
        ) {
            canvas.draw_image(
                image,
                (0.0, chrome.nav_height as f32),
                Some(&skia::Paint::default()),
            );
        } else {
            return Err(RenderError::Unsupported("desktop-chrome-page-image"));
        }
    }
    native_raster::readback_native(&mut surface, snapshot.frame_id, snapshot.width, height)
}

/// Paint chrome at the edges and scale the page into the remaining band.
/// Desktop windows can be shorter than the logical page plus chrome.
pub fn composite_snapshot_fitted(
    snapshot: &RenderSnapshot,
    chrome: &DesktopChromePaint,
    width: u32,
    height: u32,
) -> Result<RenderSnapshot, RenderError> {
    if width == 0 || height == 0 {
        return Err(RenderError::InvalidViewport);
    }
    let extra = chrome.extra_height().min(height.saturating_sub(1));
    let page_height = height.saturating_sub(extra).max(1);
    let mut fitted = chrome.clone();
    if extra < chrome.extra_height() && chrome.extra_height() > 0 {
        let nav = (u64::from(chrome.nav_height) * u64::from(extra)
            / u64::from(chrome.extra_height())) as u32;
        fitted.nav_height = nav;
        fitted.tab_height = extra.saturating_sub(nav);
    }
    let mut surface = skia::surfaces::raster_n32_premul((width as i32, height as i32))
        .ok_or(RenderError::Unsupported("desktop-chrome-raster"))?;
    {
        let canvas = surface.canvas();
        canvas.clear(skia::Color::WHITE);
        let mut fonts = NativeFonts::new();
        paint_desktop_chrome(canvas, width, height, &fitted, &mut fonts);
        let info = skia::ImageInfo::new(
            (snapshot.width as i32, snapshot.height as i32),
            skia::ColorType::RGBA8888,
            skia::AlphaType::Premul,
            None,
        );
        let Some(image) = skia::images::raster_from_data(
            &info,
            skia::Data::new_copy(&snapshot.pixels),
            snapshot.stride as usize,
        ) else {
            return Err(RenderError::Unsupported("desktop-chrome-page-image"));
        };
        let dest = skia::Rect::from_xywh(
            0.0,
            fitted.nav_height as f32,
            width as f32,
            page_height as f32,
        );
        canvas.draw_image_rect(&image, None, dest, &skia::Paint::default());
    }
    native_raster::readback_native(&mut surface, snapshot.frame_id, width, height)
}

impl SkiaRenderer {
    #[cfg(any(
        feature = "skia-gpu-gles",
        all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        )
    ))]
    fn draw_page_and_chrome(
        canvas: &skia::Canvas,
        width: u32,
        height: u32,
        chrome: &DesktopChromePaint,
        frame: &super::RenderFrame,
        fonts: &mut NativeFonts,
        images: &std::collections::BTreeMap<String, images::NativeImage>,
    ) -> Result<(), RenderError> {
        let page_height = height
            .checked_sub(chrome.extra_height())
            .filter(|value| *value > 0)
            .ok_or(RenderError::InvalidViewport)?;
        canvas.clear(skia::Color::BLACK);
        paint_desktop_chrome(canvas, width, height, chrome, fonts);
        Self::draw_frame_into_rect(
            canvas,
            frame,
            0,
            chrome.nav_height,
            width,
            page_height,
            fonts,
            images,
        )
    }

    /// Present the last frame into a Metal texture, leaving bands for chrome.
    ///
    /// # Safety
    ///
    /// Same requirements as [`Self::render_last_frame_to_metal_texture`].
    #[cfg(all(
        feature = "skia-gpu-metal",
        any(target_os = "macos", target_os = "ios")
    ))]
    pub unsafe fn render_last_frame_to_metal_texture_with_chrome(
        &mut self,
        texture: *const std::ffi::c_void,
        width: u32,
        height: u32,
        chrome: &DesktopChromePaint,
    ) -> Result<(), RenderError> {
        if chrome.is_empty() {
            return unsafe { self.render_last_frame_to_metal_texture(texture, width, height) };
        }
        if self.page_render_mode == super::PageRenderMode::ExternalFrame {
            return Err(RenderError::Unsupported("external-frame-gpu-owner"));
        }
        if texture.is_null() || width == 0 || height == 0 {
            return Err(RenderError::Unsupported("skia-gpu-metal-texture"));
        }
        if width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(RenderError::InvalidViewport);
        }
        let frame = self
            .software_fallback
            .last_frame
            .clone()
            .ok_or(RenderError::Unsupported("desktop-chrome-frame"))?;
        images::validate(&frame)?;
        let prepared = images::prepare_native(&frame.images, &self.native_images)?;
        let context = self
            .metal_context
            .as_mut()
            .ok_or(RenderError::Unsupported("skia-gpu-metal-context"))?;
        let device_id = self
            .metal_device_id
            .ok_or(RenderError::Unsupported("skia-gpu-metal-context"))?;
        unsafe { super::metal_target::validate(texture, width, height, device_id)? };
        let texture_info = skia::gpu::mtl::TextureInfo::new(texture as skia::gpu::mtl::Handle);
        let target = skia::gpu::backend_render_targets::make_mtl(
            (width as i32, height as i32),
            &texture_info,
        );
        let mut surface = skia::gpu::surfaces::wrap_backend_render_target(
            context,
            &target,
            skia::gpu::SurfaceOrigin::TopLeft,
            skia::ColorType::BGRA8888,
            None,
            None,
        )
        .ok_or(RenderError::Unsupported("skia-gpu-metal-surface"))?;
        Self::draw_page_and_chrome(
            surface.canvas(),
            width,
            height,
            chrome,
            &frame,
            &mut self.canvas.native_fonts,
            &prepared,
        )?;
        context
            .flush_and_submit()
            .map_err(|_| RenderError::Unsupported("skia-gpu-metal-submit"))?;
        drop(surface);
        self.metal_surface_attached = true;
        Ok(())
    }

    /// Present the last frame into a GLES framebuffer, leaving bands for chrome.
    #[cfg(feature = "skia-gpu-gles")]
    pub fn render_last_frame_to_gles_framebuffer_with_chrome(
        &mut self,
        framebuffer: u32,
        width: u32,
        height: u32,
        chrome: &DesktopChromePaint,
    ) -> Result<(), RenderError> {
        if chrome.is_empty() {
            return self.render_last_frame_to_gles_framebuffer(framebuffer, width, height);
        }
        if self.page_render_mode == super::PageRenderMode::ExternalFrame {
            return Err(RenderError::Unsupported("external-frame-gpu-owner"));
        }
        if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(RenderError::InvalidViewport);
        }
        let frame = self
            .software_fallback
            .last_frame
            .clone()
            .ok_or(RenderError::Unsupported("desktop-chrome-frame"))?;
        images::validate(&frame)?;
        let prepared = images::prepare_native(&frame.images, &self.native_images)?;
        let context = self
            .gl_context
            .as_mut()
            .ok_or(RenderError::Unsupported("skia-gpu-gles-context"))?;
        let info = skia::gpu::gl::FramebufferInfo {
            fboid: framebuffer,
            format: skia::gpu::gl::Format::RGBA8.into(),
            ..Default::default()
        };
        let target =
            skia::gpu::backend_render_targets::make_gl((width as i32, height as i32), 0, 0, info);
        let mut surface = skia::gpu::surfaces::wrap_backend_render_target(
            context,
            &target,
            skia::gpu::SurfaceOrigin::BottomLeft,
            skia::ColorType::RGBA8888,
            None,
            None,
        )
        .ok_or(RenderError::Unsupported("skia-gpu-gles-surface"))?;
        Self::draw_page_and_chrome(
            surface.canvas(),
            width,
            height,
            chrome,
            &frame,
            &mut self.canvas.native_fonts,
            &prepared,
        )?;
        context
            .flush_and_submit()
            .map_err(|_| RenderError::Unsupported("skia-gpu-gles-submit"))?;
        drop(surface);
        self.gl_surface_attached = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_snapshot() -> RenderSnapshot {
        let width = 8;
        let height = 6;
        let stride = width * 4;
        let mut pixels = vec![0; (stride * height) as usize];
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[10, 20, 30, 255]);
        }
        RenderSnapshot {
            frame_id: 7,
            width,
            height,
            stride,
            format: "rgba8-premultiplied".into(),
            pixels,
        }
    }

    #[test]
    fn composite_adds_nav_and_tab_bands_without_recoloring_the_page() {
        let chrome = DesktopChromePaint {
            nav_height: 4,
            tab_height: 3,
            nav_background: [255, 255, 255],
            nav_front: [0, 0, 0],
            title: "Home".into(),
            can_go_back: true,
            tab_background: [240, 240, 240],
            tab_border: [200, 200, 200],
            tab_color: [80, 80, 80],
            tab_selected_color: [20, 120, 60],
            tabs: vec![
                DesktopChromeTab {
                    text: "Home".into(),
                    selected: true,
                },
                DesktopChromeTab {
                    text: "Mine".into(),
                    selected: false,
                },
            ],
        };
        let composed = composite_snapshot_with_chrome(&page_snapshot(), &chrome).unwrap();
        assert_eq!(composed.width, 8);
        assert_eq!(composed.height, 13);
        let page = &composed.pixels[(4 * composed.stride) as usize..][..4];
        assert_eq!(page, &[10, 20, 30, 255]);
        let nav = &composed.pixels[..3];
        assert_ne!(nav, &[10, 20, 30]);
    }
}

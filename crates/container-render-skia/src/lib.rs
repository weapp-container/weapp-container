//! Rendering contracts shared by every container host.
//!
//! The default build intentionally uses a deterministic software command sink.  The
//! `skia-backend` feature reserves the Skia raster integration point without pulling
//! platform SDKs into ordinary CI builds.

pub use container_core::selector::SelectorError;
use container_core::selector::{
    query as query_selector, CompiledSelectorList, SelectorNodeRef, SelectorTree,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::Instant;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use web_time::Instant;
mod border;
#[cfg(test)]
mod canvas_affine_tests;
mod canvas_arcto;
#[cfg(test)]
mod canvas_arcto_tests;
mod canvas_batch;
mod canvas_clip;
mod canvas_image;
mod canvas_service;
mod owned_canvas;
pub use owned_canvas::{CanvasOwnerKey, MAX_OWNED_CANVASES, MAX_OWNED_CANVAS_BYTES};
#[cfg(any(not(feature = "skia-backend"), test))]
mod canvas_stroke;
pub use canvas_service::CanvasService;
mod density;
mod flow;
pub use density::{AcceptedDensityRepaint, PreparedDensityRepaint};
mod images;
mod native_components;
#[cfg(feature = "skia-backend")]
mod native_raster;
mod page_frame;
mod paint;
pub use page_frame::{
    AcceptedPageFrame, PageFrameTargetPolicy, PreparedPageFrame, PreparedRenderTarget,
};
#[cfg(test)]
mod paint_tests;
use border::BorderGeometry;
pub use border::{BorderSide, BorderStyle, BoxSizing};
#[cfg(any(not(feature = "skia-backend"), test))]
use canvas_batch::{PreparedCanvasBatch, PreparedCanvasCommand};
pub use flow::{
    AlignContent, AlignItems, FlexWrap, FlowEdges, FlowStyle, FormattingContext, JustifyContent,
    LayoutLength,
};
pub use images::{
    ImageGeometry, ImageMode, ImageResource, RenderImage, MAX_FRAME_IMAGES, MAX_FRAME_IMAGE_BYTES,
    MAX_IMAGE_BYTES, MAX_IMAGE_DIMENSION, MAX_IMAGE_ID_BYTES, MAX_IMAGE_PIXELS,
};
mod compositing;
mod scroll;
mod text;
mod transforms;
pub use compositing::{MAX_COMPOSITING_LAYER_BYTES, MAX_COMPOSITING_LAYER_DEPTH};
pub use paint::{MAX_PAINT_DEPTH, MAX_PAINT_NODES, MAX_PAINT_PATH_ENTRIES};
#[cfg(all(
    feature = "skia-gpu-metal",
    any(target_os = "macos", target_os = "ios")
))]
use std::ffi::c_void;
#[cfg(feature = "skia-backend")]
use text::NativeTextMeasurer;
use text::{layout_text, measure_with_measurer, FallbackTextMeasurer, TextMeasurer};
pub use text::{
    measure_styled_text, GlyphPosition, LineHeight, PortableFontData, PortableFontIdentity,
    PortableFontProfile, TextAlign, TextFlowBreak, TextFlowLine, TextFlowPlan, TextFlowStyle,
    TextLayout, TextMeasurement, TextSourceSpan, TextStyle, WhiteSpace, WordBreak,
    MAX_PORTABLE_FONT_BYTES,
};

#[cfg(feature = "skia-backend")]
use skia_safe as skia;
#[cfg(feature = "skia-backend")]
mod fonts;
#[cfg(feature = "skia-backend")]
use fonts::NativeFonts;
#[cfg(feature = "skia-backend")]
pub use fonts::{NativeFontData, NativeFontInfo};

include!("scene.rs");

include!("layout.rs");

include!("render_frame.rs");

include!("software_renderer.rs");

include!("canvas_raster.rs");

include!("canvas_replay.rs");

#[cfg(all(
    feature = "skia-gpu-metal",
    any(target_os = "macos", target_os = "ios")
))]
mod metal_target;

include!("skia_renderer_types.rs");

include!("lib_modules/renderer_setup.rs");
include!("lib_modules/renderer_surfaces.rs");
#[cfg(feature = "skia-backend")]
mod desktop_chrome;
#[cfg(feature = "skia-backend")]
pub use desktop_chrome::{
    composite_snapshot_fitted, composite_snapshot_with_chrome, DesktopChromePaint, DesktopChromeTab,
};

fn fallback_glyph(character: char) -> [u8; 7] {
    // The fallback deliberately covers the ASCII alphabet/digits commonly
    // used by fixtures. Unknown glyphs remain legible as a boxed marker.
    match character.to_ascii_uppercase() {
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b00001, 0b00001, 0b11110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b11100,
        ],
        _ => [
            0b11111, 0b10001, 0b10101, 0b10001, 0b10101, 0b10001, 0b11111,
        ],
    }
}

impl Default for SkiaRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer for SkiaRenderer {
    fn backend_name(&self) -> &'static str {
        if self.page_render_mode == PageRenderMode::ExternalFrame {
            return "external-frame-export";
        }
        #[cfg(all(
            feature = "skia-gpu-metal",
            any(target_os = "macos", target_os = "ios")
        ))]
        if self.metal_surface_attached {
            return "skia-gpu-metal";
        }
        #[cfg(feature = "skia-gpu-gles")]
        if self.gl_surface_attached {
            return "skia-gpu-gles";
        }
        Self::configured_backend_name(self.page_render_mode)
    }

    fn commit(&mut self, frame: RenderFrame) -> Result<(), RenderError> {
        let accepted = self
            .prepare_page_frame(frame, PageFrameTargetPolicy::Legacy)?
            .accept();
        drop(accepted);
        Ok(())
    }

    fn last_frame(&self) -> Option<&RenderFrame> {
        self.software_fallback.last_frame()
    }

    fn has_gpu_surface(&self) -> bool {
        SkiaRenderer::has_gpu_surface(self)
    }
}

#[cfg(test)]
#[path = "render_surface_tests.rs"]
mod tests;

#[cfg(test)]
mod visibility_tests;

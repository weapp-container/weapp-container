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
mod canvas_paint;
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
mod progress;
mod scroll;
mod slider;
mod text;
mod transforms;
pub use compositing::{MAX_COMPOSITING_LAYER_BYTES, MAX_COMPOSITING_LAYER_DEPTH};
pub use paint::{MAX_PAINT_DEPTH, MAX_PAINT_NODES, MAX_PAINT_PATH_ENTRIES};
pub use slider::Slider;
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
#[cfg(feature = "skia-backend")]
mod offscreen_text;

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
    // Five bits per row, leftmost pixel first. Both rasterizers advance
    // one cell for whitespace and handle line breaks separately.
    match character.to_ascii_uppercase() {
        c if c.is_whitespace() => [0; 7],
        '!' => [4, 4, 4, 4, 4, 0, 4],
        '"' => [10, 10, 10, 0, 0, 0, 0],
        '#' => [10, 10, 31, 10, 31, 10, 10],
        '$' => [4, 15, 20, 14, 5, 30, 4],
        '%' => [24, 25, 2, 4, 8, 19, 3],
        '&' => [12, 18, 20, 8, 21, 18, 13],
        '\'' => [4, 4, 8, 0, 0, 0, 0],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '*' => [0, 4, 21, 14, 21, 4, 0],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        ',' => [0, 0, 0, 0, 4, 4, 8],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '.' => [0, 0, 0, 0, 0, 6, 6],
        '/' => [1, 1, 2, 4, 8, 16, 16],
        ':' => [0, 6, 6, 0, 6, 6, 0],
        ';' => [0, 6, 6, 0, 4, 4, 8],
        '<' => [2, 4, 8, 16, 8, 4, 2],
        '=' => [0, 0, 31, 0, 31, 0, 0],
        '>' => [8, 4, 2, 1, 2, 4, 8],
        '?' => [14, 17, 1, 2, 4, 0, 4],
        '@' => [14, 17, 23, 21, 23, 16, 14],
        '[' => [14, 8, 8, 8, 8, 8, 14],
        '\\' => [16, 16, 8, 4, 2, 1, 1],
        ']' => [14, 2, 2, 2, 2, 2, 14],
        '^' => [4, 10, 17, 0, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '`' => [8, 4, 2, 0, 0, 0, 0],
        '{' => [3, 4, 4, 8, 4, 4, 3],
        '|' => [4, 4, 4, 4, 4, 4, 4],
        '}' => [24, 4, 4, 2, 4, 4, 24],
        '~' => [0, 0, 9, 22, 0, 0, 0],
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 28],
        _ => [31, 17, 21, 17, 21, 17, 31],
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

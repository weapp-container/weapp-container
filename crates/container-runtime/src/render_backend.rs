//! Skia page preparation and acceptance on the runtime owner thread.
//!
//! This backend does not evaluate View code, own page/presentation authority or
//! run ready/effects. A prepared frame owns all decoded-cache changes until the
//! existing renderer accepts that exact frame. Browser DOM transactions keep
//! their raw CSS/geometry path and never call this module's materializer.

use super::{
    apply_render_declarations, images, render_bridge_error, resolve_render_color_inheritance,
    style_compositing, style_flex, style_stacking, style_text, style_transforms, style_visibility,
    styles, BrowserPageInput, PreparedAnimations, PreparedViewDocument, RenderResources,
    SessionError, ViewRenderInputs,
};
use super::owned_canvas::CanvasPresentation;
use container_bridge::{BridgeError, BridgeErrorCode};
use container_ir::{
    resolve_wxss_style_for_node_with_inline, ContainerManifestV1, ViewDocument, WxssIr,
    WxssSelectorNode,
};
use container_render_skia::{
    AcceptedPageFrame, BoxSizing, CanvasFrame, CanvasService,
    PageFrameTargetPolicy, PageRenderMode, PreparedPageFrame, PreparedRenderTarget, Rect,
    RenderError, RenderFrame, RenderNode, RenderSnapshot, RenderTargetSize, Renderer, SkiaRenderer,
    ValidatedPageRenderMode, ValidatedPageRenderTarget,
};
use std::cell::{Cell, OnceCell};
use std::sync::Arc;

mod animation;
mod document;

/// Canvas state exists independently until explicit page/legacy use moves it
/// into the renderer. Passive reads and Canvas draws never construct a page
/// object. Once present, the current renderer is the only authoritative owner.
pub(super) struct LazySkiaRenderer {
    mode: ValidatedPageRenderMode,
    pre_page_canvas: Cell<CanvasService>,
    pending_target: Cell<Option<ValidatedPageRenderTarget>>,
    renderer: OnceCell<SkiaRenderer>,
}

include!("render_backend_modules/lazy_skia_renderer_implementation.rs");

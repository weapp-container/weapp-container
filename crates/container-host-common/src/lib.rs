//! Shared host-side session boundary.
//!
//! Native and browser hosts receive bridge messages through different FFI
//! mechanisms, but they must all enforce the same manifest validation,
//! protocol negotiation and batch semantics.  This crate keeps that policy in
//! one place.  The JSON methods are deliberately batch oriented so JNI,
//! Swift/Objective-C, ArkTS and WASM bindings can exchange one serialized
//! envelope without crossing the FFI boundary once per node or event.

use container_bridge::{op, BridgeBatch, BridgeEnvelope, BridgeError};
use container_core::LifecycleState;
use container_ir::{BrowserGeometryBatch, PresentationKey, ViewDocument};
#[cfg(test)]
use container_render_skia::Renderer;
use container_render_skia::{Rect, RenderError, RenderSnapshot, RenderTargetSize, SkiaRenderer};
use container_runtime::{
    AcceptedPageObservation, HostWindowMetrics, NetworkType, PageRenderStatus, Session,
    SessionConfig, SessionError,
};
use serde_json::json;
#[cfg(all(
    feature = "skia-gpu-metal",
    any(target_os = "macos", target_os = "ios")
))]
use std::ffi::c_void;
use std::marker::PhantomData;
use thiserror::Error;

/// A byte buffer returned across one of the native host FFI boundaries.
///
/// The allocation is owned by the caller after a successful operation and
/// must be released with the matching host's `*_buffer_free` function.  A
/// pointer/length pair keeps the C ABI stable for JNI, Swift/Objective-C and
/// ArkTS/N-API without exposing Rust's `Vec` layout.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FfiBuffer {
    pub data: *mut u8,
    pub len: usize,
}

include!("lib_modules/ffi_buffer_implementation_ffi_input.rs");
include!("lib_modules/host_session_implementation_from_manifest_json.rs");

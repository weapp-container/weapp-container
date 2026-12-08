//! V8 integration boundary.
//!
//! The default build is deliberately a metadata-only stub. Enabling the
//! `v8-native` feature links the pinned `v8` (rusty_v8) provider and runs
//! modules in an actual isolate. The two modes are intentionally explicit:
//! no host can silently turn a requested V8 runtime into a different engine.

#[allow(unused_macros)]
macro_rules! include_guest_source {
    ($path:literal) => {
        include_str!(concat!(env!("OUT_DIR"), "/container-core/src/", $path))
    };
}

#[allow(unused_macros)]
macro_rules! include_engine_source {
    ($path:literal) => {
        include_str!(concat!(env!("OUT_DIR"), "/container-engine-v8/src/bootstrap/", $path))
    };
}

use std::fmt;
#[cfg(feature = "v8-native")]
use std::time::Instant as TurnSchedulerInstant;

mod view;
pub use view::V8ViewEngine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineMode {
    Stub,
    V8,
    Unavailable,
}

#[cfg(feature = "v8-native")]
const MINI_PROGRAM_BOOTSTRAP: &str = concat!(
    include_engine_source!("bootstrap_runtime.js"),
    "\n",
    include_engine_source!("bootstrap_observers.js"),
    "\n",
    include_engine_source!("bootstrap_components.js"),
);

/// Whether this crate was compiled with the real rusty_v8 provider. Hosts can
/// use this at startup when deciding whether a manifest requesting V8 is
/// admissible; the value is compile-time and never reports a stub as native.
pub const fn native_provider_compiled() -> bool {
    cfg!(feature = "v8-native")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V8Config {
    pub heap_limit_bytes: Option<usize>,
}

include!("lib_modules/default_implementation_default.rs");
include!("lib_modules/v8_engine_implementation_buffer_url_store.rs");
include!("lib_modules/container_core_implementation_install_api_delivery_provider.rs");
include!("lib_modules/map_core_error.rs");

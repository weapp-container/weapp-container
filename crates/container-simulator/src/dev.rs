//! Development supervisor for the Weapp Container simulator.
//!
//! Only explicit successful-build receipts authorize packing an immutable
//! compiler snapshot. Packer processes are polled without blocking the shared
//! surface/runtime loop, and own their temporary files until publication.

use crate::{
    DevReloadKind, Simulator, SimulatorConfig, SimulatorError, SimulatorReport, TraceRetention,
};
use container_bridge::BridgeBatch;
use container_core::EngineKind;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use crate::browser_dev_runtime_preparation::{
    BrowserRuntimePreparation, BrowserRuntimePrepared, BrowserRuntimeResource,
};
use crate::browser_dev_runtime_preparation::{BrowserRuntimePreparationOwner, PreparationUpdate};
use crate::owned_process::OwnedProcess;
#[path = "dev_managed_source.rs"]
mod managed_source;
use managed_source::ManagedSourceBuild;
#[path = "dev_browser_stage.rs"]
mod browser_stage;
pub use browser_stage::{
    BrowserStageId, BrowserStagePoll, BrowserStageResource, BrowserStageStart,
};

include!("dev_support/dev_error_support.rs");
include!("dev_support/resolve_source_app_json_support.rs");

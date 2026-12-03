//! One owned, finite Node artifact job. This layer never starts an AppService,
//! browser, server or Cargo, and successful exit grants no publication authority.
//!
//! The caller supplies an immutable trusted tool snapshot, reserves aggregate
//! disk/memory capacity before spawn, and validates the returned static receipt
//! against the coordinator ticket before its immediate source barrier.

use crate::browser_dev_read::read_exact_snapshot;
use crate::owned_process::OwnedProcess;
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

include!("browser_dev_artifact_job_modules/max_request_bytes.rs");
include!("browser_dev_artifact_job_modules/drop_implementation_drop.rs");

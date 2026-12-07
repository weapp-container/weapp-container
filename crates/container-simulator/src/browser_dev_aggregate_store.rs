//! Managed admission for the supervisor's runtime, source and stage jobs.
//!
//! This store owns resources, not HTTP, coordinator state or CLI activation.
//! Calls that spawn, poll, capture, shut down or remove files belong on the
//! serialized artifact lane, never a socket turn or a shared surface mutex.
//! The fixed charges below are LOGICAL policy reservations, not allocator,
//! serde, Node RSS, or filesystem quota guarantees. See README.md.

use crate::browser_dev_artifact_job::{
    ArtifactConstructionError, ArtifactFiles, ArtifactJob, ArtifactJobCompletion,
    ArtifactJobConfig, ArtifactJobError,
};
use crate::browser_dev_coordinator::RuntimePins;
use crate::browser_dev_runtime_receipt::{
    PendingRuntimeReceipt, ProducerExpected, ReceiptError, RuntimeBody, RuntimeBundleRenderer,
    StaticRuntimeReceipt,
};
use serde_json::Value;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[path = "browser_dev_source_credit.rs"]
mod source_credit;
#[path = "browser_dev_stage_store.rs"]
mod stage_store;
pub(crate) use source_credit::{
    CreditStatus, PackSourceInput, PackStart, PortableInputLease, SourceInputLease,
    SourceStartRejection, SourceStep,
};
pub(crate) use stage_store::{StageBodyLease, StageStartInput, StageStartRejection};

#[path = "browser_dev_runtime_input.rs"]
mod runtime_input;
pub(crate) use runtime_input::RuntimeInputLease;

include!("browser_dev_aggregate_store_modules/mib.rs");
include!(
    "browser_dev_aggregate_store_modules/static_runtime_store_implementation_with_source_policy.rs"
);

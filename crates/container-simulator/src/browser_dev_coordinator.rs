//! Pure coordination of the existing browser Worker owner, never a runtime.
//!
//! This module has no filesystem, clock, process, socket, timer or UI calls.
//! The owner loop must run DevSupervisor::check_portable_publication immediately
//! before minting each PublicationApproval, and must deliver its diagnostics.
//! Browser receipts are correlation-checked browser reports, not verified GPU,
//! pixels, runtime conformance, performance or device evidence.

use crate::dev::{PortablePackReport, PortablePublicationCheck};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

include!("browser_dev_coordinator_modules/browser_dev_version.rs");
include!("browser_dev_coordinator_modules/browser_dev_coordinator_implementation.rs");

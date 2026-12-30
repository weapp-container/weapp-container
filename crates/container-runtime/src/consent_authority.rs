//! Shared, native-only disclosure admission and consent revocation barriers.
//!
//! The mutex protects only bookkeeping. A permit, never a mutex guard, crosses
//! an engine turn. JSON fences are descriptions, not authority-bearing handles.
use crate::{HostAccount, Instant, TrustedApplication};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::{BTreeMap, BTreeSet},
    str::FromStr,
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::Duration,
};

include!("consent_authority_modules/limit.rs");
include!("consent_authority_modules/native_consent_authority.rs");
include!("consent_authority_modules/begin_revocation_locked.rs");

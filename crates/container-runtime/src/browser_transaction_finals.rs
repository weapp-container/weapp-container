//! Exact, bounded finals for the negotiated browser transaction protocol.
//!
//! One cache belongs to one native session/presenter owner. Reserve before the
//! outer engine turn (including storage synchronization) can execute JavaScript.
//! Only `seal_complete_turn` after that turn and its failure-effect drain may
//! publish a replayable final. Dropping a reservation leaves a pending tombstone;
//! an interrupted or ambiguous operation never becomes executable again.
//!
//! There is no soft eviction. The caller must extract the epoch from the
//! runtime-issued wire binding and check it against the native input lifetime;
//! it must never relabel an old request with the current epoch. Only an actual
//! hard lifetime advance may call `retire_epoch`. A retired epoch stays rejected,
//! even if an old final or request arrives after its entries have been released.
use container_bridge::{BridgeBatch, BridgeEnvelope, BridgeError, BridgeErrorCode, EnvelopeKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::sync::Arc;

include!("browser_transaction_finals_modules/max_fingerprint_depth.rs");

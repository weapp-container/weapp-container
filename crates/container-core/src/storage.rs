//! Atomic session storage with a shared, logical JavaScript byte accountant.
//!
//! The accounting contract charges canonical JSON payloads and `[key,payload]`
//! entries. It is a container policy, not a measured WeChat serialization
//! algorithm or the physical size of a persisted snapshot. Encryption and
//! lossless transport of lone UTF16 surrogates belong to other boundaries.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

/// Lossless top-level storage state, including JavaScript `undefined`.
#[derive(Clone, Debug, PartialEq)]
pub enum StorageValue {
    Json(Value),
    Undefined,
}

impl StorageValue {
    pub fn as_ref(&self) -> StorageValueRef<'_> {
        match self {
            Self::Json(value) => StorageValueRef::Json(value),
            Self::Undefined => StorageValueRef::Undefined,
        }
    }

    fn into_legacy_value(self) -> Value {
        match self {
            Self::Json(value) => value,
            Self::Undefined => Value::Null,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StorageValueRef<'a> {
    Json(&'a Value),
    Undefined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageLimits {
    pub max_value_bytes: u64,
    pub max_total_bytes: u64,
}

impl StorageLimits {
    pub const WECHAT_PLAIN: Self = Self {
        max_value_bytes: 1_048_576,
        max_total_bytes: 10_485_760,
    };
}

impl Default for StorageLimits {
    fn default() -> Self {
        Self::WECHAT_PLAIN
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StorageUsage {
    pub entry_bytes: u64,
    pub key_count: usize,
}

impl StorageUsage {
    pub fn current_size_kib(self) -> u64 {
        self.entry_bytes.div_ceil(1024)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StorageQuotaStatus {
    pub over_total_limit: bool,
    pub oversized_key_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageEntryUsage {
    pub value_bytes: u64,
    pub entry_bytes: u64,
}

impl StorageEntryUsage {
    /// Measure logical canonical JSON bytes without materializing another JSON
    /// copy. Undefined is charged as the null placeholder, but stays typed.
    pub fn measure(key: &str, value: StorageValueRef<'_>) -> Result<Self, StorageError> {
        validate_key(key)?;
        let value_bytes = match value {
            StorageValueRef::Json(value) => canonical_value_size(value)?,
            StorageValueRef::Undefined => 4,
        };
        let entry_bytes = checked_add(checked_add(json_string_size(key)?, value_bytes)?, 3)?;
        Ok(Self {
            value_bytes,
            entry_bytes,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StorageMutation {
    Set { key: String, value: StorageValue },
    Remove { key: String },
    Clear,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StorageReceipt {
    Set {
        key: String,
        previous: Option<StorageValue>,
    },
    Remove {
        key: String,
        previous: Option<StorageValue>,
    },
    Clear {
        removed: usize,
    },
}

/// Opaque process-local freshness identity. It is never serialized or used as
/// authorization for guest effects. Numeric revisions alone can collide after
/// replacing a whole store, cloning it, or wrapping the revision counter.
#[derive(Clone)]
pub struct StorageStamp(Arc<()>);

impl StorageStamp {
    fn fresh() -> Self {
        Self(Arc::new(()))
    }
}

impl PartialEq for StorageStamp {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for StorageStamp {}

impl fmt::Debug for StorageStamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StorageStamp(..)")
    }
}

#[derive(Debug)]
pub struct StorageCommit {
    pub revision_before: u64,
    pub revision_after: u64,
    pub mutated: bool,
    /// Receipts preserve input order, including ineffective removes/clears.
    pub receipts: Vec<StorageReceipt>,
    pub usage: StorageUsage,
    pub stamp: StorageStamp,
}

#[derive(Debug)]
enum PreparedMutation {
    Set {
        key: String,
        value: StorageValue,
        usage: StorageEntryUsage,
    },
    Remove {
        key: String,
    },
    Clear,
}

/// Owned, fully validated operations prepared against one exact live state.
/// Private fields prevent callers from bypassing validation. Runtime must
/// authenticate its guest ledger separately before preparing a transaction.
#[derive(Debug)]
pub struct PreparedStorageTransaction {
    base_stamp: StorageStamp,
    operations: Vec<PreparedMutation>,
    usage: StorageUsage,
    oversized_key_count: usize,
    mutated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageRestorePolicy {
    /// Keep old over-quota data readable and permit writes that do not grow its
    /// total debt. Every newly set value still obeys the per-value limit.
    PreserveLegacy,
    EnforceQuotas,
}

/// Backwards-compatible plaintext snapshot. Undefined entries use null
/// placeholders. Derived byte counters and process-local stamps are omitted.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StorageSnapshot {
    pub values: BTreeMap<String, Value>,
    #[serde(rename = "undefinedKeys", default)]
    pub undefined_keys: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    EmptyKey,
    ValueQuotaExceeded {
        key: String,
        actual_bytes: u64,
        limit_bytes: u64,
    },
    TotalQuotaExceeded {
        actual_bytes: u64,
        limit_bytes: u64,
    },
    SizeOverflow,
    InvalidNumber,
    StaleTransaction,
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyKey => f.write_str("storage key cannot be empty"),
            Self::ValueQuotaExceeded {
                key,
                actual_bytes,
                limit_bytes,
            } => write!(
                f,
                "storage value for {key:?} uses {actual_bytes} bytes, exceeding {limit_bytes}"
            ),
            Self::TotalQuotaExceeded {
                actual_bytes,
                limit_bytes,
            } => write!(
                f,
                "storage uses {actual_bytes} bytes, exceeding {limit_bytes}"
            ),
            Self::SizeOverflow => f.write_str("storage byte accounting overflow"),
            Self::InvalidNumber => f.write_str("storage number is not a finite JavaScript number"),
            Self::StaleTransaction => {
                f.write_str("storage transaction was prepared against stale state")
            }
        }
    }
}

impl std::error::Error for StorageError {}

/// Session-scoped storage. Hosts can persist the existing snapshot format;
/// quota caches are rebuilt on restore instead of trusting persisted counters.
#[derive(Debug)]
pub struct MemoryStorage {
    values: BTreeMap<String, Value>,
    undefined_keys: BTreeSet<String>,
    entry_sizes: BTreeMap<String, StorageEntryUsage>,
    usage: StorageUsage,
    oversized_key_count: usize,
    limits: StorageLimits,
    revision: u64,
    stamp: StorageStamp,
}

impl Default for MemoryStorage {
    fn default() -> Self {
        Self::with_limits(StorageLimits::default())
    }
}

impl Clone for MemoryStorage {
    fn clone(&self) -> Self {
        Self {
            values: self.values.clone(),
            undefined_keys: self.undefined_keys.clone(),
            entry_sizes: self.entry_sizes.clone(),
            usage: self.usage,
            oversized_key_count: self.oversized_key_count,
            limits: self.limits,
            revision: self.revision,
            stamp: StorageStamp::fresh(),
        }
    }
}

impl PartialEq for MemoryStorage {
    fn eq(&self, other: &Self) -> bool {
        self.values == other.values && self.undefined_keys == other.undefined_keys
    }
}

impl MemoryStorage {
    pub fn with_limits(limits: StorageLimits) -> Self {
        Self {
            values: BTreeMap::new(),
            undefined_keys: BTreeSet::new(),
            entry_sizes: BTreeMap::new(),
            usage: StorageUsage::default(),
            oversized_key_count: 0,
            limits,
            revision: 0,
            stamp: StorageStamp::fresh(),
        }
    }

    /// Kept for existing hosts. New freshness comparisons should use stamp().
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn stamp(&self) -> StorageStamp {
        self.stamp.clone()
    }

    pub fn limits(&self) -> StorageLimits {
        self.limits
    }

    pub fn usage(&self) -> StorageUsage {
        self.usage
    }

    pub fn quota_status(&self) -> StorageQuotaStatus {
        StorageQuotaStatus {
            over_total_limit: self.usage.entry_bytes > self.limits.max_total_bytes,
            oversized_key_count: self.oversized_key_count,
        }
    }

    pub fn entry_usage(&self, key: &str) -> Option<StorageEntryUsage> {
        self.entry_sizes.get(key).copied()
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    pub fn get_cloned(&self, key: &str) -> Option<Value> {
        self.values.get(key).cloned()
    }

    pub fn is_undefined(&self, key: &str) -> bool {
        self.undefined_keys.contains(key)
    }

    pub fn value(&self, key: &str) -> Option<StorageValueRef<'_>> {
        self.values.get(key).map(|value| {
            if self.is_undefined(key) {
                StorageValueRef::Undefined
            } else {
                StorageValueRef::Json(value)
            }
        })
    }

    pub fn set(
        &mut self,
        key: impl Into<String>,
        value: Value,
    ) -> Result<Option<Value>, StorageError> {
        self.set_value(key.into(), StorageValue::Json(value))
    }

    pub fn set_undefined(&mut self, key: impl Into<String>) -> Result<Option<Value>, StorageError> {
        self.set_value(key.into(), StorageValue::Undefined)
    }

    fn set_value(
        &mut self,
        key: String,
        value: StorageValue,
    ) -> Result<Option<Value>, StorageError> {
        let commit = self.apply_transaction(vec![StorageMutation::Set { key, value }])?;
        match commit.receipts.into_iter().next() {
            Some(StorageReceipt::Set { previous, .. }) => {
                Ok(previous.map(StorageValue::into_legacy_value))
            }
            _ => unreachable!("one set produces one set receipt"),
        }
    }

    pub fn remove(&mut self, key: &str) -> Option<Value> {
        // Existing infallible callers accept blank/missing removal as a no-op.
        if key.trim().is_empty() {
            return None;
        }
        let commit = self
            .apply_transaction(vec![StorageMutation::Remove { key: key.into() }])
            .expect("removing a valid key cannot increase storage usage");
        match commit.receipts.into_iter().next() {
            Some(StorageReceipt::Remove { previous, .. }) => {
                previous.map(StorageValue::into_legacy_value)
            }
            _ => unreachable!("one remove produces one remove receipt"),
        }
    }

    pub fn clear(&mut self) -> usize {
        let commit = self
            .apply_transaction(vec![StorageMutation::Clear])
            .expect("clearing storage cannot increase storage usage");
        match commit.receipts.into_iter().next() {
            Some(StorageReceipt::Clear { removed }) => removed,
            _ => unreachable!("one clear produces one clear receipt"),
        }
    }

    /// Validation and quota simulation do not mutate live state. Only metadata
    /// for touched keys is overlaid; existing JSON values are not cloned.
    pub fn prepare_transaction(
        &self,
        operations: Vec<StorageMutation>,
    ) -> Result<PreparedStorageTransaction, StorageError> {
        let mut overlay = BTreeMap::<String, Option<StorageEntryUsage>>::new();
        let mut cleared = false;
        let mut usage = self.usage;
        let mut oversized_key_count = self.oversized_key_count;
        let mut prepared = Vec::with_capacity(operations.len());
        let mut mutated = false;
        for operation in operations {
            match operation {
                StorageMutation::Set { key, value } => {
                    validate_key(&key)?;
                    let measured = StorageEntryUsage::measure(&key, value.as_ref())?;
                    self.check_value_quota(&key, measured)?;
                    let previous = overlay_usage(&overlay, cleared, &self.entry_sizes, &key);
                    if let Some(previous) = previous {
                        usage.entry_bytes -= previous.entry_bytes;
                        oversized_key_count -=
                            usize::from(previous.value_bytes > self.limits.max_value_bytes);
                    } else {
                        usage.key_count = usage
                            .key_count
                            .checked_add(1)
                            .ok_or(StorageError::SizeOverflow)?;
                    }
                    usage.entry_bytes = checked_add(usage.entry_bytes, measured.entry_bytes)?;
                    overlay.insert(key.clone(), Some(measured));
                    prepared.push(PreparedMutation::Set {
                        key,
                        value,
                        usage: measured,
                    });
                    mutated = true;
                }
                StorageMutation::Remove { key } => {
                    validate_key(&key)?;
                    if let Some(previous) =
                        overlay_usage(&overlay, cleared, &self.entry_sizes, &key)
                    {
                        usage.entry_bytes -= previous.entry_bytes;
                        usage.key_count -= 1;
                        oversized_key_count -=
                            usize::from(previous.value_bytes > self.limits.max_value_bytes);
                        mutated = true;
                    }
                    overlay.insert(key.clone(), None);
                    prepared.push(PreparedMutation::Remove { key });
                }
                StorageMutation::Clear => {
                    mutated |= usage.key_count != 0;
                    usage = StorageUsage::default();
                    oversized_key_count = 0;
                    overlay.clear();
                    cleared = true;
                    prepared.push(PreparedMutation::Clear);
                }
            }
        }
        // Preserve an imported legacy overage without allowing it to grow.
        let total_ceiling = self.limits.max_total_bytes.max(self.usage.entry_bytes);
        if usage.entry_bytes > total_ceiling {
            return Err(StorageError::TotalQuotaExceeded {
                actual_bytes: usage.entry_bytes,
                limit_bytes: total_ceiling,
            });
        }
        Ok(PreparedStorageTransaction {
            base_stamp: self.stamp(),
            operations: prepared,
            usage,
            oversized_key_count,
            mutated,
        })
    }

    /// After the initial stamp check publication has no ordinary error path,
    /// serialization, guest callback or quota check. A process allocator abort
    /// is outside the recovery guarantees of this in-memory transaction.
    pub fn commit_transaction(
        &mut self,
        prepared: PreparedStorageTransaction,
    ) -> Result<StorageCommit, StorageError> {
        if self.stamp != prepared.base_stamp {
            return Err(StorageError::StaleTransaction);
        }
        let revision_before = self.revision;
        let next_stamp = if prepared.mutated {
            StorageStamp::fresh()
        } else {
            self.stamp()
        };
        let mut receipts = Vec::with_capacity(prepared.operations.len());
        for operation in prepared.operations {
            match operation {
                PreparedMutation::Set { key, value, usage } => {
                    let was_undefined = self.undefined_keys.remove(&key);
                    let undefined = matches!(value, StorageValue::Undefined);
                    let previous = self.values.insert(key.clone(), value.into_legacy_value());
                    if undefined {
                        self.undefined_keys.insert(key.clone());
                    }
                    self.entry_sizes.insert(key.clone(), usage);
                    receipts.push(StorageReceipt::Set {
                        key,
                        previous: typed_previous(previous, was_undefined),
                    });
                }
                PreparedMutation::Remove { key } => {
                    let was_undefined = self.undefined_keys.remove(&key);
                    let previous = self.values.remove(&key);
                    self.entry_sizes.remove(&key);
                    receipts.push(StorageReceipt::Remove {
                        key,
                        previous: typed_previous(previous, was_undefined),
                    });
                }
                PreparedMutation::Clear => {
                    let removed = self.values.len();
                    self.values.clear();
                    self.undefined_keys.clear();
                    self.entry_sizes.clear();
                    receipts.push(StorageReceipt::Clear { removed });
                }
            }
        }
        self.usage = prepared.usage;
        self.oversized_key_count = prepared.oversized_key_count;
        if prepared.mutated {
            self.revision = self.revision.wrapping_add(1);
        }
        self.stamp = next_stamp;
        Ok(StorageCommit {
            revision_before,
            revision_after: self.revision,
            mutated: prepared.mutated,
            receipts,
            usage: self.usage,
            stamp: self.stamp(),
        })
    }

    pub fn apply_transaction(
        &mut self,
        operations: Vec<StorageMutation>,
    ) -> Result<StorageCommit, StorageError> {
        let prepared = self.prepare_transaction(operations)?;
        self.commit_transaction(prepared)
    }

    /// Legacy JSON snapshot with null placeholders for undefined entries.
    pub fn snapshot(&self) -> BTreeMap<String, Value> {
        self.values.clone()
    }

    pub fn snapshot_state(&self) -> StorageSnapshot {
        StorageSnapshot {
            values: self.values.clone(),
            undefined_keys: self.undefined_keys.clone(),
        }
    }

    pub fn restore_state(&mut self, state: StorageSnapshot) -> Result<(), StorageError> {
        self.restore_state_with_policy(state, StorageRestorePolicy::PreserveLegacy)
    }

    pub fn restore(&mut self, values: BTreeMap<String, Value>) -> Result<(), StorageError> {
        self.restore_state(StorageSnapshot {
            values,
            undefined_keys: BTreeSet::new(),
        })
    }

    /// Normalize and measure an entire snapshot before replacing live state.
    /// Default restores preserve old over-quota data instead of truncating it
    /// or preventing an existing application's startup/reload.
    pub fn restore_state_with_policy(
        &mut self,
        mut state: StorageSnapshot,
        policy: StorageRestorePolicy,
    ) -> Result<(), StorageError> {
        for key in state.values.keys().chain(state.undefined_keys.iter()) {
            validate_key(key)?;
        }
        for key in &state.undefined_keys {
            state.values.insert(key.clone(), Value::Null);
        }
        let mut entry_sizes = BTreeMap::new();
        let mut usage = StorageUsage {
            entry_bytes: 0,
            key_count: state.values.len(),
        };
        let mut oversized_key_count = 0;
        for (key, value) in &state.values {
            let value = if state.undefined_keys.contains(key) {
                StorageValueRef::Undefined
            } else {
                StorageValueRef::Json(value)
            };
            let measured = StorageEntryUsage::measure(key, value)?;
            oversized_key_count += usize::from(measured.value_bytes > self.limits.max_value_bytes);
            if policy == StorageRestorePolicy::EnforceQuotas {
                self.check_value_quota(key, measured)?;
            }
            usage.entry_bytes = checked_add(usage.entry_bytes, measured.entry_bytes)?;
            entry_sizes.insert(key.clone(), measured);
        }
        if policy == StorageRestorePolicy::EnforceQuotas
            && usage.entry_bytes > self.limits.max_total_bytes
        {
            return Err(StorageError::TotalQuotaExceeded {
                actual_bytes: usage.entry_bytes,
                limit_bytes: self.limits.max_total_bytes,
            });
        }
        let stamp = StorageStamp::fresh();
        self.values = state.values;
        self.undefined_keys = state.undefined_keys;
        self.entry_sizes = entry_sizes;
        self.usage = usage;
        self.oversized_key_count = oversized_key_count;
        self.revision = self.revision.wrapping_add(1);
        self.stamp = stamp;
        Ok(())
    }

    fn check_value_quota(&self, key: &str, usage: StorageEntryUsage) -> Result<(), StorageError> {
        if usage.value_bytes > self.limits.max_value_bytes {
            return Err(StorageError::ValueQuotaExceeded {
                key: key.into(),
                actual_bytes: usage.value_bytes,
                limit_bytes: self.limits.max_value_bytes,
            });
        }
        Ok(())
    }
}

fn overlay_usage(
    overlay: &BTreeMap<String, Option<StorageEntryUsage>>,
    cleared: bool,
    stored: &BTreeMap<String, StorageEntryUsage>,
    key: &str,
) -> Option<StorageEntryUsage> {
    match overlay.get(key) {
        Some(value) => *value,
        None if cleared => None,
        None => stored.get(key).copied(),
    }
}

fn typed_previous(value: Option<Value>, undefined: bool) -> Option<StorageValue> {
    value.map(|value| {
        if undefined {
            StorageValue::Undefined
        } else {
            StorageValue::Json(value)
        }
    })
}

fn validate_key(key: &str) -> Result<(), StorageError> {
    if key.trim().is_empty() {
        Err(StorageError::EmptyKey)
    } else {
        Ok(())
    }
}

fn checked_add(left: u64, right: u64) -> Result<u64, StorageError> {
    left.checked_add(right).ok_or(StorageError::SizeOverflow)
}

fn count(value: usize) -> Result<u64, StorageError> {
    u64::try_from(value).map_err(|_| StorageError::SizeOverflow)
}

fn json_string_size(text: &str) -> Result<u64, StorageError> {
    let mut size = 2; // opening and closing quotes
    for character in text.chars() {
        let bytes = match character {
            '"' | '\\' | '\u{08}' | '\t' | '\n' | '\u{0c}' | '\r' => 2,
            '\u{00}'..='\u{1f}' => 6,
            _ => character.len_utf8() as u64,
        };
        size = checked_add(size, bytes)?;
    }
    Ok(size)
}

/// Counts canonical JSON bytes iteratively. Key ordering cannot change byte
/// length, so this avoids sorting/materializing objects or recursing on the
/// Rust stack. Numbers use a dedicated ECMAScript formatter, not Rust Display.
fn canonical_value_size(root: &Value) -> Result<u64, StorageError> {
    let mut pending = vec![root];
    let mut size = 0;
    let mut numbers = ryu_js::Buffer::new();
    while let Some(value) = pending.pop() {
        let bytes = match value {
            Value::Null => 4,
            Value::Bool(true) => 4,
            Value::Bool(false) => 5,
            Value::Number(number) => {
                let number = number
                    .as_f64()
                    .filter(|number| number.is_finite())
                    .ok_or(StorageError::InvalidNumber)?;
                count(numbers.format_finite(number).len())?
            }
            Value::String(text) => json_string_size(text)?,
            Value::Array(values) => {
                pending.extend(values.iter());
                checked_add(2, count(values.len().saturating_sub(1))?)?
            }
            Value::Object(values) => {
                let mut bytes = checked_add(2, count(values.len().saturating_sub(1))?)?;
                for (key, value) in values {
                    bytes = checked_add(bytes, checked_add(json_string_size(key)?, 1)?)?;
                    pending.push(value);
                }
                bytes
            }
        };
        size = checked_add(size, bytes)?;
    }
    Ok(size)
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;

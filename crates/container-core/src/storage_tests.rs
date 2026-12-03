use super::*;
use serde_json::json;

fn set(key: &str, value: Value) -> StorageMutation {
    StorageMutation::Set {
        key: key.into(),
        value: StorageValue::Json(value),
    }
}

fn remove(key: &str) -> StorageMutation {
    StorageMutation::Remove { key: key.into() }
}

fn small_store(value: u64, total: u64) -> MemoryStorage {
    MemoryStorage::with_limits(StorageLimits {
        max_value_bytes: value,
        max_total_bytes: total,
    })
}

fn assert_unchanged(
    store: &MemoryStorage,
    snapshot: &StorageSnapshot,
    usage: StorageUsage,
    revision: u64,
    stamp: &StorageStamp,
) {
    assert_eq!(&store.snapshot_state(), snapshot);
    assert_eq!(store.usage(), usage);
    assert_eq!(store.revision(), revision);
    assert_eq!(&store.stamp(), stamp);
}

#[test]
fn canonical_accounting_matches_ecmascript_numbers_utf8_and_json_structure() {
    let cases = [
        (json!(null), 4),
        (json!(false), 5),
        (json!(""), 2),
        (json!("é"), 4),
        (json!("😀"), 6),
        (json!("\n"), 4),
        (json!("\0"), 8),
        (json!("\"\\"), 6),
        (json!("\u{2028}\u{2029}"), 8),
        (json!(1), 1),
        (json!(1.0), 1),
        (json!(-0.0), 1),
        (json!(1e20), 21),
        (json!(1e21), 5),
        (json!(1e-6), 8),
        (json!(1e-7), 4),
        (json!([1.0, null, "é"]), 13),
        (json!({"😀": [false, 1.0]}), 18),
        (json!(u64::MAX), 20),
    ];
    for (value, expected) in cases {
        let measured = StorageEntryUsage::measure("k", StorageValueRef::Json(&value)).unwrap();
        assert_eq!(measured.value_bytes, expected, "{value:?}");
        assert_eq!(measured.entry_bytes, expected + 6, "{value:?}");
    }
    assert_eq!(
        StorageEntryUsage::measure("é", StorageValueRef::Undefined).unwrap(),
        StorageEntryUsage {
            value_bytes: 4,
            entry_bytes: 11,
        }
    );
}

#[test]
fn canonical_number_decoding_preserves_javascript_bits_and_quota_bytes() {
    // These are JS JSON.stringify outputs. serde_json's approximate
    // float parser changed their bits; the second then cost an extra byte.
    for (encoded, bits) in [
        ("1.9430538399282263e-44", 0x36dbbb70e036180fu64),
        ("4.501222173364241e-13", 0x3d5facae56160c35u64),
    ] {
        let value: Value = serde_json::from_str(encoded).unwrap();
        assert_eq!(value.as_f64().unwrap().to_bits(), bits);
        let usage = StorageEntryUsage::measure("number", StorageValueRef::Json(&value)).unwrap();
        assert_eq!(usage.value_bytes, encoded.len() as u64);
    }
}

#[test]
fn typed_receipts_and_legacy_returns_keep_undefined_null_and_absent_distinct() {
    let mut store = MemoryStorage::default();
    assert_eq!(store.set_undefined("u").unwrap(), None);
    assert_eq!(store.value("u"), Some(StorageValueRef::Undefined));
    assert_eq!(store.value("missing"), None);
    assert_eq!(store.get("u"), Some(&Value::Null));
    assert_eq!(store.set("u", Value::Null).unwrap(), Some(Value::Null));
    assert_eq!(store.value("u"), Some(StorageValueRef::Json(&Value::Null)));
    let commit = store
        .apply_transaction(vec![
            StorageMutation::Set {
                key: "u".into(),
                value: StorageValue::Undefined,
            },
            remove("u"),
            set("u", json!(7)),
            remove("absent"),
        ])
        .unwrap();
    assert_eq!(
        commit.receipts,
        vec![
            StorageReceipt::Set {
                key: "u".into(),
                previous: Some(StorageValue::Json(Value::Null)),
            },
            StorageReceipt::Remove {
                key: "u".into(),
                previous: Some(StorageValue::Undefined),
            },
            StorageReceipt::Set {
                key: "u".into(),
                previous: None,
            },
            StorageReceipt::Remove {
                key: "absent".into(),
                previous: None,
            },
        ]
    );
    assert_eq!(store.get("u"), Some(&json!(7)));
    assert!(!store.is_undefined("u"));
    store.set_undefined("u").unwrap();
    assert_eq!(store.remove("u"), Some(Value::Null));
}

#[test]
fn invalid_later_operations_never_publish_a_transaction_prefix() {
    let mut store = small_store(8, 20);
    store.set_undefined("u").unwrap();
    let before = store.snapshot_state();
    let usage = store.usage();
    let revision = store.revision();
    let stamp = store.stamp();
    for operations in [
        vec![StorageMutation::Clear, set(" ", json!(1))],
        vec![set("x", json!(1)), remove("\n")],
        vec![StorageMutation::Clear, set("x", json!("1234567"))],
        vec![set("x", json!(null)), set("y", json!(null))],
        // An oversized input is invalid even if a later clear hides it.
        vec![set("x", json!("1234567")), StorageMutation::Clear],
    ] {
        assert!(store.apply_transaction(operations).is_err());
        assert_unchanged(&store, &before, usage, revision, &stamp);
    }
}

#[test]
fn quotas_use_final_state_and_ordered_duplicate_updates() {
    let mut store = small_store(8, 14);
    store.set("a", json!("123456")).unwrap();
    // The intermediate overlay exceeds total quota; final state fits.
    let commit = store
        .apply_transaction(vec![set("b", json!("123456")), remove("a")])
        .unwrap();
    assert_eq!(commit.revision_after, commit.revision_before + 1);
    assert_eq!(store.usage().entry_bytes, 14);
    assert_eq!(store.len(), 1);
    let commit = store
        .apply_transaction(vec![
            set("b", json!(1)),
            set("b", json!(2)),
            StorageMutation::Clear,
            set("c", Value::Null),
        ])
        .unwrap();
    assert_eq!(
        commit.receipts[1],
        StorageReceipt::Set {
            key: "b".into(),
            previous: Some(StorageValue::Json(json!(1)))
        }
    );
    assert_eq!(commit.receipts[2], StorageReceipt::Clear { removed: 1 });
    assert_eq!(
        store.snapshot(),
        BTreeMap::from([("c".into(), Value::Null)])
    );
    assert_eq!(
        store.usage(),
        StorageUsage {
            entry_bytes: 10,
            key_count: 1
        }
    );
}

#[test]
fn single_mutations_share_exact_quota_boundaries_and_release_usage() {
    let mut store = small_store(4, 10);
    store.set("k", Value::Null).unwrap();
    assert_eq!(store.usage().entry_bytes, 10);
    assert!(matches!(
        store.set("k", json!(false)),
        Err(StorageError::ValueQuotaExceeded {
            actual_bytes: 5,
            ..
        })
    ));
    assert!(matches!(
        store.set("x", json!(0)),
        Err(StorageError::TotalQuotaExceeded { .. })
    ));
    store.set("k", json!(0)).unwrap();
    assert_eq!(store.usage().entry_bytes, 7);
    assert_eq!(store.remove("k"), Some(json!(0)));
    assert_eq!(store.usage(), StorageUsage::default());
    store.set_undefined("x").unwrap();
    assert_eq!(store.clear(), 1);
    assert_eq!(store.entry_usage("x"), None);
    assert_eq!(store.usage().current_size_kib(), 0);
    assert_eq!(
        StorageUsage {
            entry_bytes: 1024,
            key_count: 1
        }
        .current_size_kib(),
        1
    );
    assert_eq!(
        StorageUsage {
            entry_bytes: 1025,
            key_count: 1
        }
        .current_size_kib(),
        2
    );
}

#[test]
fn default_per_value_limit_counts_the_encoded_payload() {
    let mut store = MemoryStorage::default();
    assert_eq!(store.limits(), StorageLimits::WECHAT_PLAIN);
    let value = Value::String("a".repeat(1_048_574));
    store.set("k", value.clone()).unwrap();
    assert_eq!(store.entry_usage("k").unwrap().value_bytes, 1_048_576);
    let stamp = store.stamp();
    assert!(matches!(
        store.set("k", Value::String("a".repeat(1_048_575))),
        Err(StorageError::ValueQuotaExceeded {
            actual_bytes: 1_048_577,
            ..
        })
    ));
    assert_eq!(store.get("k"), Some(&value));
    assert_eq!(store.stamp(), stamp);
}

#[test]
fn stale_preparations_cannot_commit_after_mutation_restore_clone_or_replacement() {
    let mut store = MemoryStorage::default();
    store.set("a", json!(1)).unwrap();
    let valid = store.prepare_transaction(vec![set("b", json!(2))]).unwrap();
    assert_eq!(store.set(" ", json!(0)), Err(StorageError::EmptyKey));
    store.commit_transaction(valid).unwrap();
    let stale = store.prepare_transaction(vec![set("c", json!(3))]).unwrap();
    store.set("a", json!(1)).unwrap();
    let before = store.snapshot_state();
    let stamp = store.stamp();
    assert!(matches!(
        store.commit_transaction(stale),
        Err(StorageError::StaleTransaction)
    ));
    assert_eq!(store.snapshot_state(), before);
    assert_eq!(store.stamp(), stamp);
    let stale = store.prepare_transaction(vec![set("c", json!(3))]).unwrap();
    let mut cloned = store.clone();
    assert_eq!(store, cloned);
    assert_eq!(store.revision(), cloned.revision());
    assert_ne!(store.stamp(), cloned.stamp());
    assert!(matches!(
        cloned.commit_transaction(stale),
        Err(StorageError::StaleTransaction)
    ));
    let stale = store.prepare_transaction(vec![set("c", json!(3))]).unwrap();
    store = store.clone();
    assert!(matches!(
        store.commit_transaction(stale),
        Err(StorageError::StaleTransaction)
    ));
    let stale = store.prepare_transaction(vec![set("c", json!(3))]).unwrap();
    store.restore_state(store.snapshot_state()).unwrap();
    assert!(matches!(
        store.commit_transaction(stale),
        Err(StorageError::StaleTransaction)
    ));
}

#[test]
fn revisions_count_atomic_mutation_intent_and_stamps_survive_numeric_wrap() {
    let mut store = MemoryStorage::default();
    let original_stamp = store.stamp();
    assert!(!store.apply_transaction(vec![]).unwrap().mutated);
    assert_eq!(store.remove(""), None);
    assert_eq!(store.remove("missing"), None);
    assert_eq!(store.clear(), 0);
    assert_eq!(store.revision(), 0);
    assert_eq!(store.stamp(), original_stamp);
    let noop = store
        .apply_transaction(vec![remove("missing"), StorageMutation::Clear])
        .unwrap();
    assert!(!noop.mutated);
    assert_eq!(noop.receipts.len(), 2);
    store.set("a", json!(1)).unwrap();
    store.set("a", json!(1)).unwrap();
    assert_eq!(store.revision(), 2);
    let commit = store
        .apply_transaction(vec![set("b", json!(2)), remove("b")])
        .unwrap();
    assert!(commit.mutated);
    assert_eq!(store.revision(), 3);
    store.revision = u64::MAX;
    let before_wrap = store.stamp();
    let stale = store.prepare_transaction(vec![set("b", json!(2))]).unwrap();
    store.set("a", json!(1)).unwrap();
    assert_eq!(store.revision(), 0);
    assert_ne!(store.stamp(), before_wrap);
    assert!(matches!(
        store.commit_transaction(stale),
        Err(StorageError::StaleTransaction)
    ));
}

#[test]
fn preserve_legacy_restore_recovers_without_truncation_or_new_overages() {
    let mut store = small_store(8, 20);
    let old = StorageSnapshot {
        values: BTreeMap::from([("a".into(), json!("0123456789")), ("b".into(), Value::Null)]),
        undefined_keys: BTreeSet::new(),
    };
    store.restore_state(old.clone()).unwrap();
    assert_eq!(store.snapshot_state(), old);
    assert_eq!(store.usage().entry_bytes, 28);
    assert_eq!(
        store.quota_status(),
        StorageQuotaStatus {
            over_total_limit: true,
            oversized_key_count: 1
        }
    );
    store.set("b", Value::Null).unwrap(); // same-size legacy debt is accepted
    assert!(matches!(
        store.set("b", json!(false)),
        Err(StorageError::TotalQuotaExceeded { .. })
    ));
    assert!(matches!(
        store.set("a", json!("1234567")),
        Err(StorageError::ValueQuotaExceeded { .. })
    ));
    store.set("a", json!("123456")).unwrap();
    assert_eq!(store.usage().entry_bytes, 24);
    assert_eq!(store.quota_status().oversized_key_count, 0);
    store.remove("b");
    assert_eq!(store.usage().entry_bytes, 14);
    assert!(!store.quota_status().over_total_limit);
    assert!(store.set("c", Value::Null).is_err());
    store.clear();
    assert_eq!(store.quota_status(), StorageQuotaStatus::default());
    store.set("c", Value::Null).unwrap();
}

#[test]
fn strict_and_invalid_restore_fail_atomically_and_keep_preparations_current() {
    let mut store = small_store(4, 10);
    store.set("a", json!(1)).unwrap();
    let prepared = store.prepare_transaction(vec![set("a", json!(2))]).unwrap();
    let before = store.snapshot_state();
    let usage = store.usage();
    let revision = store.revision();
    let stamp = store.stamp();
    for snapshot in [
        StorageSnapshot {
            values: BTreeMap::from([("a".into(), json!(false))]),
            undefined_keys: BTreeSet::new(),
        },
        StorageSnapshot {
            values: BTreeMap::from([("a".into(), Value::Null), ("b".into(), Value::Null)]),
            undefined_keys: BTreeSet::new(),
        },
        StorageSnapshot {
            values: BTreeMap::new(),
            undefined_keys: BTreeSet::from([" ".into()]),
        },
    ] {
        assert!(store
            .restore_state_with_policy(snapshot, StorageRestorePolicy::EnforceQuotas)
            .is_err());
        assert_unchanged(&store, &before, usage, revision, &stamp);
    }
    store.commit_transaction(prepared).unwrap();
}

#[test]
fn old_snapshot_shape_and_marker_normalization_remain_backwards_compatible() {
    let old: StorageSnapshot = serde_json::from_value(json!({"values":{"plain":7}})).unwrap();
    let mut store = MemoryStorage::default();
    store.restore_state(old).unwrap();
    let state = StorageSnapshot {
        values: BTreeMap::from([
            ("overridden".into(), json!(99)),
            ("null".into(), Value::Null),
        ]),
        undefined_keys: BTreeSet::from(["overridden".into(), "marker-only".into()]),
    };
    store.restore_state(state).unwrap();
    assert_eq!(store.value("marker-only"), Some(StorageValueRef::Undefined));
    assert_eq!(store.value("overridden"), Some(StorageValueRef::Undefined));
    assert_eq!(
        store.value("null"),
        Some(StorageValueRef::Json(&Value::Null))
    );
    let encoded = serde_json::to_value(store.snapshot_state()).unwrap();
    assert_eq!(encoded.as_object().unwrap().len(), 2);
    assert!(encoded.get("values").is_some());
    assert!(encoded.get("undefinedKeys").is_some());
    let mut restarted = MemoryStorage::default();
    restarted
        .restore_state(serde_json::from_value(encoded).unwrap())
        .unwrap();
    assert_eq!(store, restarted);
    assert_eq!(store.usage(), restarted.usage());
    store.restore(store.snapshot()).unwrap();
    assert!(!store.is_undefined("marker-only"));
}

#[test]
fn existing_runtime_wrapper_event_behavior_is_unchanged() {
    use crate::{ContainerRuntime, RuntimeEvent, StorageOperation};
    let mut runtime = ContainerRuntime::default();
    *runtime.storage_mut() = small_store(1, 7);
    assert!(runtime.set_storage("a", json!(false)).is_err());
    assert!(runtime.drain_events().is_empty());
    runtime.remove_storage("missing");
    runtime.clear_storage();
    runtime.set_storage("a", json!(1)).unwrap();
    let events = runtime.drain_events();
    assert!(matches!(
        &events[..],
        [
            RuntimeEvent::StorageChanged {
                operation: StorageOperation::Remove,
                ..
            },
            RuntimeEvent::StorageChanged {
                operation: StorageOperation::Clear,
                ..
            },
            RuntimeEvent::StorageChanged {
                operation: StorageOperation::Set,
                ..
            },
        ]
    ));
}

#[test]
fn runtime_transaction_publishes_all_events_after_success_and_none_on_failure() {
    use crate::{ContainerRuntime, RuntimeEvent, StorageOperation};
    let mut runtime = ContainerRuntime::default();
    *runtime.storage_mut() = small_store(4, 10);
    runtime.set_storage_undefined("u").unwrap();
    runtime.drain_events();
    let before = runtime.storage().snapshot_state();
    assert!(runtime
        .apply_storage_transaction(vec![StorageMutation::Clear, set("k", json!(false))])
        .is_err());
    assert!(runtime.drain_events().is_empty());
    assert_eq!(runtime.storage().snapshot_state(), before);
    let commit = runtime
        .apply_storage_transaction(vec![
            remove("missing"),
            StorageMutation::Clear,
            set("k", json!(1)),
            set("k", json!(2)),
        ])
        .unwrap();
    assert_eq!(commit.revision_after, commit.revision_before + 1);
    assert_eq!(runtime.storage().get("k"), Some(&json!(2)));
    assert!(matches!(
        &runtime.drain_events()[..],
        [
            RuntimeEvent::StorageChanged {
                operation: StorageOperation::Remove,
                ..
            },
            RuntimeEvent::StorageChanged {
                operation: StorageOperation::Clear,
                ..
            },
            RuntimeEvent::StorageChanged {
                operation: StorageOperation::Set,
                ..
            },
            RuntimeEvent::StorageChanged {
                operation: StorageOperation::Set,
                ..
            },
        ]
    ));
}

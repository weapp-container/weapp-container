use super::*;
use serde_json::json;

#[test]
fn lifecycle_is_ordered_and_destroy_is_terminal() {
    let mut lifecycle = LifecycleController::default();
    assert_eq!(
        lifecycle.dispatch(LifecycleEvent::Launch).unwrap(),
        LifecycleState::Active
    );
    assert_eq!(
        lifecycle.dispatch(LifecycleEvent::Hide).unwrap(),
        LifecycleState::Background
    );
    assert_eq!(
        lifecycle.dispatch(LifecycleEvent::Show).unwrap(),
        LifecycleState::Active
    );
    assert_eq!(
        lifecycle.dispatch(LifecycleEvent::Unload).unwrap(),
        LifecycleState::Destroyed
    );
    assert!(matches!(
        lifecycle.dispatch(LifecycleEvent::Show),
        Err(LifecycleError::AlreadyDestroyed)
    ));
}

#[test]
fn page_stack_and_batch_set_data_are_atomic_per_patch() {
    let mut runtime = ContainerRuntime::default();
    let id = runtime.push_page("pages/index/index").unwrap();
    let changed = runtime
        .set_data(vec![
            DataPatch::set("user.name", json!("Ada")),
            DataPatch::set("items[0].title", json!("first")),
            DataPatch::set("items[1].title", json!("second")),
        ])
        .unwrap();
    assert_eq!(changed, 3);
    let page = runtime.pages().get(id).unwrap();
    assert_eq!(page.data["user"]["name"], "Ada");
    assert_eq!(page.data["items"][1]["title"], "second");
    assert_eq!(
        runtime
            .set_data(vec![DataPatch::delete("user.name")])
            .unwrap(),
        1
    );
    assert!(runtime.pages().get(id).unwrap().data["user"]
        .get("name")
        .is_none());
}

#[test]
fn data_paths_preserve_array_tokens_and_reject_ambiguous_syntax() {
    assert_eq!(
        serde_json::to_value(
            DataPatch::set("items[1][2].title", json!(true))
                .path_tokens()
                .unwrap()
        )
        .unwrap(),
        json!(["items", 1, 2, "title"]),
    );
    assert_eq!(DataPatch::delete("").path_tokens(), Some(Vec::new()));
    assert!(
        DataPatch::set(format!("items[{}]", MAX_DATA_ARRAY_LENGTH - 1), json!(true))
            .path_tokens()
            .is_some()
    );
    assert!(
        DataPatch::set(format!("items[{MAX_DATA_ARRAY_LENGTH}]"), json!(true))
            .path_tokens()
            .is_none()
    );
    for path in [
        "items[1",
        "items[]",
        "items[-1]",
        "items[1]title",
        "items.[1]",
        "items..title",
        "items.",
        ".items",
        "items]title",
    ] {
        assert!(
            DataPatch::set(path, json!(true)).path_tokens().is_none(),
            "{path}"
        );
    }
}

#[test]
fn navigation_bar_title_belongs_to_page_instance() {
    let mut runtime = ContainerRuntime::default();
    let first = runtime.push_page("pages/index/index").unwrap();
    runtime
        .pages_mut()
        .set_navigation_bar_title(first, "Home")
        .unwrap();
    let second = runtime.push_page("pages/detail/index").unwrap();
    runtime
        .pages_mut()
        .set_navigation_bar_title(second, "Detail")
        .unwrap();

    assert_eq!(
        runtime.pages().get(first).unwrap().navigation_bar_title,
        "Home"
    );
    assert_eq!(
        runtime.pages().current().unwrap().navigation_bar_title,
        "Detail"
    );

    let popped = runtime.pop_page().unwrap();
    assert_eq!(popped.navigation_bar_title, "Detail");
    assert_eq!(
        runtime.pages().current().unwrap().navigation_bar_title,
        "Home"
    );
}

#[test]
fn navigation_emits_batch_friendly_events() {
    let mut runtime = ContainerRuntime::default();
    runtime.dispatch_lifecycle(LifecycleEvent::Launch).unwrap();
    runtime.push_page("index").unwrap();
    runtime
        .set_data(vec![DataPatch::set("ready", json!(true))])
        .unwrap();
    let events = runtime.drain_events();
    assert!(matches!(events[0], RuntimeEvent::Lifecycle { .. }));
    assert!(matches!(
        events[1],
        RuntimeEvent::Page(PageStackEvent::Pushed(_))
    ));
    assert!(matches!(
        events[2],
        RuntimeEvent::DataPatched { changed: 1, .. }
    ));
}

#[test]
fn memory_storage_round_trips_values_and_rejects_empty_keys() {
    let mut storage = MemoryStorage::default();
    assert_eq!(storage.set("answer", json!(42)).unwrap(), None);
    assert_eq!(storage.get("answer"), Some(&json!(42)));
    assert_eq!(storage.set("answer", json!(43)).unwrap(), Some(json!(42)));
    assert_eq!(storage.remove("answer"), Some(json!(43)));
    assert!(!storage.contains_key("answer"));
    assert_eq!(storage.set(" ", json!(1)), Err(StorageError::EmptyKey));
}

#[test]
fn undefined_storage_round_trips_losslessly_and_remains_distinct_from_null() {
    let mut storage = MemoryStorage::default();
    storage.set_undefined("undefined").unwrap();
    storage.set("null", Value::Null).unwrap();
    assert_eq!(storage.len(), 2);
    assert!(storage.contains_key("undefined"));
    assert!(storage.is_undefined("undefined"));
    assert!(!storage.is_undefined("null"));
    let snapshot = serde_json::to_vec(&storage.snapshot_state()).unwrap();
    let mut restored = MemoryStorage::default();
    restored
        .restore_state(serde_json::from_slice(&snapshot).unwrap())
        .unwrap();
    assert_eq!(restored, storage);
    restored.set("undefined", json!(7)).unwrap();
    assert!(!restored.is_undefined("undefined"));
    restored.set_undefined("undefined").unwrap();
    restored.remove("undefined");
    assert!(!restored.is_undefined("undefined"));
    restored.set_undefined("other").unwrap();
    restored.restore(storage.snapshot()).unwrap();
    assert!(!restored.is_undefined("other"));
    restored.set_undefined("other").unwrap();
    restored.clear();
    assert!(restored.snapshot_state().undefined_keys.is_empty());
}

#[test]
fn timer_scheduler_preserves_cancellation_and_interval_progress() {
    let mut scheduler = TimerScheduler::default();
    let timeout = scheduler.schedule_timeout(10, 1_000_000_000, Some("timeout".into()));
    let interval = scheduler.schedule_interval(5, 1_000_000_000, Some("interval".into()));
    assert!(scheduler.cancel(timeout));
    assert!(!scheduler.is_pending(timeout));
    let fired = scheduler.poll(1_005_000_000);
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].id, interval);
    assert!(scheduler.is_pending(interval));
    assert!(scheduler.poll(1_009_999_999).is_empty());
    assert_eq!(scheduler.poll(1_010_000_000)[0].id, interval);
}

#[test]
fn event_dispatch_orders_capture_target_and_bubble_with_dataset() {
    let event = EventInput {
        event_type: "tap".into(),
        target: "button".into(),
        path: vec!["page".into(), "panel".into(), "button".into()],
        dataset: Map::from_iter([(String::from("id"), Value::from(7))]),
        mark: Map::from_iter([(String::from("source"), Value::from("fixture"))]),
        detail: serde_json::json!({"x": 12}),
        capture: true,
        bubbles: true,
        id: Some("event-1".into()),
    };
    let dispatches = dispatch_event(&event).unwrap();
    assert_eq!(
        dispatches
            .iter()
            .map(|dispatch| (dispatch.current_target.as_str(), dispatch.phase))
            .collect::<Vec<_>>(),
        vec![
            ("page", EventPhase::Capture),
            ("panel", EventPhase::Capture),
            ("button", EventPhase::Target),
            ("panel", EventPhase::Bubble),
            ("page", EventPhase::Bubble),
        ]
    );
    assert_eq!(dispatches[2].dataset["id"], 7);
    assert_eq!(dispatches[2].mark["source"], "fixture");
    assert_eq!(dispatches[2].detail["x"], 12);
}

#[test]
fn event_dispatch_rejects_invalid_path_and_supports_target_only_events() {
    let mut event = EventInput {
        event_type: "tap".into(),
        target: "button".into(),
        path: vec!["page".into(), "other".into()],
        ..EventInput::default()
    };
    assert_eq!(dispatch_event(&event), Err(EventError::PathTargetMismatch));
    event.path.clear();
    event.capture = true;
    event.bubbles = false;
    let dispatches = dispatch_event(&event).unwrap();
    assert_eq!(dispatches.len(), 1);
    assert_eq!(dispatches[0].phase, EventPhase::Target);
}

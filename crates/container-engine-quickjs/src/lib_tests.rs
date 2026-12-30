#[cfg(feature = "quickjs-native")]
#[test]
fn atomic_page_publication_and_receivers_ignore_frozen_or_replaced_public_tables() {
    let mut engine = super::QuickJsEngine::default();
    engine
        .set_capabilities(&std::collections::BTreeMap::from([(
            "getCurrentPages".into(),
            "full".into(),
        )]))
        .unwrap();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"
            Page({data:{count:0},onLoad(){this.setData({count:this.data.count+1});}});
            exports.sabotage=function(){
                Object.freeze(globalThis.__container_page_instances);
                Object.defineProperty(globalThis,'__container_page_instances',{
                    value:Object.freeze(Object.create(null)),writable:false,configurable:false});
            };
            exports.snapshot=function(){return getCurrentPages().map(page=>page.data);};
        "#,
    )
    .unwrap();
    let first = serde_json::json!([{"index":0,"instanceId":1,"route":"pages/index","options":{}}]);
    engine.prepare_page_mirror("first", &first).unwrap();
    engine.commit_page_mirror("first").unwrap();
    let initial = engine.capture_receiver_incarnations(1, &[]).unwrap();
    let second = serde_json::json!([
        {"index":0,"instanceId":1,"route":"pages/index","options":{}},
        {"index":0,"instanceId":2,"route":"pages/index","options":{}}
    ]);
    engine.prepare_page_mirror("second", &second).unwrap();
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "sabotage".into(),
        },
        vec![],
    )
    .unwrap();
    engine.commit_page_mirror("second").unwrap();
    assert_eq!(
        engine.capture_receiver_incarnations(1, &[]).unwrap(),
        initial
    );
    let next = engine.capture_receiver_incarnations(2, &[]).unwrap();
    assert_ne!(initial["pageToken"], next["pageToken"]);
    let admission = engine
        .invoke_receiver_event(2, &next, &serde_json::json!({"dispatches":[]}), false)
        .unwrap();
    assert_eq!(admission["retired"], false);
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_page_instance".into(),
        },
        vec![
            serde_json::json!(2),
            serde_json::json!(0),
            serde_json::json!("onLoad"),
            serde_json::json!([]),
        ],
    )
    .unwrap();
    let snapshot = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "snapshot".into(),
        },
        vec![],
    )
    .unwrap();
    assert_eq!(
        snapshot,
        vec![
            serde_json::json!({"count":0}),
            serde_json::json!({"count":1})
        ]
    );
}
use super::*;

#[cfg(feature = "quickjs-native")]
#[test]
fn dom_query_environment_preparation_does_not_run_application_microtasks() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(&mut engine, br#"
          exports.enqueue = () => { Promise.resolve().then(() => {globalThis.__queryMicrotask = true}); return true; };
          exports.read = () => ({ran:globalThis.__queryMicrotask === true,enabled:__container_dom_query_enabled()});
        "#).unwrap();
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "enqueue".into(),
        },
        vec![],
    )
    .unwrap();
    engine.set_dom_query_contract(true).unwrap();
    let before = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "read".into(),
        },
        vec![],
    )
    .unwrap();
    assert_eq!(before[0], serde_json::json!({"ran":false,"enabled":true}));
    container_core::JsEngine::drain_microtasks(&mut engine).unwrap();
    let after = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "read".into(),
        },
        vec![],
    )
    .unwrap();
    assert_eq!(after[0], serde_json::json!({"ran":true,"enabled":true}));
}

#[test]
fn loads_modules_in_one_batch() {
    let mut engine = QuickJsEngine::default();
    if engine.mode() == EngineMode::QuickJs {
        assert_eq!(
            engine.load_module_batch(&[b"globalThis.a=1", b"globalThis.b=1"]),
            Ok(2)
        );
        assert_eq!(engine.loaded_module_count(), 2);
    } else {
        assert_eq!(
            engine.load_module_batch(&[b"a", b"b"]),
            Err(EngineError::NativeBackendUnavailable)
        );
    }
}

#[test]
fn reports_selected_backend_mode() {
    let engine = QuickJsEngine::default();
    assert_eq!(engine.engine_name(), "quickjs");
    assert!(matches!(
        engine.mode(),
        EngineMode::Stub | EngineMode::QuickJs | EngineMode::Unavailable
    ));
}

#[test]
fn implements_core_batch_engine_contract() {
    let mut engine = QuickJsEngine::default();
    if engine.mode() == EngineMode::QuickJs {
        let module = container_core::JsEngine::load_module(
            &mut engine,
            b"globalThis.entry = (...args) => args",
        )
        .unwrap();
        let values = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "entry".into(),
            },
            vec![serde_json::json!({ "ready": true })],
        )
        .unwrap();
        assert_eq!(module, container_core::ModuleId(1));
        assert_eq!(values.len(), 1);
    } else {
        assert!(container_core::JsEngine::load_module(&mut engine, b"module").is_err());
    }
}

#[cfg(feature = "quickjs-native")]
#[test]
fn executes_commonjs_module_exports_as_a_value_batch() {
    let mut engine = QuickJsEngine::default();
    assert_eq!(engine.mode(), EngineMode::QuickJs);
    let module = container_core::JsEngine::load_module(
        &mut engine,
        b"exports.add = (left, right) => left + right",
    )
    .expect("module evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "add".into(),
        },
        vec![serde_json::json!(2), serde_json::json!(3)],
    )
    .expect("export is callable");
    assert_eq!(result, vec![serde_json::json!(5)]);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn generated_app_registration_is_invokable_through_batch_boundary() {
    let mut engine = QuickJsEngine::default();
    assert_eq!(engine.mode(), EngineMode::QuickJs);
    container_core::JsEngine::load_module(
        &mut engine,
        br#"App({ onLaunch(options) { return options.ready ? "launched" : "cold"; } });
                Page({ onLoad(query) { return query.id; } });"#,
    )
    .expect("registration module evaluates");
    let values = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_app".into(),
        },
        vec![
            serde_json::json!("onLaunch"),
            serde_json::json!([{"ready": true}]),
        ],
    )
    .expect("App.onLaunch is callable");
    assert_eq!(values, vec![serde_json::json!("launched")]);
    let snapshot = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_registration_snapshot".into(),
        },
        Vec::new(),
    )
    .expect("registration snapshot is callable");
    assert_eq!(
        snapshot,
        vec![serde_json::json!({"app": true, "pages": 1, "components": 0})]
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn wx_storage_and_page_set_data_are_real_js_operations() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"Page({ data: { user: { name: 'Ada' }, stale: true }, readData: function() { return this.data; } });
                exports.run = function() {
                  wx.setStorageSync({ key: 'profile', data: { name: 'Ada' } });
                  return { value: wx.getStorageSync('profile'), info: wx.getStorageInfoSync() };
                };"#,
        )
        .expect("module evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("storage calls succeed");
    assert_eq!(result[0]["value"], serde_json::json!({"name": "Ada"}));
    assert_eq!(result[0]["info"]["keys"], serde_json::json!(["profile"]));
    assert_eq!(result[0]["info"]["limitSize"], 10240);
    assert_eq!(result[0]["info"]["errMsg"], "getStorageInfo:ok");
    let invalid = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_page".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("setData"),
            serde_json::json!([{"user.name": "partial", "invalid..path": "rejected"}]),
        ],
    );
    assert!(
        invalid.is_err(),
        "invalid paths reject the whole setData batch"
    );
    let state = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_page".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("readData"),
            serde_json::json!([]),
        ],
    )
    .expect("page data remains readable after a rejected batch");
    assert_eq!(state[0]["user"]["name"], "Ada");
    assert_eq!(state[0]["stale"], true);
    let page = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_page".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("setData"),
            serde_json::json!([{"user.name": "Lin", "user.age": 37, "items[2].label": "third"}]),
        ],
    )
    .expect("setData hook is callable");
    assert_eq!(page.len(), 3);
    let mut paths = page
        .iter()
        .map(|change| change["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    paths.sort_unstable();
    assert_eq!(paths, vec!["items[2].label", "user.age", "user.name"]);
    let state = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_page".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("readData"),
            serde_json::json!([]),
        ],
    )
    .expect("page data reflects the accepted batch");
    assert_eq!(state[0]["user"]["name"], "Lin");
    assert_eq!(state[0]["user"]["age"], 37);
    assert_eq!(state[0]["items"][2]["label"], "third");
    let events = engine.drain_host_events().expect("events drain");
    assert_eq!(events[0]["events"][0]["type"], "storage.patch.batch");
    assert_eq!(events[0]["events"][0]["patches"][0]["key"], "profile");
    assert_eq!(events[0]["events"][1]["type"], "data.patch.batch");
    let mut event_paths = events[0]["events"][1]["patches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|patch| patch["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    event_paths.sort_unstable();
    assert_eq!(event_paths, vec!["items[2].label", "user.age", "user.name"]);
    assert_eq!(
        events[0]["events"][1]["patches"].as_array().unwrap().len(),
        3
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn storage_info_counts_key_and_value_utf8_pair_bytes() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              wx.setStorageSync({ key: 'k'.repeat(1020), data: 'v' });
              return wx.getStorageInfoSync();
            };"#,
    )
    .expect("storage size fixture evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("storage size fixture runs");
    assert_eq!(result[0]["currentSize"], 2);
    assert_eq!(result[0]["errMsg"], "getStorageInfo:ok");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn sync_system_apis_and_filesystem_manager_keep_sync_and_async_shapes() {
    let mut engine = QuickJsEngine::default();
    assert_eq!(engine.mode(), EngineMode::QuickJs);
    let mut capabilities = std::collections::BTreeMap::new();
    for name in [
        "wx.getSystemInfoSync",
        "wx.getAppBaseInfo",
        "wx.getDeviceInfo",
        "wx.getWindowInfo",
        "wx.getSystemSetting",
        "wx.getMenuButtonBoundingClientRect",
        "wx.getAccountInfoSync",
        "wx.getExtConfigSync",
        "wx.getAppAuthorizeSetting",
        "wx.getLaunchOptionsSync",
        "wx.getEnterOptionsSync",
        "wx.getFileSystemManager",
    ] {
        capabilities.insert(name.to_string(), "partial".to_string());
    }
    engine
        .set_capabilities(&capabilities)
        .expect("capability map installs");
    container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_set_sync_api_values".into(),
            },
            vec![
                serde_json::json!({
                    "wx.getSystemInfoSync": {"SDKVersion": "3.17.3"},
                    "wx.getAppBaseInfo": {"version": "1.0.0"},
                    "wx.getDeviceInfo": {"brand": "Apple", "model": "iPhone 15 Pro", "abi": "arm64-v8a", "cpuType": "A17 Pro", "memorySize": 8192, "benchmarkLevel": 42, "platform": "test", "system": "iOS 17.6"},
                    "wx.getWindowInfo": {"pixelRatio": 3, "screenWidth": 393, "screenHeight": 852, "windowWidth": 375, "windowHeight": 759, "statusBarHeight": 59, "safeArea": {"left": 0, "right": 393, "top": 59, "bottom": 818, "width": 393, "height": 759}, "screenTop": 59},
                    "wx.getSystemSetting": {"bluetoothEnabled": true, "locationEnabled": false, "wifiEnabled": true, "deviceOrientation": "portrait"},
                    "wx.getMenuButtonBoundingClientRect": {"left": 278, "right": 365, "top": 56, "bottom": 88, "width": 87, "height": 32},
                    "wx.getAccountInfoSync": {"miniProgram": {"appId": "wxa-test", "envVersion": "develop", "version": "1.2.3"}},
                    "wx.getExtConfigSync": {"extConfig": {"source": "sandbox", "revision": 2}},
                    "wx.getAppAuthorizeSetting": {"cameraAuthorized": "not determined", "locationAuthorized": "authorized", "microphoneAuthorized": "denied", "notificationAuthorized": "not determined", "notificationAlertAuthorized": "not determined", "notificationBadgeAuthorized": "not determined", "notificationSoundAuthorized": "not determined", "albumAuthorized": "authorized"},
                    "wx.getLaunchOptionsSync": {"scene": 1001}
                    ,"wx.getEnterOptionsSync": {"scene": 1001}
                }),
                serde_json::json!({}),
            ],
        )
        .expect("sync values install");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
                const manager = wx.getFileSystemManager();
                manager.readFile({ filePath: '/hello.txt', success: function(value) {
                  globalThis.__read_success = value.data;
                }, complete: function() { globalThis.__read_complete = true; } });
                let syncError = null;
                try { manager.readFileSync({ filePath: '/hello.txt' }); }
                catch (error) { syncError = error.code; }
                return {
                  sdk: wx.getSystemInfoSync().SDKVersion,
                  appVersion: wx.getAppBaseInfo().version,
                  brand: wx.getDeviceInfo().brand,
                  model: wx.getDeviceInfo().model,
                  abi: wx.getDeviceInfo().abi,
                  memorySize: wx.getDeviceInfo().memorySize,
                  benchmarkLevel: wx.getDeviceInfo().benchmarkLevel,
                  platform: wx.getDeviceInfo().platform,
                  width: wx.getWindowInfo().windowWidth,
                  safeTop: wx.getWindowInfo().safeArea.top,
                  screenTop: wx.getWindowInfo().screenTop,
                  systemWifi: wx.getSystemSetting().wifiEnabled,
                  systemOrientation: wx.getSystemSetting().deviceOrientation,
                  menuWidth: wx.getMenuButtonBoundingClientRect().width,
                  menuRight: wx.getMenuButtonBoundingClientRect().right,
                  accountId: wx.getAccountInfoSync().miniProgram.appId,
                  extSource: wx.getExtConfigSync().extConfig.source,
                  extRevision: wx.getExtConfigSync().extConfig.revision,
                  locationAuthorization: wx.getAppAuthorizeSetting().locationAuthorized,
                  albumAuthorization: wx.getAppAuthorizeSetting().albumAuthorized,
                  scene: wx.getLaunchOptionsSync().scene,
                  enterScene: wx.getEnterOptionsSync().scene,
                  hasPromise: true,
                  hasRead: typeof manager.readFile === 'function',
                  syncError: syncError
                };
              };
              exports.status = function() {
                return { success: globalThis.__read_success, complete: !!globalThis.__read_complete };
              };"#,
        )
        .expect("module evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("sync APIs evaluate");
    assert_eq!(result[0]["sdk"], "3.17.3");
    assert_eq!(result[0]["appVersion"], "1.0.0");
    assert_eq!(result[0]["brand"], "Apple");
    assert_eq!(result[0]["model"], "iPhone 15 Pro");
    assert_eq!(result[0]["abi"], "arm64-v8a");
    assert_eq!(result[0]["memorySize"], 8192);
    assert_eq!(result[0]["benchmarkLevel"], 42);
    assert_eq!(result[0]["platform"], "test");
    assert_eq!(result[0]["width"], 375);
    assert_eq!(result[0]["safeTop"], 59);
    assert_eq!(result[0]["screenTop"], 59);
    assert_eq!(result[0]["systemWifi"], true);
    assert_eq!(result[0]["systemOrientation"], "portrait");
    assert_eq!(result[0]["menuWidth"], 87);
    assert_eq!(result[0]["menuRight"], 365);
    assert_eq!(result[0]["accountId"], "wxa-test");
    assert_eq!(result[0]["extSource"], "sandbox");
    assert_eq!(result[0]["extRevision"], 2);
    assert_eq!(result[0]["locationAuthorization"], "authorized");
    assert_eq!(result[0]["albumAuthorization"], "authorized");
    assert_eq!(result[0]["scene"], 1001);
    assert_eq!(result[0]["enterScene"], 1001);
    assert_eq!(result[0]["hasRead"], true);
    assert_eq!(result[0]["syncError"], "ERR_UNSUPPORTED_CAPABILITY");
    let events = engine.drain_host_events().expect("filesystem call drains");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.fs.readFile");
    let request_id = event["id"].as_u64().expect("request id");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_resolve_api".into(),
        },
        vec![
            request_id.into(),
            serde_json::json!({"data": "hello"}),
            serde_json::Value::Null,
        ],
    )
    .expect("filesystem callback resolves");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("filesystem callbacks drain");
    let status = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "status".into(),
        },
        Vec::new(),
    )
    .expect("callback status reads");
    assert_eq!(status[0]["success"], "hello");
    assert_eq!(status[0]["complete"], true);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn filesystem_readdir_facade_uses_sync_snapshot_and_async_provider() {
    let mut engine = QuickJsEngine::default();
    engine
        .set_capabilities(&std::collections::BTreeMap::from([(
            "wx.getFileSystemManager".to_owned(),
            "partial".to_owned(),
        )]))
        .expect("filesystem capability installs");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_set_sync_files".into(),
        },
        vec![serde_json::json!({
            "docs/a.txt": {"bytes": [97], "text": "a"},
            "docs/nested/value.json": {"bytes": [123, 125], "text": "{}"},
            "docs/z.txt": {"bytes": [122], "text": "z"}
        })],
    )
    .expect("filesystem snapshot installs");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              const manager = wx.getFileSystemManager();
              manager.readdir({ dirPath: '/docs', success: function(value) { globalThis.__readdir = value; } });
              return { canUse: wx.canIUse('wx.fs.readdir'), sync: manager.readdirSync({ dirPath: '/docs' }), hasAsync: typeof manager.readdir === 'function' };
            };
            exports.value = function() { return globalThis.__readdir || null; };"#,
        )
        .expect("readdir facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("readdir facade runs");
    assert_eq!(result[0]["canUse"], true);
    assert_eq!(
        result[0]["sync"],
        serde_json::json!(["a.txt", "nested", "z.txt"])
    );
    assert_eq!(result[0]["hasAsync"], true);
    let events = engine.drain_host_events().expect("readdir event drains");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.fs.readdir");
    assert_eq!(event["options"]["dirPath"], "/docs");
    let request_id = event["id"].as_u64().expect("request id");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_resolve_api".into(),
        },
        vec![
            request_id.into(),
            serde_json::json!({"files": ["a.txt", "nested", "z.txt"], "errMsg": "readdir:ok"}),
            serde_json::Value::Null,
        ],
    )
    .expect("readdir callback resolves");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("readdir callback drains");
    let value = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "value".into(),
        },
        Vec::new(),
    )
    .expect("readdir callback value reads");
    assert_eq!(
        value[0]["files"],
        serde_json::json!(["a.txt", "nested", "z.txt"])
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn ext_config_async_facade_queues_provider_call() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              wx.getExtConfig({ success: function(value) { globalThis.__ext_config = value; } });
              return typeof wx.getExtConfig;
            };
            exports.value = function() { return globalThis.__ext_config || null; };"#,
    )
    .expect("ext config facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("ext config call queues");
    assert_eq!(result, vec![serde_json::json!("function")]);
    let events = engine.drain_host_events().expect("ext config event drains");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.getExtConfig");
    let request_id = event["id"].as_u64().expect("request id");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_resolve_api".into(),
        },
        vec![
            request_id.into(),
            serde_json::json!({"extConfig": {"source": "sandbox"}}),
            serde_json::Value::Null,
        ],
    )
    .expect("ext config callback resolves");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("callback drains");
    let value = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "value".into(),
        },
        Vec::new(),
    )
    .expect("ext config callback value reads");
    assert_eq!(value[0]["extConfig"]["source"], "sandbox");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn device_facade_preserves_battery_and_clipboard_callbacks() {
    let mut engine = QuickJsEngine::default();
    let capabilities = [
        ("wx.getBatteryInfo", "partial"),
        ("wx.getScreenBrightness", "partial"),
        ("wx.setScreenBrightness", "partial"),
        ("wx.setClipboardData", "partial"),
        ("wx.getClipboardData", "partial"),
    ]
    .into_iter()
    .map(|(name, support)| (name.to_owned(), support.to_owned()))
    .collect();
    engine
        .set_capabilities(&capabilities)
        .expect("device capabilities install");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              wx.getBatteryInfo({ success: function(value) { globalThis.__battery = value; } });
              wx.getScreenBrightness({ success: function(value) { globalThis.__brightness = value; } });
              wx.setScreenBrightness({ value: 0.42, success: function(value) { globalThis.__setBrightness = value; } });
              wx.setClipboardData({ data: 'hello', success: function(value) { globalThis.__set = value; } });
              wx.getClipboardData({ success: function(value) { globalThis.__get = value; } });
              return { battery: typeof wx.getBatteryInfo, brightness: typeof wx.getScreenBrightness, setBrightness: typeof wx.setScreenBrightness, set: typeof wx.setClipboardData, get: typeof wx.getClipboardData };
            };
            exports.value = function() { return { battery: globalThis.__battery || null, brightness: globalThis.__brightness || null, setBrightness: globalThis.__setBrightness || null, set: globalThis.__set || null, get: globalThis.__get || null }; };"#,
        )
        .expect("device facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("device calls queue");
    assert_eq!(result[0]["battery"], "function");
    assert_eq!(result[0]["brightness"], "function");
    assert_eq!(result[0]["setBrightness"], "function");
    assert_eq!(result[0]["set"], "function");
    assert_eq!(result[0]["get"], "function");
    let events = engine.drain_host_events().expect("device events drain");
    assert_eq!(events[0]["events"].as_array().unwrap().len(), 5);
    for event in events[0]["events"].as_array().unwrap() {
        let name = event["name"].as_str().unwrap();
        let request_id = event["id"].as_u64().unwrap();
        let response = match name {
            "wx.getBatteryInfo" => {
                serde_json::json!({"level": 42, "isCharging": true, "errMsg": "getBatteryInfo:ok"})
            }
            "wx.getScreenBrightness" => {
                serde_json::json!({"value": 0.75, "errMsg": "getScreenBrightness:ok"})
            }
            "wx.setScreenBrightness" => serde_json::json!({"errMsg": "setScreenBrightness:ok"}),
            "wx.setClipboardData" => serde_json::json!({"errMsg": "setClipboardData:ok"}),
            "wx.getClipboardData" => {
                serde_json::json!({"data": "hello", "errMsg": "getClipboardData:ok"})
            }
            other => panic!("unexpected device API {other}"),
        };
        container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_resolve_api".into(),
            },
            vec![request_id.into(), response, serde_json::Value::Null],
        )
        .expect("device callback resolves");
    }
    container_core::JsEngine::drain_microtasks(&mut engine).expect("device callbacks drain");
    let value = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "value".into(),
        },
        Vec::new(),
    )
    .expect("device callback values read");
    assert_eq!(value[0]["battery"]["level"], 42);
    assert_eq!(value[0]["brightness"]["value"], 0.75);
    assert_eq!(
        value[0]["setBrightness"]["errMsg"],
        "setScreenBrightness:ok"
    );
    assert_eq!(value[0]["set"]["errMsg"], "setClipboardData:ok");
    assert_eq!(value[0]["get"]["data"], "hello");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn network_status_listener_registers_dispatches_and_unsubscribes() {
    let mut engine = QuickJsEngine::default();
    engine
        .set_capabilities(&std::collections::BTreeMap::from([(
            "wx.onNetworkStatusChange".to_owned(),
            "partial".to_owned(),
        )]))
        .expect("network status capability installs");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.register = function() {
              globalThis.__network_statuses = [];
              globalThis.__network_handler = function(status) { globalThis.__network_statuses.push(status); };
              wx.onNetworkStatusChange(globalThis.__network_handler);
              return { canUse: wx.canIUse('wx.onNetworkStatusChange'), type: typeof wx.onNetworkStatusChange };
            };
            exports.statuses = function() { return globalThis.__network_statuses || []; };
            exports.unregister = function() { wx.offNetworkStatusChange(globalThis.__network_handler); };"#,
        )
        .expect("network status facade loads");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "register".into(),
        },
        Vec::new(),
    )
    .expect("network status listener registers");
    assert_eq!(result[0]["canUse"], true);
    assert_eq!(result[0]["type"], "function");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_dispatch_network_status".into(),
        },
        vec![serde_json::json!({"networkType":"wifi", "isConnected":true})],
    )
    .expect("network status dispatches");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("network callback drains");
    let statuses = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "statuses".into(),
        },
        Vec::new(),
    )
    .expect("network status reads");
    assert_eq!(statuses[0]["networkType"], "wifi");
    let events = engine
        .drain_host_events()
        .expect("network status event drains");
    assert_eq!(events[0]["events"][0]["type"], "network.status.change");
    assert_eq!(events[0]["events"][0]["count"], 1);
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "unregister".into(),
        },
        Vec::new(),
    )
    .expect("network status listener unregisters");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_dispatch_network_status".into(),
        },
        vec![serde_json::json!({"networkType":"none", "isConnected":false})],
    )
    .expect("network status second dispatches");
    let events = engine
        .drain_host_events()
        .expect("network status second event drains");
    assert_eq!(events[0]["events"][0]["count"], 0);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn location_change_listener_registers_dispatches_and_unsubscribes() {
    let mut engine = QuickJsEngine::default();
    engine
        .set_capabilities(&std::collections::BTreeMap::from([(
            "wx.onLocationChange".to_owned(),
            "partial".to_owned(),
        )]))
        .expect("location change capability installs");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.register = function() {
              globalThis.__location_changes = [];
              globalThis.__location_handler = function(location) { globalThis.__location_changes.push(location); };
              wx.onLocationChange(globalThis.__location_handler);
              return { canUse: wx.canIUse('wx.onLocationChange'), type: typeof wx.onLocationChange };
            };
            exports.changes = function() { return globalThis.__location_changes || []; };
            exports.unregister = function() { wx.offLocationChange(globalThis.__location_handler); };"#,
        )
        .expect("location change facade loads");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "register".into(),
        },
        Vec::new(),
    )
    .expect("location change listener registers");
    assert_eq!(result[0]["canUse"], true);
    assert_eq!(result[0]["type"], "function");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_dispatch_location_change".into(),
        },
        vec![serde_json::json!({"latitude":31.2304, "longitude":121.4737})],
    )
    .expect("location change dispatches");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("location callback drains");
    let changes = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "changes".into(),
        },
        Vec::new(),
    )
    .expect("location change reads");
    assert_eq!(changes[0]["latitude"], 31.2304);
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "unregister".into(),
        },
        Vec::new(),
    )
    .expect("location change listener unregisters");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_dispatch_location_change".into(),
        },
        vec![serde_json::json!({"latitude":0, "longitude":0})],
    )
    .expect("location change second dispatches");
    let changes = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "changes".into(),
        },
        Vec::new(),
    )
    .expect("location change reads after unsubscribe");
    assert_eq!(changes.len(), 1);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn battery_sync_facade_reads_provider_snapshot_without_bridge_event() {
    let mut engine = QuickJsEngine::default();
    engine
        .set_capabilities(&std::collections::BTreeMap::from([(
            "wx.getBatteryInfoSync".to_owned(),
            "partial".to_owned(),
        )]))
        .expect("battery sync capability installs");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_set_sync_api_values".into(),
        },
        vec![
            serde_json::json!({
                "wx.getBatteryInfoSync": {
                    "level": 37,
                    "isCharging": true,
                    "errMsg": "getBatteryInfoSync:ok"
                }
            }),
            serde_json::json!({}),
        ],
    )
    .expect("battery sync snapshot installs");
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              return { type: typeof wx.getBatteryInfoSync, value: wx.getBatteryInfoSync() };
            };"#,
    )
    .expect("battery sync fixture evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("battery sync fixture runs");
    assert_eq!(result[0]["type"], "function");
    assert_eq!(result[0]["value"]["level"], 37);
    assert_eq!(result[0]["value"]["isCharging"], true);
    let events = engine.drain_host_events().expect("drain host events");
    assert!(events
        .iter()
        .flat_map(|batch| batch["events"].as_array().into_iter().flatten())
        .all(|event| event["name"] != "wx.getBatteryInfoSync"));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn user_profile_facade_preserves_desc_and_callback_order() {
    let mut engine = QuickJsEngine::default();
    let mut capabilities = std::collections::BTreeMap::new();
    capabilities.insert("wx.getUserProfile".to_owned(), "partial".to_owned());
    engine
        .set_capabilities(&capabilities)
        .expect("profile capability installs");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              wx.getUserProfile({
                desc: 'Personalize your profile',
                success: function(value) { globalThis.__profile_success = value; },
                complete: function(value) { globalThis.__profile_complete = value.errMsg; }
              });
              return wx.canIUse('wx.getUserProfile');
            };
            exports.status = function() {
              return { success: globalThis.__profile_success || null, complete: globalThis.__profile_complete || null };
            };"#,
        )
        .expect("profile facade evaluates");
    let supported = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("profile call queues");
    assert_eq!(supported, vec![serde_json::json!(true)]);
    let events = engine.drain_host_events().expect("profile event drains");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.getUserProfile");
    assert_eq!(event["options"]["desc"], "Personalize your profile");
    let request_id = event["id"].as_u64().expect("request id");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_resolve_api".into(),
        },
        vec![
            request_id.into(),
            serde_json::json!({
                "userInfo": {
                    "nickName": "Ada",
                    "avatarUrl": "https://example.test/avatar.png",
                    "gender": 1,
                    "country": "US",
                    "province": "CA",
                    "city": "San Francisco",
                    "language": "en"
                },
                "errMsg": "getUserProfile:ok"
            }),
            serde_json::Value::Null,
        ],
    )
    .expect("profile callback resolves");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("profile callbacks drain");
    let status = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "status".into(),
        },
        Vec::new(),
    )
    .expect("profile status reads");
    assert_eq!(status[0]["success"]["userInfo"]["nickName"], "Ada");
    assert_eq!(status[0]["complete"], "getUserProfile:ok");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn wx_navigation_timers_and_unsupported_api_are_explicit() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
                wx.navigateTo({ url: '/pages/detail/index', query: { id: 7 } });
                wx.setNavigationBarTitle({ title: 'Detail' });
                setTimeout(function() { wx.navigateBack({ delta: 1 }); }, 0);
                wx.request({ url: 'https://example.invalid' }).catch(function() {});
                return wx.canIUse('wx.request');
              };"#,
    )
    .expect("module evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("facade call succeeds");
    assert_eq!(result, vec![serde_json::json!(false)]);
    let _ = engine.drain_timers(9_000_000_000_000);
    let events = engine.drain_host_events().expect("events drain");
    assert_eq!(events[0]["events"][0]["name"], "wx.navigateTo");
    assert_eq!(events[0]["events"][1]["name"], "wx.setNavigationBarTitle");
    assert_eq!(events[0]["events"][1]["options"]["title"], "Detail");
    assert_eq!(events[0]["events"][2]["name"], "wx.navigateBack");
    assert_eq!(events[0]["errors"][0]["code"], "ERR_UNSUPPORTED_CAPABILITY");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn navigation_callbacks_wait_for_host_result() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"var trace = [];
                exports.run = function() {
                  wx.navigateTo({url:'/pages/detail/index',
                    success:function(value){trace.push('success:'+value.errMsg);},
                    fail:function(){trace.push('unexpected fail');},
                    complete:function(value){trace.push('complete:'+value.errMsg);}
                  }).then(function(value){trace.push('resolved:'+value.errMsg);});
                  wx.redirectTo({url:'/pages/missing/index',
                    success:function(){trace.push('unexpected success');},
                    fail:function(value){trace.push('fail:'+value.code);},
                    complete:function(value){trace.push('complete:'+value.code);}
                  }).catch(function(value){trace.push('rejected:'+value.code);});
                };
                exports.status = function(){return {trace:trace};};"#,
    )
    .expect("navigation fixture loads");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("navigation starts");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("pending microtasks drain");
    let status = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "status".into(),
        },
        Vec::new(),
    )
    .expect("pending status reads");
    assert_eq!(status[0]["trace"], serde_json::json!([]));
    let events = engine
        .drain_host_events()
        .expect("navigation requests drain");
    let requests = events[0]["events"].as_array().expect("request list");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["type"], "api.call");
    assert_eq!(requests[0]["name"], "wx.navigateTo");
    assert_eq!(requests[1]["type"], "api.call");
    assert_eq!(requests[1]["name"], "wx.redirectTo");
    for (index, result, error) in [
        (
            0,
            serde_json::json!({"errMsg":"navigateTo:ok"}),
            serde_json::Value::Null,
        ),
        (
            1,
            serde_json::Value::Null,
            serde_json::json!({"errMsg":"redirectTo:fail route missing", "code":"ERR_INVALID_REQUEST"}),
        ),
    ] {
        let request_id = requests[index]["id"].clone();
        let accepted = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_resolve_api".into(),
            },
            vec![request_id.clone(), result, error],
        )
        .expect("host result resolves");
        assert_eq!(accepted, vec![serde_json::json!(true)]);
        let duplicate = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_resolve_api".into(),
            },
            vec![
                request_id,
                serde_json::json!({"errMsg":"duplicate"}),
                serde_json::Value::Null,
            ],
        )
        .expect("duplicate result is ignored");
        assert_eq!(duplicate, vec![serde_json::json!(false)]);
        container_core::JsEngine::drain_microtasks(&mut engine).expect("result callbacks drain");
    }
    let status = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "status".into(),
        },
        Vec::new(),
    )
    .expect("settled status reads");
    assert_eq!(
        status[0]["trace"],
        serde_json::json!([
            "success:navigateTo:ok",
            "complete:navigateTo:ok",
            "resolved:navigateTo:ok",
            "fail:ERR_INVALID_REQUEST",
            "complete:ERR_INVALID_REQUEST",
            "rejected:ERR_INVALID_REQUEST"
        ])
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn api_callback_exceptions_do_not_skip_complete_or_promise_settlement() {
    for (failed, unreportable) in [(false, false), (true, false), (false, true)] {
        let mut engine = QuickJsEngine::default();
        let module = container_core::JsEngine::load_module(
                &mut engine,
                br#"var trace = [];
                    exports.run = function(unreportable) {
                      wx.navigateTo({url:'/pages/detail/index',
                        success:function(){trace.push('success');throw new Error('success callback');},
                        fail:function(){trace.push('fail');throw new Error('fail callback');},
                        complete:function(){trace.push('complete');
                          if (unreportable) throw {get message(){throw new Error('reporting getter');}};
                          throw new Error('complete callback');}
                      }).then(function(){trace.push('resolved');},function(){trace.push('rejected');});
                    };
                    exports.status = function(){return {trace:trace};};"#,
            ).expect("throwing callbacks fixture loads");
        container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Module {
                id: module,
                export: "run".into(),
            },
            vec![serde_json::json!(unreportable)],
        )
        .expect("request starts");
        let events = engine.drain_host_events().expect("request drains");
        let request_id = events[0]["events"][0]["id"].clone();
        let value = serde_json::json!({"errMsg":if failed {"navigateTo:fail invalid route"} else {"navigateTo:ok"}});
        let (result, error) = if failed {
            (serde_json::Value::Null, value)
        } else {
            (value, serde_json::Value::Null)
        };
        container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_resolve_api".into(),
            },
            vec![request_id, result, error],
        )
        .expect("host resolution survives callback exceptions");
        container_core::JsEngine::drain_microtasks(&mut engine).expect("throwing callbacks drain");
        let status = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Module {
                id: module,
                export: "status".into(),
            },
            Vec::new(),
        )
        .expect("status reads");
        assert_eq!(
            status[0]["trace"],
            if failed {
                serde_json::json!(["fail", "complete", "rejected"])
            } else {
                serde_json::json!(["success", "complete", "resolved"])
            }
        );
        let events = engine.drain_host_events().expect("callback errors drain");
        let errors = events[0]["errors"].as_array().expect("error list");
        assert_eq!(errors.len(), 2);
        assert_eq!(
            errors[0]["message"],
            if failed {
                "fail callback"
            } else {
                "success callback"
            }
        );
        assert_eq!(
            errors[1]["message"],
            if unreportable {
                "API callback threw an unreportable value"
            } else {
                "complete callback"
            }
        );
    }
}

#[cfg(feature = "quickjs-native")]
#[test]
fn navigation_rejects_invalid_options_and_disabled_capability_asynchronously() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"var trace = [];
                exports.run = function() {
                  wx.navigateTo({fail:function(value){trace.push('fail:'+value.errMsg+':'+value.api+':'+value.code);throw new Error('validation callback');},
                    complete:function(value){trace.push('complete:'+value.code);}
                  }).catch(function(value){trace.push('rejected:'+value.code);});
                  wx.navigateTo().catch(function(value){trace.push('missing:'+value.code);});
                  wx.navigateTo([]).catch(function(value){trace.push('array:'+value.code);});
                  wx.setNavigationBarTitle({}).catch(function(value){trace.push('title:'+value.code);});
                  trace.push('returned');
                  wx.navigateBack();
                };
                exports.disabled = function() {
                  wx.navigateTo({url:'/pages/detail/index',
                    fail:function(value){trace.push('disabled fail:'+value.errMsg+':'+value.api+':'+value.code);},
                    complete:function(value){trace.push('disabled complete:'+value.code);}
                  }).catch(function(value){trace.push('disabled rejected:'+value.code);});
                  trace.push('disabled returned');
                };
                exports.status = function(){return {trace:trace};};"#,
        ).expect("invalid navigation fixture loads");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("invalid navigation does not throw synchronously");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("validation callbacks drain");
    let status = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "status".into(),
        },
        Vec::new(),
    )
    .expect("validation status reads");
    assert_eq!(
        status[0]["trace"],
        serde_json::json!([
            "returned",
            "fail:navigateTo:fail url must be a non-empty string:wx.navigateTo:ERR_INVALID_REQUEST",
            "complete:ERR_INVALID_REQUEST",
            "rejected:ERR_INVALID_REQUEST",
            "missing:ERR_INVALID_REQUEST",
            "array:ERR_INVALID_REQUEST",
            "title:ERR_INVALID_REQUEST"
        ])
    );
    let events = engine.drain_host_events().expect("validation events drain");
    let requests = events[0]["events"].as_array().expect("request list");
    assert_eq!(
        requests.len(),
        1,
        "only optional navigateBack reaches the host"
    );
    assert_eq!(requests[0]["name"], "wx.navigateBack");
    assert_eq!(events[0]["errors"].as_array().map(Vec::len), Some(1));
    assert_eq!(events[0]["errors"][0]["message"], "validation callback");
    engine
        .set_capabilities(&std::collections::BTreeMap::new())
        .expect("all capabilities disabled");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "disabled".into(),
        },
        Vec::new(),
    )
    .expect("disabled navigation does not throw synchronously");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("disabled callbacks drain");
    let status = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "status".into(),
        },
        Vec::new(),
    )
    .expect("disabled status reads");
    let trace = status[0]["trace"].as_array().expect("trace list");
    assert_eq!(
            &trace[7..],
            &[
                serde_json::json!("disabled returned"),
                serde_json::json!("disabled fail:navigateTo:fail unsupported:wx.navigateTo:ERR_UNSUPPORTED_CAPABILITY"),
                serde_json::json!("disabled complete:ERR_UNSUPPORTED_CAPABILITY"),
                serde_json::json!("disabled rejected:ERR_UNSUPPORTED_CAPABILITY")
            ]
        );
    let events = engine.drain_host_events().expect("disabled events drain");
    assert_eq!(
        events[0]["events"],
        serde_json::json!([]),
        "disabled navigation cannot reach the host"
    );
    assert_eq!(events[0]["errors"], serde_json::json!([]));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn can_i_use_accepts_short_api_names() {
    let mut engine = QuickJsEngine::default();
    let mut capabilities = std::collections::BTreeMap::new();
    capabilities.insert("wx.request".to_string(), "partial".to_string());
    engine
        .set_capabilities(&capabilities)
        .expect("capability map installs");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
                return [wx.canIUse('request'), wx.canIUse('wx.request'), wx.canIUse('button.open-type.getUserInfo')];
              };"#,
        )
        .expect("module evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("capability query succeeds");
    assert_eq!(
        result,
        vec![
            serde_json::json!(true),
            serde_json::json!(true),
            serde_json::json!(false)
        ]
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn selector_query_is_fluent_and_crosses_the_bridge_once() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              return wx.createSelectorQuery()
                .selectAll('.card')
                .boundingClientRect({ id: true, width: true })
                .exec(function(value) { globalThis.__selector_result = value; });
            };"#,
    )
    .expect("selector facade evaluates");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("selector query call is queued");
    let events = engine
        .drain_host_events()
        .expect("selector event is drained");
    assert_eq!(events[0]["events"].as_array().unwrap().len(), 1);
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.createSelectorQuery");
    assert_eq!(event["options"]["queries"][0]["selector"], ".card");
    assert_eq!(event["options"]["queries"][0]["all"], true);
    assert_eq!(event["options"]["queries"].as_array().unwrap().len(), 1);
    assert_eq!(event["options"]["queries"][0]["fields"]["id"], true);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn selector_query_scroll_offset_is_a_batched_operation() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              return wx.createSelectorQuery().select('#scroll').scrollOffset().exec();
            };"#,
    )
    .expect("selector scroll facade evaluates");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("selector scroll query is queued");
    let events = engine
        .drain_host_events()
        .expect("selector event is drained");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.createSelectorQuery");
    assert_eq!(event["options"]["queries"][0]["selector"], "#scroll");
    assert_eq!(event["options"]["queries"][0]["operation"], "scrollOffset");
    assert_eq!(event["options"]["queries"].as_array().unwrap().len(), 1);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn selector_query_fields_and_viewport_are_explicit_operations() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"Page({});
            __container_set_current_pages([0], [{index:0,instanceId:1}]);
            __container_registration_module_id = 'selector:fields';
            __container_managed_component_modules['selector:fields'] = true;
            Component({});
            __container_registration_module_id = null;
            __container_reconcile_components({version:1,phase:'prepare',pageId:1,instances:[{
              scopeId:'component',moduleId:'selector:fields',parentScopeId:null,ownerScopeId:null,properties:{}
            }],remove:[]});
            exports.run = function() {
              wx.createSelectorQuery().select('.card').in(__container_component_scopes.component).fields({
                properties: ['aria-label'], computedStyle: ['color'], mark: true,
                node: true, context: true
              }).exec();
              wx.createSelectorQuery().selectViewport().fields({ rect: true, size: true }).exec();
            };"#,
        )
        .expect("selector fields facade evaluates");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("selector fields calls are queued");
    let events = engine
        .drain_host_events()
        .expect("selector events are drained");
    let events = events[0]["events"].as_array().expect("event batch");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["options"]["queries"][0]["operation"], "fields");
    assert_eq!(events[0]["options"]["queries"][0]["scopeId"], "component");
    assert_eq!(
        events[0]["options"]["queries"][0]["fields"]["computedStyle"][0],
        "color"
    );
    assert_eq!(events[1]["options"]["queries"][0]["target"], "viewport");
    assert_eq!(events[1]["options"]["queries"][0]["operation"], "fields");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn observers_validate_and_cross_the_provider_boundary() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              const intersection = wx.createIntersectionObserver({ thresholds: [0.5] })
                .relativeToViewport({ top: 4 });
              intersection.observe('.hero', function(value) { (globalThis.__intersection || (globalThis.__intersection = [])).push(value); });
              const media = wx.createMediaQueryObserver();
              media.observe({ minWidth: 320, orientation: 'portrait' }, function(value) { (globalThis.__media || (globalThis.__media = [])).push(value); });
              return [wx.canIUse('wx.createIntersectionObserver'), wx.canIUse('wx.createMediaQueryObserver')];
            };
            exports.state = function() { return [globalThis.__intersection, globalThis.__media]; };"#,
        )
        .expect("observer facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("observer calls are queued");
    assert_eq!(
        result,
        vec![serde_json::json!(true), serde_json::json!(true)]
    );
    let events = engine.drain_host_events().expect("observer events drain");
    let values = events[0]["events"].as_array().expect("event list");
    assert_eq!(values.len(), 2);
    assert_eq!(values[0]["name"], "wx.createIntersectionObserver");
    assert_eq!(values[0]["options"]["action"], "observe");
    assert_eq!(values[0]["options"]["selector"], ".hero");
    assert_eq!(
        values[0]["options"]["options"]["relativeToViewport"]["top"],
        4
    );
    assert_eq!(values[1]["name"], "wx.createMediaQueryObserver");
    assert_eq!(values[1]["options"]["descriptor"]["minWidth"], 320);
    assert_eq!(
        values[1]["options"]["descriptor"]["orientation"],
        "portrait"
    );
    let intersection_id = values[0]["id"].as_u64().unwrap();
    let media_id = values[1]["id"].as_u64().unwrap();
    for (id, value) in [
        (
            intersection_id,
            serde_json::json!({"matches": true, "intersectionRatio": 1.0}),
        ),
        (media_id, serde_json::json!({"matches": false})),
    ] {
        container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_resolve_api".into(),
            },
            vec![serde_json::json!(id), value, serde_json::Value::Null],
        )
        .expect("observer response resolves");
    }
    container_core::JsEngine::drain_microtasks(&mut engine).expect("observer callbacks drain");
    let before = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "state".into(),
        },
        Vec::new(),
    )
    .expect("acknowledgement state reads");
    assert_eq!(
        before,
        vec![serde_json::Value::Null, serde_json::Value::Null]
    );
    let acknowledged = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global { name: "__container_notify_observers".into() },
            vec![serde_json::json!([
                {"observerId":values[0]["options"]["observerId"],"subscriptionId":values[0]["options"]["subscriptionId"],"value":{"intersectionRatio":1}},
                {"observerId":values[1]["options"]["observerId"],"subscriptionId":values[1]["options"]["subscriptionId"],"value":{"matches":false}},
                {"observerId":values[0]["options"]["observerId"],"subscriptionId":values[0]["options"]["subscriptionId"],"value":{"intersectionRatio":0.25}},
                {"observerId":values[1]["options"]["observerId"],"subscriptionId":values[1]["options"]["subscriptionId"],"value":{"matches":true}}
            ])],
        ).expect("committed observation batch dispatches");
    assert_eq!(
        acknowledged,
        vec![serde_json::json!({"delivered":4,"ignored":0})]
    );
    let state = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "state".into(),
        },
        Vec::new(),
    );
    assert_eq!(
        state.unwrap(),
        vec![
            serde_json::json!([{"intersectionRatio": 1}, {"intersectionRatio": 0.25}]),
            serde_json::json!([{"matches": false}, {"matches": true}]),
        ]
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn intersection_observer_supports_component_scope_and_rejects_invalid_options() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              const observer = wx.createIntersectionObserver(
                { __scopeId: 'component-42' },
                { thresholds: [0, 0.5, 1], observeAll: true }
              ).relativeTo('.viewport', { left: 1.5, bottom: -2 });
              observer.observe('.hero', function() {});
              let invalid = null;
              try { wx.createIntersectionObserver({ thresholds: [1.1] }); }
              catch (error) { invalid = { code: error.code, api: error.api }; }
              return invalid;
            };"#,
    )
    .expect("component-scoped observer facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("component-scoped observer is queued");
    assert_eq!(
        result,
        vec![serde_json::json!({
            "code": "ERR_INVALID_REQUEST",
            "api": "wx.createIntersectionObserver"
        })]
    );
    let events = engine.drain_host_events().expect("observer event drains");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.createIntersectionObserver");
    assert_eq!(event["options"]["options"]["scopeId"], "component-42");
    assert_eq!(event["options"]["options"]["observeAll"], true);
    assert_eq!(
        event["options"]["options"]["relativeTo"]["selector"],
        ".viewport"
    );
    assert_eq!(
        event["options"]["options"]["relativeTo"]["margins"]["left"],
        1.5
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn media_query_observer_uses_descriptor_scope_and_disconnect() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              const page = Page({});
              page.__scopeId = 'page-7';
              const observer = page.createMediaQueryObserver();
              observer.observe({ minWidth: 320, maxHeight: 1000, orientation: 'portrait' }, function(value) {
                globalThis.__media = value;
              });
              observer.disconnect();
              let invalid = null;
              try { page.createMediaQueryObserver().observe('min-width', function() {}); }
              catch (error) { invalid = { code: error.code, api: error.api }; }
              return invalid;
            };
            exports.state = function() { return globalThis.__media; };"#,
        )
        .expect("media observer facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("media observer calls are queued");
    assert_eq!(
        result,
        vec![serde_json::json!({
            "code": "ERR_INVALID_REQUEST",
            "api": "wx.createMediaQueryObserver"
        })]
    );
    let events = engine.drain_host_events().expect("media events drain");
    let values = events[0]["events"].as_array().expect("event list");
    assert_eq!(values.len(), 2);
    assert_eq!(values[0]["name"], "wx.createMediaQueryObserver");
    assert_eq!(values[0]["options"]["action"], "observe");
    assert_eq!(values[0]["options"]["scopeId"], "page-7");
    assert_eq!(values[0]["options"]["descriptor"]["minWidth"], 320);
    assert_eq!(values[1]["options"]["action"], "disconnect");
    let observe_id = values[0]["id"].as_u64().unwrap();
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_resolve_api".into(),
        },
        vec![
            observe_id.into(),
            serde_json::json!({"matches": true}),
            serde_json::Value::Null,
        ],
    )
    .expect("media response resolves");
    container_core::JsEngine::drain_microtasks(&mut engine).expect("media callback drains");
    let late = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global { name: "__container_notify_observers".into() },
            vec![serde_json::json!([{"observerId":values[0]["options"]["observerId"],"subscriptionId":values[0]["options"]["subscriptionId"],"value":{"matches":true}}])],
        ).expect("late media result is ignored");
    assert_eq!(late, vec![serde_json::json!({"delivered":0,"ignored":1})]);
    let state = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "state".into(),
        },
        Vec::new(),
    )
    .expect("media state reads");
    assert_eq!(state, vec![serde_json::Value::Null]);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn observer_batches_are_persistent_isolated_and_revocable() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(&mut engine, br#"
            let first, media;
            const trace = [];
            exports.run = function() {
                first = wx.createIntersectionObserver().relativeToViewport();
                first.observe('.a', function(value) {
                    'use strict';
                    if (this !== undefined) throw new Error('observer callback must remain unbound');
                    trace.push(['a', value]);
                    if (value.sequence === 1) throw new Error('observer callback');
                });
                first.observe('.b', function(value) { trace.push(['b', value]); first.disconnect(); });
                media = wx.createMediaQueryObserver();
                media.observe({ minWidth: 100 }, function(value) { trace.push(['media', value]); });
            };
            exports.state = function() { return trace; };
        "#).expect("persistent observer fixture loads");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("observer subscriptions register");
    let events = engine
        .drain_host_events()
        .expect("registration batch drains");
    let requests = events[0]["events"].as_array().unwrap();
    assert_eq!(requests.len(), 3);
    let ids: Vec<_> = requests
        .iter()
        .map(|request| {
            (
                request["options"]["observerId"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                request["options"]["subscriptionId"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(ids[0].0, ids[1].0);
    assert_ne!(ids[0].1, ids[1].1);
    assert_ne!(ids[0].0, ids[2].0);
    for request in requests {
        container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_resolve_api".into(),
            },
            vec![
                request["id"].clone(),
                serde_json::json!({"errMsg":"registered:ok"}),
                serde_json::Value::Null,
            ],
        )
        .expect("registration acknowledges");
    }
    container_core::JsEngine::drain_microtasks(&mut engine).expect("acknowledgements settle");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_notify_observers".into(),
        },
        vec![serde_json::json!([
            {"observerId":ids[0].0,"subscriptionId":ids[0].1,"value":{"sequence":1}},
            {"observerId":ids[2].0,"subscriptionId":ids[2].1,"value":{"matches":true}},
            {"observerId":ids[0].0,"subscriptionId":ids[0].1,"value":{"sequence":2}},
            {"observerId":ids[1].0,"subscriptionId":ids[1].1,"value":{"sequence":3}},
            {"observerId":ids[0].0,"subscriptionId":ids[0].1,"value":{"sequence":4}},
            {"observerId":"missing","subscriptionId":"missing","value":{}}
        ])],
    )
    .expect("callbacks do not abort batch");
    assert_eq!(result, vec![serde_json::json!({"delivered":4,"ignored":2})]);
    let state = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "state".into(),
        },
        Vec::new(),
    )
    .expect("persistent callback trace reads");
    assert_eq!(
        state,
        vec![
            serde_json::json!(["a",{"sequence":1}]),
            serde_json::json!(["media",{"matches":true}]),
            serde_json::json!(["a",{"sequence":2}]),
            serde_json::json!(["b",{"sequence":3}])
        ]
    );
    let drained = engine
        .drain_host_events()
        .expect("callback error and disconnect drain");
    assert_eq!(drained[0]["errors"].as_array().unwrap().len(), 1);
    assert_eq!(drained[0]["errors"][0]["message"], "observer callback");
    assert_eq!(drained[0]["events"][0]["options"]["action"], "disconnect");
    assert_eq!(drained[0]["events"][0]["options"]["observerId"], ids[0].0);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn observer_owner_cleanup_survives_throwing_page_and_component_hooks() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(&mut engine, br#"
            const trace = [];
            Page({
                onLoad() {
                    wx.createIntersectionObserver().relativeToViewport().observe('.item', function(value) { trace.push(value); });
                    this.createMediaQueryObserver().observe({ minWidth: 1 }, function(value) { trace.push(value); });
                },
                onUnload() { throw new Error('unload'); }
            });
            __container_registration_module_id = 'module:observer-cleanup.js';
            __container_managed_component_modules['module:observer-cleanup.js'] = true;
            Component({
                methods: { start() {
                    wx.createMediaQueryObserver().observe({ minWidth: 2 }, function(value) { trace.push(value); });
                    this.createIntersectionObserver().relativeToViewport().observe('.child', function(value) { trace.push(value); });
                } },
                detached() { throw new Error('detach'); }
            });
            __container_registration_module_id = null;
            let componentIndex = null;
            exports.run = function() {
                __container_set_current_pages([0, 0], [
                    { index:0, instanceId:71, route:'pages/index' },
                    { index:0, instanceId:72, route:'pages/index' }
                ]);
                __container_invoke_page_instance(71, 0, 'onLoad', []);
                __container_invoke_page_instance(72, 0, 'onLoad', []);
                // A real page-bound occurrence carries the private owner
                // incarnation; assigning public aliases does not register one.
                const mounted = __container_reconcile_components({version:1,phase:'prepare',pageId:72,instances:[{
                    scopeId:'component-72',moduleId:'module:observer-cleanup.js',
                    parentScopeId:null,ownerScopeId:null,properties:{}
                }],remove:[]});
                componentIndex = mounted.instances[0].index;
                __container_invoke_component(componentIndex, 'start', []);
            };
            exports.cleanup = function() {
                try { __container_invoke_page_instance(71, 0, 'onUnload', []); } catch (_) {}
                __container_invoke_component(componentIndex, 'detached', []);
            };
            exports.state = function() { return trace; };
        "#).expect("observer owner fixture loads");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("owned observers register");
    let registered = engine.drain_host_events().unwrap();
    let requests = registered[0]["events"].as_array().unwrap();
    assert_eq!(requests.len(), 6);
    for (index, page_id) in ["71", "71", "72", "72", "72", "72"].iter().enumerate() {
        assert_eq!(requests[index]["options"]["pageId"], *page_id);
    }
    assert_eq!(requests[4]["options"]["scopeId"], serde_json::Value::Null);
    assert_eq!(requests[5]["options"]["scopeId"], "component-72");
    assert_eq!(requests[5]["options"]["options"]["scopeId"], "component-72");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "cleanup".into(),
        },
        Vec::new(),
    )
    .expect("throwing cleanup hooks finish");
    let cleaned = engine.drain_host_events().unwrap();
    let disconnects = cleaned[0]["events"].as_array().unwrap();
    assert_eq!(disconnects.len(), 4);
    assert!(disconnects
        .iter()
        .all(|entry| entry["options"]["action"] == "disconnect"));
    let notifications: Vec<_> = requests
        .iter()
        .enumerate()
        .map(|(index, request)| {
            serde_json::json!({
                "observerId":request["options"]["observerId"],
                "subscriptionId":request["options"]["subscriptionId"],
                "value":{"index":index}
            })
        })
        .collect();
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_notify_observers".into(),
        },
        vec![serde_json::json!(notifications)],
    )
    .expect("only live owners are notified");
    assert_eq!(result, vec![serde_json::json!({"delivered":2,"ignored":4})]);
    let state = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "state".into(),
        },
        Vec::new(),
    )
    .unwrap();
    assert_eq!(
        state,
        vec![
            serde_json::json!({"index":2}),
            serde_json::json!({"index":3})
        ]
    );
    let released = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_disconnect_observers".into(),
        },
        vec![serde_json::json!({"pageId":72})],
    )
    .expect("runtime can revoke an owner in one batch");
    assert_eq!(released.len(), 2);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn intersection_roots_accumulate_and_native_mode_rejects_a_second_root() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(&mut engine, br#"
            exports.run = function() {
                const observer = wx.createIntersectionObserver({ thresholds:[0,0.5], initialRatio:0 })
                    .relativeTo('.parent', { top:1 }).relativeToViewport({ bottom:-2 }).relativeTo('.clip');
                observer.observe('.child', function() {});
                const native = wx.createIntersectionObserver({ nativeMode:true }).relativeToViewport();
                let error = null;
                try { native.relativeTo('.parent'); } catch (failure) { error = failure.code; }
                native.observe('.native', function() {});
                let invalid = null;
                try { wx.createIntersectionObserver({ nativeMode:'yes' }); } catch (failure) { invalid = failure.code; }
                return [error, invalid];
            };
        "#).expect("relative roots fixture loads");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .unwrap();
    assert_eq!(
        result,
        vec![
            serde_json::json!("ERR_INVALID_REQUEST"),
            serde_json::json!("ERR_INVALID_REQUEST")
        ]
    );
    let events = engine.drain_host_events().unwrap();
    let requests = events[0]["events"].as_array().unwrap();
    assert_eq!(
        requests[0]["options"]["options"]["relativeRoots"],
        serde_json::json!([
            {"kind":"node","selector":".parent","margins":{"top":1}},
            {"kind":"viewport","margins":{"bottom":-2}},
            {"kind":"node","selector":".clip","margins":{}}
        ])
    );
    assert_eq!(
        requests[1]["options"]["options"]["relativeRoots"],
        serde_json::json!([
            {"kind":"viewport","margins":{}}
        ])
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn canvas_context_batches_commands_until_draw() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              const ctx = wx.createCanvasContext('main');
              ctx.fillStyle = '#f00';
              ctx.setLineDash([2, 1], 3);
              ctx.fillRect(0, 0, 10, 20);
              return ctx.draw(function(result) { globalThis.__draw_result = result; });
            };"#,
    )
    .expect("canvas facade evaluates");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("canvas draw is queued");
    let events = engine.drain_host_events().expect("canvas event drains");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.canvas.draw");
    assert_eq!(event["options"]["canvasId"], "main");
    assert_eq!(event["options"]["commands"][0]["op"], "setFillStyle");
    assert_eq!(event["options"]["commands"][1]["op"], "setLineDash");
    assert_eq!(
        event["options"]["commands"][1]["args"],
        serde_json::json!([[2, 1], 3])
    );
    assert_eq!(event["options"]["commands"][2]["op"], "fillRect");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn menu_button_sync_api_reports_explicit_unsupported_capability() {
    let mut engine = QuickJsEngine::default();
    engine
        .set_capabilities(&std::collections::BTreeMap::new())
        .expect("empty capability map installs");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              try { wx.getMenuButtonBoundingClientRect(); return 'unexpected'; }
              catch (error) { return { code: error.code, api: error.api, canUse: wx.canIUse('wx.getMenuButtonBoundingClientRect') }; }
            };"#,
        )
        .expect("menu button unsupported fixture evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("unsupported sync call is handled");
    assert_eq!(
        result,
        vec![serde_json::json!({
            "code": "ERR_UNSUPPORTED_CAPABILITY",
            "api": "wx.getMenuButtonBoundingClientRect",
            "canUse": false
        })]
    );
    let events = engine
        .drain_host_events()
        .expect("unsupported error drains");
    assert_eq!(
        events[0]["errors"][0]["api"],
        "wx.getMenuButtonBoundingClientRect"
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn app_authorize_setting_sync_api_reports_explicit_unsupported_capability() {
    let mut engine = QuickJsEngine::default();
    engine
        .set_capabilities(&std::collections::BTreeMap::new())
        .expect("empty capability map installs");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              try { wx.getAppAuthorizeSetting(); return 'unexpected'; }
              catch (error) { return { code: error.code, api: error.api, canUse: wx.canIUse('wx.getAppAuthorizeSetting') }; }
            };"#,
        )
        .expect("app authorize setting unsupported fixture evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("unsupported sync call is handled");
    assert_eq!(
        result,
        vec![serde_json::json!({
            "code": "ERR_UNSUPPORTED_CAPABILITY",
            "api": "wx.getAppAuthorizeSetting",
            "canUse": false
        })]
    );
    let events = engine
        .drain_host_events()
        .expect("unsupported error drains");
    assert_eq!(events[0]["errors"][0]["api"], "wx.getAppAuthorizeSetting");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn inner_audio_context_batches_stateful_commands_and_exposes_properties() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              const audio = wx.createInnerAudioContext();
              audio.src = 'https://example.test/song.mp3';
              audio.volume = 0.5;
              audio.loop = true;
              audio.play();
              return { canUse: wx.canIUse('wx.createInnerAudioContext'), src: audio.src, volume: audio.volume, loop: audio.loop, paused: audio.paused };
            };"#,
        )
        .expect("audio facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("audio commands are queued");
    assert_eq!(result[0]["canUse"], true);
    assert_eq!(result[0]["src"], "https://example.test/song.mp3");
    assert_eq!(result[0]["volume"], 0.5);
    assert_eq!(result[0]["loop"], true);
    assert_eq!(result[0]["paused"], true);
    let events = engine.drain_host_events().expect("audio events drain");
    let calls = &events[0]["events"];
    assert_eq!(calls[0]["name"], "wx.innerAudioContext");
    assert_eq!(calls[0]["options"]["command"], "create");
    assert_eq!(calls[1]["options"]["command"], "set");
    assert_eq!(calls[1]["options"]["src"], "https://example.test/song.mp3");
    assert_eq!(calls[2]["options"]["volume"], 0.5);
    assert_eq!(calls[3]["options"]["loop"], true);
    assert_eq!(calls[4]["options"]["command"], "play");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn audio_context_controls_component_audio_through_provider() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              const audio = wx.createAudioContext('intro');
              audio.setSrc('https://example.test/intro.mp3');
              audio.play();
              audio.seek(2.5);
              return { canUse: wx.canIUse('wx.createAudioContext'), hasSetSrc: typeof audio.setSrc === 'function', hasSeek: typeof audio.seek === 'function' };
            };"#,
        )
        .expect("audio context facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("audio context commands are queued");
    assert_eq!(result[0]["canUse"], true);
    assert_eq!(result[0]["hasSetSrc"], true);
    assert_eq!(result[0]["hasSeek"], true);
    let events = engine
        .drain_host_events()
        .expect("audio context events drain");
    let calls = &events[0]["events"];
    assert_eq!(calls[0]["name"], "wx.audioContext");
    assert_eq!(calls[0]["options"]["command"], "create");
    assert_eq!(calls[1]["options"]["command"], "set");
    assert_eq!(calls[1]["options"]["src"], "https://example.test/intro.mp3");
    assert_eq!(calls[2]["options"]["command"], "play");
    assert_eq!(calls[3]["options"]["command"], "seek");
    assert_eq!(calls[3]["options"]["position"], 2.5);
    assert_eq!(calls[0]["options"]["contextId"], "component-audio-intro");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn video_context_batches_transport_and_ui_commands() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              const video = wx.createVideoContext('hero');
              video.play(); video.seek(4.5); video.playbackRate(1.25);
              video.sendDanmu({ text: 'hello', color: '#fff' });
              video.requestFullScreen({ direction: 'vertical' });
              video.hideStatusBar();
              return { canUse: wx.canIUse('wx.createVideoContext'), methods: [typeof video.play, typeof video.sendDanmu] };
            }"#,
        ).expect("video facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("video commands are queued");
    assert_eq!(result[0]["canUse"], true);
    assert_eq!(
        result[0]["methods"],
        serde_json::json!(["function", "function"])
    );
    let events = engine.drain_host_events().expect("video events drain");
    let calls = &events[0]["events"];
    assert_eq!(calls[0]["name"], "wx.videoContext");
    assert_eq!(calls[0]["options"]["command"], "create");
    assert_eq!(calls[1]["options"]["command"], "play");
    assert_eq!(calls[2]["options"]["position"], 4.5);
    assert_eq!(calls[3]["options"]["rate"], 1.25);
    assert_eq!(calls[4]["options"]["text"], "hello");
    assert_eq!(calls[5]["options"]["direction"], "vertical");
    assert_eq!(calls[6]["options"]["command"], "hideStatusBar");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn camera_context_batches_capture_commands_without_fabricating_frames() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              const camera = wx.createCameraContext();
              const listener = camera.onCameraFrame(function() {});
              camera.takePhoto({ quality: 'low', fail: function() {} });
              camera.startRecord({ timeout: 12 });
              camera.stopRecord();
              listener.start();
              return { canUse: wx.canIUse('wx.createCameraContext'), methods: [
                typeof camera.takePhoto, typeof camera.startRecord, typeof camera.stopRecord,
                typeof camera.onCameraFrame, typeof listener.start, typeof listener.stop
              ] };
            };"#,
    )
    .expect("camera facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("camera commands are queued");
    assert_eq!(result[0]["canUse"], true);
    assert_eq!(
        result[0]["methods"],
        serde_json::json!(["function", "function", "function", "function", "function", "function"])
    );
    let events = engine.drain_host_events().expect("camera events drain");
    let calls = &events[0]["events"];
    assert_eq!(calls[0]["name"], "wx.cameraContext");
    assert_eq!(calls[0]["options"]["command"], "create");
    assert_eq!(calls[1]["options"]["command"], "takePhoto");
    assert_eq!(calls[1]["options"]["quality"], "low");
    assert_eq!(calls[2]["options"]["command"], "startRecord");
    assert_eq!(calls[2]["options"]["timeout"], 12);
    assert_eq!(calls[3]["options"]["command"], "stopRecord");
    assert_eq!(calls[4]["options"]["command"], "frameStart");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn connect_socket_returns_task_and_batches_provider_open_request() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              const task = wx.connectSocket({ url: 'wss://example.test/socket', protocols: ['json'] });
              task.onOpen(function(value) { globalThis.__socket_open = value; });
              task.onMessage(function(value) { globalThis.__socket_message = value; });
              return { canUse: wx.canIUse('wx.connectSocket'), readyState: task.readyState,
                hasSend: typeof task.send === 'function', hasClose: typeof task.close === 'function' };
            };"#,
        )
        .expect("socket facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("socket request is queued");
    assert_eq!(result[0]["canUse"], true);
    assert_eq!(result[0]["readyState"], 0);
    assert_eq!(result[0]["hasSend"], true);
    assert_eq!(result[0]["hasClose"], true);
    let events = engine.drain_host_events().expect("socket event drains");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.connectSocket");
    assert_eq!(event["options"]["url"], "wss://example.test/socket");
    assert_eq!(event["options"]["protocols"][0], "json");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn offscreen_canvas_batches_isolated_surface_draw() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              const canvas = wx.createOffscreenCanvas({ type: '2d', width: 10, height: 6 });
              const context = canvas.getContext('2d');
              context.fillStyle = '#ff0000';
              context.fillRect(0, 0, 2, 3);
              context.draw();
              return { width: canvas.width, height: canvas.height, canUse: wx.canIUse('wx.createOffscreenCanvas') };
            };"#,
        )
        .expect("offscreen canvas facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("offscreen canvas draw queues");
    assert_eq!(
        result,
        vec![serde_json::json!({"width": 10, "height": 6, "canUse": true})]
    );
    let events = engine
        .drain_host_events()
        .expect("offscreen draw event drains");
    let event = &events[0]["events"][0];
    assert_eq!(event["name"], "wx.canvas.draw");
    assert_eq!(event["options"]["width"], 10);
    assert_eq!(event["options"]["height"], 6);
    assert!(event["options"]["canvasId"]
        .as_str()
        .unwrap()
        .starts_with("__offscreen_"));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn animation_exports_chained_steps_and_clears_after_export() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              const animation = wx.createAnimation({ duration: 300, timingFunction: 'linear' });
              const first = animation.translateX(24).opacity(0.5).step({ delay: 20 });
              const second = first.height('auto').scale(1.1).step();
              return [second.export(), second.export(), wx.canIUse('wx.createAnimation')];
            };"#,
    )
    .expect("animation facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("animation call succeeds");
    assert_eq!(result[0]["actions"][0]["animates"][0]["type"], "translateX");
    assert_eq!(
        result[0]["actions"][0]["animates"][1]["args"],
        serde_json::json!([0.5])
    );
    assert_eq!(result[0]["actions"][0]["option"]["delay"], 20);
    assert_eq!(
        result[0]["actions"][1]["animates"][1]["args"],
        serde_json::json!([1.1, 1.1])
    );
    assert_eq!(result[0]["actions"][1]["option"]["duration"], 300);
    assert_eq!(
        result[0]["actions"][1]["option"]["timingFunction"],
        "linear"
    );
    assert_eq!(
        result[0]["actions"][1]["option"]["transformOrigin"],
        "50% 50% 0"
    );
    assert_eq!(result[1], serde_json::json!({"actions": []}));
    assert_eq!(result[2], true);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn animation_defaults_match_wechat_step_options() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"exports.run = function() {
              const animation = wx.createAnimation();
              animation.opacity(0.25).step();
              const nullish = wx.createAnimation({
                delay: null, duration: null, timingFunction: null,
                transformOrigin: null
              });
              nullish.opacity(0.5).step();
              return [animation.export(), nullish.export()];
            };"#,
    )
    .expect("animation defaults fixture evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("animation defaults call succeeds");
    assert_eq!(
        result[0]["actions"][0]["option"],
        serde_json::json!({
            "delay": 0,
            "duration": 400,
            "timingFunction": "linear",
            "transformOrigin": "50% 50% 0"
        })
    );
    assert_eq!(
        result[1]["actions"][0]["option"],
        result[0]["actions"][0]["option"]
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn animation_reports_explicit_error_when_capability_is_unsupported() {
    let mut engine = QuickJsEngine::default();
    let mut capabilities = std::collections::BTreeMap::new();
    capabilities.insert("wx.createAnimation".to_string(), "unsupported".to_string());
    engine
        .set_capabilities(&capabilities)
        .expect("capability map installs");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              try { wx.createAnimation(); return 'unexpected'; }
              catch (error) { return { code: error.code, canUse: wx.canIUse('wx.createAnimation') }; }
            };"#,
        )
        .expect("animation unsupported fixture evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("unsupported animation call is handled");
    assert_eq!(result[0]["code"], "ERR_UNSUPPORTED_CAPABILITY");
    assert_eq!(result[0]["canUse"], false);
    let events = engine.drain_host_events().expect("error event drains");
    assert_eq!(events[0]["errors"][0]["api"], "wx.createAnimation");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn page_event_dispatch_invokes_handler_with_dataset_and_phase() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"Page({ onTap(event) {
                return { type: event.type, phase: event.phase, id: event.currentTarget.dataset.id, x: event.detail.x };
              } });"#,
        )
        .expect("page registration evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_page_event".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!({
                "type": "tap",
                "handlers": {"button": "onTap"},
                "dispatches": [{
                    "phase": "target",
                    "currentTarget": "button",
                    "target": "button",
                    "dataset": {"id": "save"},
                    "detail": {"x": 4}
                }]
            }),
        ],
    )
    .expect("page event dispatch is callable");
    assert_eq!(
        result,
        vec![serde_json::json!({
            "currentTarget": "button",
            "phase": "target",
            "handler": "onTap",
            "result": {"type": "tap", "phase": "target", "id": "save", "x": 4}
        })]
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn page_event_dispatch_preserves_native_touch_end_arrays() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"Page({onEnd:function(event) {
                return {touches:event.touches, changedTouches:event.changedTouches, timeStamp:event.timeStamp};
            }});"#,
        )
        .unwrap();
    let touch = serde_json::json!({"identifier":4,"clientX":2,"clientY":3,"pageX":2,"pageY":3});
    let result = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_invoke_page_event".into(),
            },
            vec![
                serde_json::json!(0),
                serde_json::json!({"type":"touchend","timeStamp":20,"touches":[],"changedTouches":[touch],
                    "handlers":{"button":"onEnd"},"dispatches":[{"phase":"target","currentTarget":"button","target":"button"}]}),
            ],
        )
        .unwrap();
    assert_eq!(result[0]["result"]["touches"], serde_json::json!([]));
    assert_eq!(
        result[0]["result"]["changedTouches"],
        serde_json::json!([touch])
    );
    assert_eq!(result[0]["result"]["timeStamp"], 20);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn page_event_uses_phase_bound_handlers_and_catch_after_listener_error() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
        &mut engine,
        br#"Page({
                onCapture(event) { return 'capture:' + event.phase; },
                onBubble(event) { return 'bubble:' + event.phase; },
                onTarget() { return 'target'; },
                onLegacy() { return 'legacy'; },
                onCatch() { throw new Error('catch listener failed'); }
              });"#,
    )
    .expect("page registration evaluates");
    let result = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_invoke_page_event".into(),
            },
            vec![
                serde_json::json!(0),
                serde_json::json!({
                    "handler": "onTarget",
                    "handlers": {"root": "onLegacy"},
                    "dispatches": [
                        {"phase": "capture", "currentTarget": "root", "target": "button", "handler": "onCapture"},
                        {"phase": "target", "currentTarget": "button", "target": "button", "handler": ""},
                        {"phase": "bubble", "currentTarget": "root", "target": "button", "handler": "onBubble"}
                    ]
                }),
            ],
        )
        .expect("phase-bound page event dispatch succeeds");
    assert_eq!(result.len(), 3);
    assert_eq!(result[0]["handler"], "onCapture");
    assert_eq!(result[0]["result"], "capture:capture");
    assert_eq!(result[1]["handler"], "onTarget");
    assert_eq!(result[2]["handler"], "onBubble");
    assert_eq!(result[2]["result"], "bubble:bubble");

    let caught = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_invoke_page_event".into(),
            },
            vec![
                serde_json::json!(0),
                serde_json::json!({"dispatches": [
                    {"phase": "target", "currentTarget": "button", "target": "button", "handler": "onCatch", "catch": true},
                    {"phase": "bubble", "currentTarget": "root", "target": "button", "handler": "onBubble"}
                ]}),
            ],
        )
        .expect("catch listener error is recorded");
    assert_eq!(caught.len(), 1);
    assert_eq!(caught[0]["handler"], "onCatch");
    assert_eq!(caught[0]["error"], "catch listener failed");
    assert_eq!(caught[0]["propagationStopped"], true);
    assert_eq!(caught[0]["dispatchIndex"], 0);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_explicit_owner_cancellation_rethrows_original_error_but_default_dispatch_reports() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"const failure = new Error('owner cancel failed');
              failure.code = 'APP_CANCEL_FAILED';
              const trace = [];
              const observedErrors = [];
              wx.onError(function(message) { observedErrors.push(message); });
              Page({
                onFirst() { trace.push('first'); throw failure; },
                onLast() { trace.push('last'); return 'continued'; }
              });
              const event = {type:'touchcancel',rethrowHandlerError:true,dispatches:[
                {phase:'target',currentTarget:'button',target:'button',handler:'onFirst'},
                {phase:'bubble',currentTarget:'root',target:'button',handler:'onLast'}
              ]};
              exports.run = function() {
                const ordinary = globalThis.__container_invoke_page_event(0, event);
                let caught;
                try { globalThis.__container_invoke_page_event(0, event, true); }
                catch (error) { caught = error; }
                return {ordinary,trace,sameError:caught === failure,code:caught && caught.code,observedErrors};
              };
              exports.uncaught = function() {
                return globalThis.__container_invoke_page_event(0, event, true);
              };
              exports.inspect = function() { return {trace,observedErrors}; };"#,
        )
        .expect("owner cancellation fixture registers");
    let values = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("fixture catches the original strict cancellation error");
    let value = &values[0];
    assert_eq!(
        value["sameError"], true,
        "the thrown JS object must not be reconstructed"
    );
    assert_eq!(value["code"], "APP_CANCEL_FAILED");
    assert_eq!(
        value["trace"],
        serde_json::json!(["first", "last", "first"])
    );
    assert_eq!(value["ordinary"][0]["error"], "owner cancel failed");
    assert_eq!(value["ordinary"][1]["result"], "continued");
    assert_eq!(
        value["observedErrors"],
        serde_json::json!(["owner cancel failed"])
    );
    let events = engine
        .drain_host_events()
        .expect("the ordinary error remains reported");
    let errors = events
        .iter()
        .filter_map(|event| event["errors"].as_array())
        .flatten()
        .filter(|error| error["message"] == "owner cancel failed")
        .count();
    assert_eq!(
        errors, 1,
        "an internally caught strict throw is not reported"
    );
    // Reusing the exact Error in separate failed native calls must report
    // once per throw. Identity-based deduplication would lose the second.
    for attempt in 0..2 {
        container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Module {
                id: module,
                export: "uncaught".into(),
            },
            Vec::new(),
        )
        .expect_err("strict uncaught failure crosses the real native call boundary");
        let events = engine.drain_host_events().expect("strict error drains");
        let errors = events
            .iter()
            .filter_map(|event| event["errors"].as_array())
            .flatten()
            .filter(|error| error["message"] == "owner cancel failed")
            .count();
        assert_eq!(
            errors, 1,
            "one retained boundary report per failed native call: {events:?}"
        );
        let values = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Module {
                id: module,
                export: "inspect".into(),
            },
            Vec::new(),
        )
        .expect("error reporting does not poison the realm");
        let state = &values[0];
        assert_eq!(
            state["observedErrors"].as_array().unwrap().len(),
            attempt + 2
        );
        assert!(state["observedErrors"]
            .as_array()
            .unwrap()
            .iter()
            .all(|message| message == "owner cancel failed"));
        assert_eq!(state["trace"].as_array().unwrap().len(), attempt + 4);
        assert_eq!(state["trace"].as_array().unwrap().last().unwrap(), "first");
    }
}

#[cfg(feature = "quickjs-native")]
#[test]
fn page_event_controls_stop_propagation_and_prevent_default() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"globalThis.__trace = [];
              Page({
                onRoot(event) { __trace.push('root'); return event.defaultPrevented; },
                onPanel(event) { __trace.push('panel'); return event.defaultPrevented; },
                onButton(event) {
                  __trace.push('button');
                  event.preventDefault();
                  event.stopPropagation();
                  return { defaultPrevented: event.defaultPrevented, cancelBubble: event.cancelBubble, mark: event.mark };
                }
              });"#,
        )
        .expect("page registration evaluates");
    let result = container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_invoke_page_event".into(),
            },
            vec![
                serde_json::json!(0),
                serde_json::json!({
                    "type": "tap",
                    "handlers": {"root": "onRoot", "panel": "onPanel", "button": "onButton"},
                    "dispatches": [
                        {"phase": "capture", "currentTarget": "root", "target": "button"},
                        {"phase": "capture", "currentTarget": "panel", "target": "button"},
                        {"phase": "target", "currentTarget": "button", "target": "button", "mark": {"source": "fixture"}},
                        {"phase": "bubble", "currentTarget": "panel", "target": "button"},
                        {"phase": "bubble", "currentTarget": "root", "target": "button"}
                    ]
                }),
            ],
        )
        .expect("page event dispatch is callable");
    let rows = &result;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["currentTarget"], "root");
    assert_eq!(rows[1]["currentTarget"], "panel");
    assert_eq!(rows[2]["currentTarget"], "button");
    assert_eq!(rows[2]["propagationStopped"], true);
    assert_eq!(rows[2]["dispatchIndex"], 2);
    assert_eq!(rows[2]["result"]["defaultPrevented"], true);
    assert_eq!(rows[2]["result"]["cancelBubble"], true);
    assert_eq!(rows[2]["result"]["mark"]["source"], "fixture");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn app_show_and_hide_listeners_are_dispatched_once_per_hook() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"wx.onAppShow(function(options) { globalThis.__show_scene = options.scene; });
              wx.onAppHide(function() { globalThis.__hide_seen = true; });
              App({ onShow() { return globalThis.__show_scene || null; }, onHide() { return globalThis.__hide_seen || false; } });"#,
        )
        .expect("listener registration evaluates");
    let show = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_app".into(),
        },
        vec![
            serde_json::json!("onShow"),
            serde_json::json!([{ "scene": 1001 }]),
        ],
    )
    .expect("show hook is callable");
    assert_eq!(show, vec![serde_json::Value::Null]);
    let hide = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_app".into(),
        },
        vec![serde_json::json!("onHide"), serde_json::json!([])],
    )
    .expect("hide hook is callable");
    assert_eq!(hide, vec![serde_json::json!(false)]);
    let hide_after_dispatch = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_app".into(),
        },
        vec![serde_json::json!("onHide"), serde_json::json!([])],
    )
    .expect("second hide hook is callable");
    assert_eq!(hide_after_dispatch, vec![serde_json::json!(true)]);
    let effects = engine
        .drain_host_events()
        .expect("listener event is drained");
    let events = effects[0]["events"].as_array().expect("events array");
    assert_eq!(events[0]["type"], "app.listener");
    assert_eq!(events[0]["name"], "show");
    assert_eq!(events[1]["name"], "hide");
    assert_eq!(events[2]["name"], "hide");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn component_behaviors_properties_and_observers_are_preserved() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"
              const Base = Behavior({ data: { fromBehavior: true }, methods: { ping() { return 'pong'; } } });
              Component({ behaviors: [Base], data: { profile: { name: 'Ada' }, items: [{ label: 'one' }] }, properties: { title: { type: String, value: 'Default' } }, observers: { 'title': function(value) { this.observed = value; } }, lifetimes: { created() { this.created = true; } } });
            "#,
        )
        .expect("component registration evaluates");
    let snapshot = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_registration_snapshot".into(),
        },
        Vec::new(),
    )
    .expect("registration snapshot is callable");
    assert_eq!(snapshot[0]["components"], 1);
    let ping = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_component".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("ping"),
            serde_json::json!([]),
        ],
    )
    .expect("behavior method is callable");
    assert_eq!(ping, vec![serde_json::json!("pong")]);
    let observed = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_component_snapshot".into(),
        },
        vec![serde_json::json!(0)],
    );
    let observed = observed.expect("component snapshot is callable");
    assert_eq!(observed[0]["data"]["fromBehavior"], true);
    assert_eq!(observed[0]["properties"]["title"], "Default");
    assert_eq!(observed[0]["created"], true);
    container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_invoke_component".into(),
            },
            vec![
                serde_json::json!(0),
                serde_json::json!("setData"),
                serde_json::json!([{ "title": "Updated", "profile.name": "Lin", "items[1].label": "two", "": { "replacement": true } }]),
            ],
        )
        .expect("component setData is callable");
    let observed = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_component_snapshot".into(),
        },
        vec![serde_json::json!(0)],
    )
    .expect("component snapshot is callable");
    assert_eq!(observed[0]["observed"], "Updated");
    assert_eq!(observed[0]["data"]["profile"]["name"], "Lin");
    assert_eq!(observed[0]["data"]["items"][1]["label"], "two");
    assert!(observed[0]["data"].get("replacement").is_none());
}

#[cfg(feature = "quickjs-native")]
#[test]
fn component_event_retirement_disposes_orphans_without_reviving_reused_scopes() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"
              globalThis.__container_test_event_retirement = function() {
                __container_capabilities['Component.triggerEvent'] = 'partial';
                const received = [];
                Page({ receive(event) { received.push(event.detail); } });
                const page = __container_pages[0];
                page.__container_instance_id = 29;
                __container_page_instances['29'] = page;
                __container_current_page_instances = [page];
                __container_registration_module_id = 'module:event-retirement.js';
                __container_managed_component_modules['module:event-retirement.js'] = true;
                Component({ detached() { this.triggerEvent('change', 'detached'); } });
                __container_registration_module_id = null;
                const scope = 'event-retirement-child';
                const record = { scopeId: scope, moduleId: 'module:event-retirement.js',
                  parentScopeId: null, ownerScopeId: null, properties: {} };
                const node = { key: 'event:0', parentKey: null, ownerScopeId: null,
                  componentScopeId: scope, attributes: { id: 'child', bindchange: 'receive' },
                  dataset: {}, mark: {} };
                const prepare = { version: 1, pageId: 29, phase: 'prepare',
                  instances: [record], remove: [], eventNodes: [node] };
                const removeFrontier = { version: 1, pageId: 29, phase: 'publish',
                  instances: [], remove: [], eventNodes: [] };
                const dispose = { version: 1, pageId: 29, phase: 'dispose',
                  instances: [], remove: [scope, scope] };
                function failure(source) {
                  try { source.triggerEvent('change', 'stale'); return null; }
                  catch (error) { return error.code; }
                }
                __container_reconcile_components(prepare);
                const first = __container_component_scopes[scope];
                __container_reconcile_components(removeFrontier);
                const retired = __container_retiring_component_events['29'][scope];
                __container_reconcile_components(removeFrontier);
                const duplicateRetained = retired === __container_retiring_component_events['29'][scope];
                __container_reconcile_components(dispose);
                const firstCleared = !__container_retiring_component_events['29'];
                __container_reconcile_components(prepare);
                const second = __container_component_scopes[scope];
                second.triggerEvent('change', 'second');
                __container_reconcile_components(removeFrontier);
                // Simulate a registry entry already lost by another cleanup.
                // Its pending route must still be released by the requested
                // identity, although the disposer cannot run a hook for it.
                delete __container_component_scopes[scope];
                __container_components[second.__container_component_index] = null;
                __container_reconcile_components(dispose);
                const orphanCleared = !__container_retiring_component_events['29'];
                __container_reconcile_components(prepare);
                const third = __container_component_scopes[scope];
                third.triggerEvent('change', 'third');
                return { received: received, duplicateRetained: duplicateRetained,
                  firstCleared: firstCleared, orphanCleared: orphanCleared,
                  freshInstances: first !== second && second !== third,
                  firstFailure: failure(first), orphanFailure: failure(second),
                  errors: __container_errors.length };
              };
            "#,
        )
        .expect("retirement fixture loads");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_test_event_retirement".into(),
        },
        Vec::new(),
    )
    .expect("retirement fixture executes in the native engine");
    assert_eq!(
        result[0],
        serde_json::json!({
            "received": ["detached", "second", "third"],
            "duplicateRetained": true,
            "firstCleared": true,
            "orphanCleared": true,
            "freshInstances": true,
            "firstFailure": "ERR_INVALID_REQUEST",
            "orphanFailure": "ERR_INVALID_REQUEST",
            "errors": 0
        })
    );
}

#[cfg(feature = "quickjs-native")]
#[test]
fn component_instances_do_not_share_definition_state_or_properties() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"
              Component({
                data: { count: 0 },
                properties: { label: { type: String, value: 'default' } },
                lifetimes: {
                  created() { this.createdCount = (this.createdCount || 0) + 1; },
                  attached() { this.trace = (this.trace || []).concat('attached'); }
                },
                methods: {
                  bump() { this.setData({ count: this.data.count + 1 }); return this.data.count; },
                  read() { return { count: this.data.count, label: this.properties.label, created: this.createdCount, trace: this.trace }; }
                }
              });
            "#,
        )
        .expect("component definition evaluates");
    let first = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_create_component_instance".into(),
        },
        vec![serde_json::json!(0)],
    )
    .expect("first instance creates");
    let second = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_create_component_instance".into(),
        },
        vec![serde_json::json!(0)],
    )
    .expect("second instance creates");
    assert_eq!(first[0]["index"], 1);
    assert_eq!(second[0]["index"], 2);
    assert_eq!(
        first[0]["snapshot"]["lifecycle"],
        serde_json::json!(["created"])
    );
    let first_mount = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_mount_component".into(),
        },
        vec![serde_json::json!(1), serde_json::json!({"label": "first"})],
    )
    .expect("first instance mounts");
    let second_mount = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_mount_component".into(),
        },
        vec![serde_json::json!(2), serde_json::json!({"label": "second"})],
    )
    .expect("second instance mounts");
    assert_eq!(first_mount[0]["snapshot"]["properties"]["label"], "first");
    assert_eq!(second_mount[0]["snapshot"]["properties"]["label"], "second");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_component".into(),
        },
        vec![
            serde_json::json!(1),
            serde_json::json!("bump"),
            serde_json::json!([]),
        ],
    )
    .expect("first instance mutates");
    let first_read = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_component".into(),
        },
        vec![
            serde_json::json!(1),
            serde_json::json!("read"),
            serde_json::json!([]),
        ],
    )
    .expect("first instance reads");
    let second_read = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_component".into(),
        },
        vec![
            serde_json::json!(2),
            serde_json::json!("read"),
            serde_json::json!([]),
        ],
    )
    .expect("second instance reads");
    assert_eq!(first_read[0]["count"], 1);
    assert_eq!(second_read[0]["count"], 0);
    assert_eq!(first_read[0]["label"], "first");
    assert_eq!(second_read[0]["label"], "second");
    assert_eq!(first_read[0]["created"], 1);
    assert_eq!(second_read[0]["created"], 1);
    assert_eq!(first_read[0]["trace"], serde_json::json!(["attached"]));
    assert_eq!(second_read[0]["trace"], serde_json::json!(["attached"]));
    let definition = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_component_snapshot".into(),
        },
        vec![serde_json::json!(0)],
    )
    .expect("definition snapshot reads");
    assert_eq!(definition[0]["data"]["count"], 0);
    assert_eq!(definition[0]["properties"]["label"], "default");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn component_behavior_data_lifetimes_and_page_lifetimes_are_composed_in_order() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"
              const Base = Behavior({
                data() { return { fromBehavior: true }; },
                lifetimes: {
                  created() { (this.trace || (this.trace = [])).push('behavior-created'); },
                  attached() { this.trace.push('behavior-attached'); }
                },
                pageLifetimes: {
                  show(options) { this.pageScene = options.scene; }
                }
              });
              Component({
                behaviors: [Base],
                data() { return { fromComponent: true }; },
                lifetimes: {
                  created() { this.trace.push('component-created'); },
                  attached() { this.trace.push('component-attached'); }
                },
                methods: {
                  read() { return { data: this.data, trace: this.trace, pageScene: this.pageScene }; }
                }
              });
            "#,
        )
        .expect("component registration evaluates");
    let mounted = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_mount_component".into(),
        },
        vec![serde_json::json!(0), serde_json::json!({})],
    )
    .expect("component mounts");
    assert_eq!(
        mounted[0]["snapshot"]["lifecycle"],
        serde_json::json!(["created", "attached", "ready"])
    );
    let before = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_component".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("read"),
            serde_json::json!([]),
        ],
    )
    .expect("component method is callable");
    assert_eq!(before[0]["data"]["fromBehavior"], true);
    assert_eq!(before[0]["data"]["fromComponent"], true);
    assert_eq!(
        before[0]["trace"],
        serde_json::json!([
            "behavior-created",
            "component-created",
            "behavior-attached",
            "component-attached"
        ])
    );
    assert!(before[0]["pageScene"].is_null());
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_component".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("show"),
            serde_json::json!([{ "scene": 1001 }]),
        ],
    )
    .expect("page lifetime is callable");
    let after = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_component".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("read"),
            serde_json::json!([]),
        ],
    )
    .expect("component method is callable");
    assert_eq!(after[0]["pageScene"], 1001);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn component_mount_update_and_detach_have_stable_lifecycle_and_property_observers() {
    let mut engine = QuickJsEngine::default();
    container_core::JsEngine::load_module(
            &mut engine,
            br#"
              Component({
                data: { count: 0 },
                properties: {
                  title: { type: String, value: 'default', observer(next, previous) { this.descriptorObserved = [next, previous]; } }
                },
                observers: {
                  'title, count': function(title, count) { this.observed = [title, count]; }
                },
                lifetimes: {
                  created() { this.lifecycleMarker = 'created'; },
                  attached() { this.attachedMarker = true; },
                  ready() { this.readyMarker = true; },
                  detached() { this.detachedMarker = true; }
                },
                methods: { read() { return { lifecycleMarker: this.lifecycleMarker, attached: this.attachedMarker, ready: this.readyMarker, detached: this.detachedMarker, observed: this.observed, descriptorObserved: this.descriptorObserved }; } }
              });
            "#,
        )
        .expect("component registration evaluates");
    let mounted = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_mount_component".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!({"title": "first", "count": 1}),
        ],
    )
    .expect("component mounts");
    assert_eq!(
        mounted[0]["snapshot"]["lifecycle"],
        serde_json::json!(["created", "attached", "ready"])
    );
    assert_eq!(mounted[0]["snapshot"]["mounted"], true);
    let read = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_invoke_component".into(),
        },
        vec![
            serde_json::json!(0),
            serde_json::json!("read"),
            serde_json::json!([]),
        ],
    )
    .expect("component method is callable");
    assert_eq!(read[0]["observed"], serde_json::json!(["first", 1]));
    assert_eq!(
        read[0]["descriptorObserved"],
        serde_json::json!(["first", "default"])
    );
    let updated = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_update_component".into(),
        },
        vec![serde_json::json!(0), serde_json::json!({"title": "second"})],
    )
    .expect("component properties update");
    assert_eq!(updated[0]["changes"][0]["oldValue"], "first");
    let detached = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_unmount_component".into(),
        },
        vec![serde_json::json!(0)],
    )
    .expect("component detaches");
    assert_eq!(
        detached[0]["snapshot"]["lifecycle"],
        serde_json::json!(["created", "attached", "ready", "detached"])
    );
    assert_eq!(detached[0]["snapshot"]["mounted"], false);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn failed_module_does_not_consume_a_provider_module_id() {
    let mut engine = QuickJsEngine::default();
    let error = container_core::JsEngine::load_module(&mut engine, b"throw new Error('bad')")
        .expect_err("module must fail");
    assert_eq!(error.code, container_core::EngineErrorCode::ModuleLoad);
    assert_eq!(error.message, "bad");
    let module = container_core::JsEngine::load_module(&mut engine, b"exports.ok = () => true")
        .expect("second module evaluates");
    assert_eq!(module, container_core::ModuleId(1));
}

#[cfg(feature = "quickjs-native")]
#[test]
fn native_exception_diagnostics_never_execute_guest_hooks() {
    for source in [
            "const error = new Error(); Object.defineProperty(error, 'message', {get(){globalThis.hooks++; throw new Error('getter ran');}}); throw error;",
            "const error = new Error(); error.message = {toString(){globalThis.hooks++; return 'coerced';}}; throw error;",
            "const error = new Error(); delete error.message; Object.defineProperty(Error.prototype, 'message', {get(){globalThis.hooks++; return 'inherited';}}); throw error;",
            "const error = new Error('original'); Object.defineProperty(error, 'stack', {get(){globalThis.hooks++; return 'stack';}}); throw error;",
            "throw new Proxy(new Error('proxy'), {getOwnPropertyDescriptor(){globalThis.hooks++; throw new Error('proxy trap');}, get(){globalThis.hooks++; throw new Error('proxy get');}});",
        ] {
            let mut engine = QuickJsEngine::default();
            let source = format!("globalThis.hooks = 0; {source}");
            let error = container_core::JsEngine::load_module(&mut engine, source.as_bytes())
                .expect_err("fixture throws");
            assert_eq!(error.code, container_core::EngineErrorCode::ModuleLoad);
            if source.contains("new Error('original')") {
                assert_eq!(error.message, "original");
            } else {
                assert_eq!(error.message, "Exception generated by QuickJS");
            }
            let module = container_core::JsEngine::load_module(
                &mut engine,
                b"exports.read = function(){ return globalThis.hooks; };",
            )
            .unwrap();
            let hooks = container_core::JsEngine::call(
                &mut engine,
                container_core::CallTarget::Module {
                    id: module,
                    export: "read".into(),
                },
                vec![],
            )
            .unwrap();
            assert_eq!(hooks, vec![serde_json::json!(0)], "{source}");
            assert!(!engine.is_execution_faulted());
        }
    let mut engine = QuickJsEngine::default();
    let error = container_core::JsEngine::load_module(&mut engine, b"throw 'primitive failure';")
        .unwrap_err();
    assert_eq!(error.message, "primitive failure");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn get_current_pages_returns_active_page_objects_with_route_and_query() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"
              Page({ data: { count: 1 } });
              Page({ data: { count: 2 } });
              exports.read = function() {
                return getCurrentPages().map(function(page) {
                  return { route: page.route, options: page.options, count: page.data.count, hasSetData: typeof page.setData === 'function' };
                });
              };
            "#,
        )
        .expect("page registration evaluates");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_set_current_pages".into(),
        },
        vec![
            serde_json::json!([0, 1]),
            serde_json::json!([
                {"index": 0, "route": "pages/home", "options": {"from": "launch"}},
                {"index": 1, "route": "pages/detail", "options": {"id": "7"}}
            ]),
        ],
    )
    .expect("page stack installs");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "read".into(),
        },
        Vec::new(),
    )
    .expect("getCurrentPages evaluates");
    assert_eq!(
        result,
        vec![
            serde_json::json!({"route": "pages/home", "options": {"from": "launch"}, "count": 1, "hasSetData": true}),
            serde_json::json!({"route": "pages/detail", "options": {"id": "7"}, "count": 2, "hasSetData": true})
        ]
    );
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_set_current_pages".into(),
        },
        vec![serde_json::json!([1]), serde_json::json!([])],
    )
    .expect("page stack updates");
    let active = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "read".into(),
        },
        Vec::new(),
    )
    .expect("updated getCurrentPages evaluates");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["route"], "pages/detail");
}

#[cfg(feature = "quickjs-native")]
#[test]
fn get_current_pages_preserves_duplicate_route_instance_identity_and_data() {
    let mut engine = QuickJsEngine::default();
    let module = container_core::JsEngine::load_module(
        &mut engine,
        br#"
              Page({ data: { count: 0 } });
              exports.read = function() {
                const pages = getCurrentPages();
                return { same: pages[0] === pages[1], pages: pages.map(function(page) {
                  return { route: page.route, id: page.options.id, count: page.data.count };
                }) };
              };
              exports.bumpFirst = function() { getCurrentPages()[0].setData({ count: 1 }); };
            "#,
    )
    .expect("page registration evaluates");
    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Global {
            name: "__container_set_current_pages".into(),
        },
        vec![
            serde_json::json!([0, 0]),
            serde_json::json!([
                {"index": 0, "instanceId": 11, "route": "pages/detail", "options": {"id": "first"}},
                {"index": 0, "instanceId": 12, "route": "pages/detail", "options": {"id": "second"}}
            ]),
        ],
    )
    .expect("duplicate page stack installs");
    let before = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "read".into(),
        },
        Vec::new(),
    )
    .expect("duplicate page snapshot reads");
    assert_eq!(before[0]["same"], false);
    assert_eq!(before[0]["pages"][0]["id"], "first");
    assert_eq!(before[0]["pages"][1]["id"], "second");

    container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "bumpFirst".into(),
        },
        Vec::new(),
    )
    .expect("first page setData succeeds");
    let effects = engine.drain_host_events().expect("setData event drains");
    assert_eq!(effects[0]["events"][0]["pageId"], 11);
    let after = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "read".into(),
        },
        Vec::new(),
    )
    .expect("duplicate page snapshot re-reads");
    assert_eq!(after[0]["pages"][0]["count"], 1);
    assert_eq!(after[0]["pages"][1]["count"], 0);
}

#[cfg(feature = "quickjs-native")]
#[test]
fn permission_facade_preserves_subscription_settings_option_and_result() {
    let mut engine = QuickJsEngine::default();
    engine
        .set_capabilities(&std::collections::BTreeMap::from([
            ("wx.getSetting".to_owned(), "partial".to_owned()),
            ("wx.openSetting".to_owned(), "partial".to_owned()),
        ]))
        .expect("permission capabilities install");
    let module = container_core::JsEngine::load_module(
            &mut engine,
            br#"exports.run = function() {
              wx.getSetting({ withSubscriptions: true, success: function(value) { globalThis.__get = value; } });
              wx.openSetting({ withSubscriptions: true, success: function(value) { globalThis.__open = value; } });
              return { get: typeof wx.getSetting, open: typeof wx.openSetting };
            };
            exports.status = function() { return { get: globalThis.__get || null, open: globalThis.__open || null }; };"#,
        )
        .expect("permission facade evaluates");
    let result = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "run".into(),
        },
        Vec::new(),
    )
    .expect("permission calls queue");
    assert_eq!(result[0]["get"], "function");
    assert_eq!(result[0]["open"], "function");
    let events = engine.drain_host_events().expect("permission events drain");
    let mut ids = Vec::new();
    for event in events[0]["events"].as_array().expect("events") {
        assert_eq!(event["options"]["withSubscriptions"], true);
        ids.push((
            event["name"].as_str().unwrap().to_owned(),
            event["id"].as_u64().unwrap(),
        ));
    }
    assert_eq!(ids.len(), 2);
    for (name, id) in ids {
        let public_name = name.strip_prefix("wx.").unwrap();
        let result = serde_json::json!({
            "authSetting": {},
            "subscriptionsSetting": {"mainSwitch": true, "itemSettings": {"tmpl": "accept"}},
            "errMsg": format!("{public_name}:ok")
        });
        container_core::JsEngine::call(
            &mut engine,
            container_core::CallTarget::Global {
                name: "__container_resolve_api".into(),
            },
            vec![id.into(), result, serde_json::Value::Null],
        )
        .expect("permission callback resolves");
    }
    container_core::JsEngine::drain_microtasks(&mut engine).expect("permission callbacks drain");
    let status = container_core::JsEngine::call(
        &mut engine,
        container_core::CallTarget::Module {
            id: module,
            export: "status".into(),
        },
        Vec::new(),
    )
    .expect("permission status reads");
    assert_eq!(status[0]["get"]["subscriptionsSetting"]["mainSwitch"], true);
    assert_eq!(
        status[0]["open"]["subscriptionsSetting"]["itemSettings"]["tmpl"],
        "accept"
    );
}

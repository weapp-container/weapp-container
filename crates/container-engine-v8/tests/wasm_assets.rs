#![cfg(feature = "v8-native")]

use container_core::{CallTarget, JsEngine};
use container_engine_v8::V8Engine;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

const ADD_WASM: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x07, 0x01, 0x60, 0x02, 0x7f, 0x7f, 0x01,
    0x7f, 0x03, 0x02, 0x01, 0x00, 0x07, 0x07, 0x01, 0x03, 0x61, 0x64, 0x64, 0x00, 0x00, 0x0a, 0x09,
    0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6a, 0x0b,
];

#[test]
fn wx_webassembly_instantiates_package_wasm_asset_on_v8() {
    let mut engine = V8Engine::default();
    let mut assets = BTreeMap::new();
    assets.insert("add.wasm".to_owned(), ADD_WASM.to_vec());
    engine.set_wasm_assets(assets);

    let module = JsEngine::load_module(
        &mut engine,
        br#"
let state = { leaked: typeof globalThis.__container_native_wasm_asset !== 'undefined', sum: null, missingErr: null };
exports.start = () => {
  WXWebAssembly.instantiate('/add.wasm').then(
    ({ instance }) => { state.sum = instance.exports.add(20, 22); },
    (err) => { state.sum = String(err); }
  );
  WXWebAssembly.instantiate('/missing.wasm').then(
    () => { state.missingErr = 'unexpected-ok'; },
    (err) => { state.missingErr = err && err.name ? err.name : String(err); }
  );
  return true;
};
exports.inspect = () => state;
"#,
    )
    .unwrap();

    JsEngine::call(
        &mut engine,
        CallTarget::Module {
            id: module,
            export: "start".into(),
        },
        vec![],
    )
    .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut observed = json!({});
    while Instant::now() < deadline {
        JsEngine::drain_microtasks(&mut engine).unwrap();
        observed = JsEngine::call(
            &mut engine,
            CallTarget::Module {
                id: module,
                export: "inspect".into(),
            },
            vec![],
        )
        .unwrap()[0]
            .clone();
        if !observed["sum"].is_null() && !observed["missingErr"].is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(observed["leaked"], false, "host asset hook must not leak");
    assert_eq!(observed["sum"], 42, "observed={observed}");
    assert_eq!(observed["missingErr"], "LinkError", "observed={observed}");
}

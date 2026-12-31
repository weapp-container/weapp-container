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

const WORKER_SCRIPT: &str = r#"
let addFn = null;
const ready = WXWebAssembly.instantiate('/add.wasm', {}).then(({ instance }) => {
  addFn = instance.exports.add;
});
worker.onMessage((msg) => {
  ready.then(() => {
    const sum = addFn(msg.a, msg.b);
    const buf = new ArrayBuffer(640000);
    const f32 = new Float32Array(buf);
    f32[0] = sum;
    f32[159999] = msg.step + 0.5;
    worker.postMessage({
      step: msg.step,
      sum,
      now: Date.now(),
      echoLen: msg.input ? msg.input.byteLength : 0,
      data: buf,
    });
  });
});
"#;

#[test]
fn worker_grant_changes_apply_to_the_same_module_and_both_spellings() {
    let mut engine = V8Engine::default();
    engine.set_worker_scripts(
        Some("workers".into()),
        BTreeMap::from([("workers/test.js".into(), "worker.onMessage(()=>{});".into())]),
    );
    let id = engine
        .load_module(
            br#"let old; exports.create=()=>{
              const supported = [wx.canIUse('createWorker'),wx.canIUse('wx.createWorker')];
              if (old) {
                try { old.postMessage(1); return 'posted after revocation' }
                catch(e){ if(e.code !== 'ERR_UNSUPPORTED_CAPABILITY') throw e }
                old.terminate(); old = null;
              }
              try { old=wx.createWorker('workers/test.js'); return { supported, result:'started' } }
              catch (e) { return { supported, result:e.code } }
            }"#,
        )
        .unwrap();
    for (level, expected) in [
        ("partial", json!({"supported":[true, true],"result":"started"})),
        (
            "unsupported",
            json!({"supported":[false, false],"result":"ERR_UNSUPPORTED_CAPABILITY"}),
        ),
        ("partial", json!({"supported":[true, true],"result":"started"})),
    ] {
        engine
            .set_capabilities(&BTreeMap::from([("wx.createWorker".into(), level.into())]))
            .unwrap();
        let value = engine
            .call(
                CallTarget::Module {
                    id,
                    export: "create".into(),
                },
                vec![],
            )
            .unwrap();
        assert_eq!(value[0], expected);
    }
}

#[test]
fn v8_worker_runs_on_os_thread_with_wx_webassembly_and_binary_messages() {
    let mut engine = V8Engine::default();
    let mut wasm = BTreeMap::new();
    wasm.insert("add.wasm".to_owned(), ADD_WASM.to_vec());
    engine.set_wasm_assets(wasm);

    let mut scripts = BTreeMap::new();
    scripts.insert("workers/dense.js".to_owned(), WORKER_SCRIPT.to_owned());
    engine.set_worker_scripts(Some("workers".to_owned()), scripts);

    let module = JsEngine::load_module(
        &mut engine,
        br#"
let received = null;
let workerRef = null;
exports.start = () => {
  const leaked = typeof globalThis.__container_native_worker_create !== 'undefined';
  const canUse = wx.canIUse('createWorker');
  const w = wx.createWorker('workers/dense.js');
  workerRef = w;
  w.onMessage((msg) => {
    const view = new Float32Array(msg.data);
    received = {
      step: msg.step,
      sum: msg.sum,
      hasNow: typeof msg.now === 'number' && msg.now > 0,
      echoLen: msg.echoLen,
      byteLength: msg.data.byteLength,
      first: view[0],
      last: view[159999],
    };
  });
  const input = new ArrayBuffer(16);
  w.postMessage({ step: 7, a: 20, b: 22, input });
  return { leaked, canUse, hasMethods: typeof w.postMessage === 'function' && typeof w.onMessage === 'function' && typeof w.terminate === 'function' };
};
exports.inspect = () => received;
exports.terminateAndPost = () => {
  workerRef.terminate();
  workerRef.terminate(); // idempotent
  try {
    workerRef.postMessage({ step: 8 });
    return 'unexpected-ok';
  } catch (err) {
    return String(err && err.message || err);
  }
};
"#,
    )
    .unwrap();

    let start = JsEngine::call(
        &mut engine,
        CallTarget::Module {
            id: module,
            export: "start".into(),
        },
        vec![],
    )
    .unwrap()[0]
        .clone();
    assert_eq!(start["leaked"], false);
    assert_eq!(start["canUse"], true);
    assert_eq!(start["hasMethods"], true);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut observed = json!(null);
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
        if !observed.is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    assert_eq!(observed["step"], 7, "observed={observed}");
    assert_eq!(observed["sum"], 42, "observed={observed}");
    assert_eq!(observed["hasNow"], true, "observed={observed}");
    assert_eq!(observed["echoLen"], 16, "observed={observed}");
    assert_eq!(observed["byteLength"], 640000, "observed={observed}");
    assert_eq!(observed["first"], 42.0, "observed={observed}");
    assert_eq!(observed["last"], 7.5, "observed={observed}");

    let post_after = JsEngine::call(
        &mut engine,
        CallTarget::Module {
            id: module,
            export: "terminateAndPost".into(),
        },
        vec![],
    )
    .unwrap()[0]
        .clone();
    assert!(
        post_after
            .as_str()
            .unwrap_or("")
            .contains("terminated"),
        "post_after={post_after}"
    );
}

#[test]
fn v8_worker_termination_in_a_promise_prevents_stale_messages() {
    let mut engine = V8Engine::default();
    engine.set_worker_scripts(
        Some("workers".into()),
        BTreeMap::from([(
            "workers/two.js".into(),
            "worker.onMessage(()=>{worker.postMessage('first');worker.postMessage('stale')})"
                .into(),
        )]),
    );
    let module = engine
        .load_module(
            br#"
        let calls='';
        exports.start=()=>{
          const handle=wx.createWorker('workers/two.js');
          handle.onMessage(async message=>{
            calls+=message;
            await Promise.resolve();
            handle.terminate();
            calls+='-stopped';
          });
          handle.postMessage(1);
        };
        exports.read=()=>calls;
    "#,
        )
        .unwrap();
    let call = |engine: &mut V8Engine, name: &str| {
        engine
            .call(
                CallTarget::Module {
                    id: module,
                    export: name.into(),
                },
                vec![],
            )
            .unwrap()
    };
    call(&mut engine, "start");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        engine.drain_microtasks().unwrap();
        let result = call(&mut engine, "read");
        if result[0] != "" {
            assert_eq!(result[0], "first-stopped");
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn v8_worker_rejects_invalid_paths_and_enforces_concurrency_limit() {
    let mut engine = V8Engine::default();
    let mut scripts = BTreeMap::new();
    scripts.insert(
        "workers/idle.js".to_owned(),
        "worker.onMessage(() => {});".to_owned(),
    );
    engine.set_worker_scripts(Some("workers".to_owned()), scripts);

    let module = JsEngine::load_module(
        &mut engine,
        br#"
exports.check = () => {
  const badPaths = ['', '/workers/idle.js', '../workers/idle.js', 'other/idle.js', 'workers/missing.js'];
  const errors = [];
  for (const p of badPaths) {
    try {
      wx.createWorker(p);
      errors.push('ok:' + p);
    } catch (e) {
      errors.push('err');
    }
  }
  const live = [];
  for (let i = 0; i < 4; i++) live.push(wx.createWorker('workers/idle.js'));
  let fifthFailed = false;
  try {
    wx.createWorker('workers/idle.js');
  } catch (e) {
    fifthFailed = true;
  }
  // Drop engine with still-live workers to verify clean Drop shutdown; terminate one first.
  live[0].terminate();
  const replacement = wx.createWorker('workers/idle.js');
  return { errors, fifthFailed, replacementOk: typeof replacement.terminate === 'function' };
};
"#,
    )
    .unwrap();

    let res = JsEngine::call(
        &mut engine,
        CallTarget::Module {
            id: module,
            export: "check".into(),
        },
        vec![],
    )
    .unwrap()[0]
        .clone();
    assert_eq!(res["errors"], json!(["err", "err", "err", "err", "err"]));
    assert_eq!(res["fifthFailed"], true);
    assert_eq!(res["replacementOk"], true);
    drop(engine);
}

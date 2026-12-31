#![cfg(all(feature = "quickjs-native", target_os = "macos"))]

use container_core::{CallTarget, JsEngine};
use container_engine_quickjs::QuickJsEngine;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const ADD_WASM: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x07, 0x01, 0x60, 0x02, 0x7f, 0x7f, 0x01,
    0x7f, 0x03, 0x02, 0x01, 0x00, 0x07, 0x07, 0x01, 0x03, 0x61, 0x64, 0x64, 0x00, 0x00, 0x0a, 0x09,
    0x01, 0x07, 0x00, 0x20, 0x00, 0x20, 0x01, 0x6a, 0x0b,
];

fn exercise(worker: &str, app: &[u8]) -> Value {
    let mut engine = QuickJsEngine::default();
    engine.set_wasm_assets(BTreeMap::from([("add.wasm".into(), ADD_WASM.to_vec())]));
    engine.set_worker_scripts(
        Some("workers".into()),
        BTreeMap::from([("workers/test.js".into(), worker.into())]),
    );
    let module = engine.load_module(app).unwrap();
    let call = |engine: &mut QuickJsEngine, export: &str| {
        engine
            .call(
                CallTarget::Module {
                    id: module,
                    export: export.into(),
                },
                vec![],
            )
            .unwrap()
            .into_iter()
            .next()
            .unwrap_or(Value::Null)
    };
    call(&mut engine, "start");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        engine.drain_timers(1).unwrap();
        let result = call(&mut engine, "inspect");
        if !result.is_null() {
            return result;
        }
        assert!(
            Instant::now() < deadline,
            "worker did not finish before deadline"
        );
        std::thread::yield_now();
    }
}

#[test]
fn worker_grant_changes_apply_to_the_same_module_and_both_spellings() {
    let mut engine = QuickJsEngine::default();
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
fn worker_keeps_binary_snapshots_and_wasm_isolated_across_reentrant_replacement() {
    let result=exercise(r#"
    const ready = WXWebAssembly.instantiate('/add.wasm', {});
    let seen = 0;
    worker.onMessage(async msg=>{
      const api=(await ready).instance.exports;
      const buf=new Uint8Array(msg.bytes);
      const total=api.add(buf[0],buf[buf.length-1]);
      worker.postMessage({total,n:++seen,bytes:buf.buffer,main:typeof wx,stamp:performance.now()>=0});
      buf[0]=0;
    });"#, br#"
    let result=null, replies=[];
    function launch() {
      const w=wx.createWorker('workers/test.js');
      w.onError(e=>{result={error:e.message}});
      w.onMessage(async m=>{
        await Promise.resolve();
        w.terminate(); w.terminate();
        let rejected=false;
        try {w.postMessage(1)}catch(e){rejected=true}
        const a=new Uint8Array(m.bytes);
        replies.push([m.total,m.n,a.length,a[0],a[a.length-1],m.main,m.stamp,rejected]);
        if(replies.length===2) result={replies,cap:wx.canIUse('createWorker'),leaked:typeof globalThis.__container_native_worker_create};
        else launch();
      });
      const view=new Uint8Array(640002);
      view[1]=13; view[640000]=29;
      w.postMessage({bytes:view.buffer.slice(1,-1)});
      w.postMessage({bytes:new ArrayBuffer(1)});
      view.fill(0);
    }
    exports.start=launch;
    exports.inspect=()=>result;"#);
    let ok = json!([42, 1, 640000, 13, 29, "undefined", true, true]);
    assert_eq!(
        result,
        json!({"replies":[ok,ok],"cap":true,"leaked":"undefined"})
    );
}

#[test]
fn worker_reports_async_failure_and_retires_the_failed_handle() {
    let result=exercise("worker.onMessage(()=>{ Promise.resolve().then(()=>{throw Error('decode rejected')}) });", br#"
    let result=null;
    exports.start=()=>{
      const w=wx.createWorker('workers/test.js');
      w.onError(e=>{let closed=false;try{w.postMessage(0)}catch(_){closed=true}result={closed,error:String(e.message)}});
      w.postMessage('go');
    };
    exports.inspect=()=>result;"#);
    assert_eq!(result["closed"], true);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("decode rejected"),
        "{result}"
    );
}

#[test]
fn worker_checks_paths_caps_concurrency_and_cancels_busy_guest_code() {
    let result=exercise("worker.onMessage(()=>{while(true){}})", br#"
    let result=null;
    exports.start=()=>{
      let failures=0;
      for(const key of ['../test.js','/workers/test.js','workers/not-found.js','workers/../workers/test.js','a/test.js','']) {
        try {wx.createWorker(key)}catch(_){failures++}
      }
      const open=()=>wx.createWorker('workers/test.js');
      const live=[open(),open(),open(),open()];
      let denied=false;
      try {open()}catch(_){denied=true}
      live[0].postMessage(7);
      live[0].terminate();
      const replacement=open();
      result={failures,denied,replacement:typeof replacement.terminate};
    };
    exports.inspect=()=>result;"#);
    assert_eq!(
        result,
        json!({"failures":6,"denied":true,"replacement":"function"})
    );
}
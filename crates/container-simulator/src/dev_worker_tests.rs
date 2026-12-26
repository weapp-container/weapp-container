use super::*;
use container_ir::{Asset, Module, ModuleScope};
use std::time::{Duration, Instant};

fn pack(config: &str, files: &[(&str, &str)]) -> (ContainerManifestV1, BTreeMap<String, Vec<u8>>) {
    let mut manifest = ContainerManifestV1::default();
    manifest.app.app_json = "app.json".into();
    let mut blobs = BTreeMap::new();
    for (path, source) in std::iter::once(("app.json", config)).chain(files.iter().copied()) {
        let sha256 = container_ir::hex_digest(source.as_bytes());
        blobs.insert(format!("sha256:{sha256}"), source.as_bytes().to_vec());
        manifest.modules.push(Module {
            id: format!("module:{path}"),
            format: if path.ends_with(".json") {
                ModuleFormat::Json
            } else if path.ends_with(".mjs") {
                ModuleFormat::Esm
            } else {
                ModuleFormat::Commonjs
            },
            scope: ModuleScope::Page,
            dependencies: Vec::new(),
            sha256,
        });
    }
    (manifest, blobs)
}

fn start(workers: &mut DevWorkers, id: u64, path: &str) -> Result<Value, ProviderError> {
    workers.call(&json!({"workerId":id,"command":"create","scriptPath":path}))
}

fn next_events(workers: &mut DevWorkers, count: usize) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut events = Vec::new();
    while events.len() < count {
        events.extend(workers.drain());
        assert!(
            Instant::now() < deadline,
            "worker events timed out: {events:?}"
        );
        if events.len() < count {
            std::thread::park_timeout(Duration::from_millis(1));
        }
    }
    events
}

#[test]
fn absent_worker_pack_never_claims_support_or_app_modules() {
    let plain = DevWorkers::from_pack(&ContainerManifestV1::default(), &BTreeMap::new()).unwrap();
    assert!(!plain.available());
    let (manifest, blobs) = pack(r#"{"workers":"jobs"}"#, &[("jobs2/code.js", "throw 1")]);
    let mut workers = DevWorkers::from_pack(&manifest, &blobs).unwrap();
    assert!(!workers.available());
    assert!(!workers.owns_module("module:jobs2/code.js"));
    assert!(start(&mut workers, 1, "jobs2/code.js").is_err());
}

#[test]
fn oversized_worker_pack_remains_excluded_from_appservice() {
    let oversized = " ".repeat(MAX_PACKAGE_BYTES + 1);
    let (manifest, blobs) = pack(
        r#"{"workers":"code"}"#,
        &[
            ("code/too-large.js", &oversized),
            ("code/helper.js", "throw 1"),
        ],
    );
    let workers = DevWorkers::from_pack(&manifest, &blobs).unwrap();
    assert!(!workers.available());
    assert_eq!(workers.total_source_bytes(), 0);
    assert!(workers.owns_module("module:code/too-large.js"));
    assert!(workers.owns_module("module:code/helper.js"));
}

#[test]
fn verifies_root_source_paths_and_blob_identity_before_launch() {
    let (manifest, mut blobs) = pack(
        r#"{"workers":{"path":"jobs/","isSubpackage":true}}"#,
        &[
            ("jobs/index.js", "worker.postMessage(1)"),
            ("jobs/data.json", "{}"),
            ("app.js", "App({})"),
        ],
    );
    let mut workers = DevWorkers::from_pack(&manifest, &blobs).unwrap();
    assert!(workers.available());
    assert!(workers.owns_module("module:jobs/index.js"));
    assert!(!workers.owns_module("module:app.js"));
    assert_eq!(workers.total_source_bytes(), "worker.postMessage(1)".len());
    for bad in [
        "app.js",
        "jobs/data.json",
        "jobs/../app.js",
        "jobs/./index.js",
        "jobs//index.js",
        "jobs/%2e%2e/index.js",
        "jobs\\index.js",
        "/jobs/index.js",
        "jobs/index.js?x",
        "file:///tmp/a.js",
        "https://example.invalid/a.js",
        "jobs/absent.js",
    ] {
        assert!(start(&mut workers, 1, bad).is_err(), "accepted {bad}");
    }
    blobs.insert(
        format!("sha256:{}", manifest.modules[1].sha256),
        b"throw 0".to_vec(),
    );
    assert!(DevWorkers::from_pack(&manifest, &blobs).is_err());
    let (bad, blobs) = pack(r#"{"workers":"jobs/.."}"#, &[]);
    assert!(DevWorkers::from_pack(&bad, &blobs).is_err());
}

#[test]
fn runs_real_commonjs_worker_and_microtasks_in_order_without_host_privileges() {
    let script = r#"
        const calc = require('../math.js');
        const isolated = [typeof wx, typeof fetch, typeof process, typeof document,
            typeof require('..' + '/math.js').missing, typeof __container_api_call];
        let denied = false;
        try { require('../../app.js') } catch (_) { denied = true; }
        worker.onMessage(({message}) => {
            Promise.resolve().then(() => worker.postMessage({result:calc(message), isolated, denied}));
        });
    "#;
    let (manifest, blobs) = pack(
        r#"{"workers":"jobs"}"#,
        &[
            ("jobs/sub/task.ts", script),
            (
                "jobs/math.ts",
                "let n=0; module.exports = v => ++n + v * require('./data').factor;",
            ),
            ("jobs/data.json", r#"{"factor":7}"#),
            ("app.js", "module.exports = 'private';"),
        ],
    );
    let mut workers = DevWorkers::from_pack(&manifest, &blobs).unwrap();
    start(&mut workers, 1, "jobs/sub/task.js").unwrap();
    assert!(start(&mut workers, 2, "jobs/sub/task.ts").is_err());
    for n in [3, 4] {
        workers
            .call(&json!({"workerId":1,"command":"postMessage","message":n}))
            .unwrap();
    }
    let events = next_events(&mut workers, 2);
    assert_eq!(events[0]["workerId"], 1);
    assert_eq!(
        events[0]["value"]["message"],
        json!({
            "result":22, "denied":true,
            "isolated":["undefined","undefined","undefined","undefined","undefined","undefined"]
        })
    );
    assert_eq!(events[1]["value"]["message"]["result"], 30);
    workers
        .call(&json!({"workerId":1,"command":"terminate"}))
        .unwrap();
    assert!(workers
        .call(&json!({"workerId":1,"command":"postMessage","message":9}))
        .is_err());
    start(&mut workers, 2, "jobs/sub/task.js").unwrap();
    assert!(workers
        .call(&json!({"workerId":1,"command":"terminate"}))
        .is_err());
    workers
        .call(&json!({"workerId":2,"command":"postMessage","message":2}))
        .unwrap();
    assert_eq!(
        next_events(&mut workers, 1)[0]["value"]["message"]["result"],
        15
    );
}

#[test]
fn asset_worker_and_esm_resolve_only_from_the_verified_worker_directory() {
    let (mut manifest, mut blobs) = pack(
        r#"{"workers":"jobs"}"#,
        &[
            ("jobs/factor.mjs", "export const factor = 21;"),
            (
                "jobs/bad.mjs",
                "import 'https://example.invalid/module.mjs';",
            ),
        ],
    );
    let source = b"import {factor} from './factor.mjs'; worker.postMessage(factor * 2);";
    let sha256 = container_ir::hex_digest(source);
    blobs.insert(format!("sha256:{sha256}"), source.to_vec());
    manifest.assets.push(Asset {
        path: "jobs/index.mjs".into(),
        mime: "text/javascript".into(),
        size: source.len() as u64,
        sha256,
    });
    let mut workers = DevWorkers::from_pack(&manifest, &blobs).unwrap();
    start(&mut workers, 1, "jobs/bad.mjs").unwrap();
    let event = &next_events(&mut workers, 1)[0];
    assert_eq!(event["kind"], "error");
    assert_eq!(event["value"]["error"]["code"], "ERR_WORKER_SCRIPT");
    start(&mut workers, 2, "jobs/index.mjs").unwrap();
    assert_eq!(next_events(&mut workers, 1)[0]["value"]["message"], 42);
}

#[test]
fn memory_limit_rejects_large_buffers_and_recovers_in_a_new_realm() {
    let (manifest, blobs) = pack(
        r#"{"workers":"jobs"}"#,
        &[
            (
                "jobs/large.js",
                "const x = new ArrayBuffer(20*1024*1024); worker.postMessage(x.byteLength)",
            ),
            (
                "jobs/small.js",
                "worker.postMessage(new Uint8Array([5, 11])[1])",
            ),
        ],
    );
    let mut workers = DevWorkers::from_pack(&manifest, &blobs).unwrap();
    start(&mut workers, 1, "jobs/large.js").unwrap();
    let event = &next_events(&mut workers, 1)[0];
    assert_eq!(event["kind"], "error");
    assert!(event["value"]["error"]["message"].is_string());
    start(&mut workers, 2, "jobs/small.js").unwrap();
    assert_eq!(next_events(&mut workers, 1)[0]["value"]["message"], 11);
}

#[test]
fn bounded_queues_and_timeout_release_the_worker_slot() {
    let (manifest, blobs) = pack(
        r#"{"workers":"jobs"}"#,
        &[
            ("jobs/flood.js", "for (let i=0;;i++) worker.postMessage(i)"),
            (
                "jobs/loop.js",
                "const next = () => Promise.resolve().then(next); next()",
            ),
            ("jobs/busy.js", "worker.postMessage('started'); for (;;) {}"),
        ],
    );
    let mut workers = DevWorkers::from_pack(&manifest, &blobs).unwrap();
    start(&mut workers, 1, "jobs/flood.js").unwrap();
    let mut events = next_events(&mut workers, 1);
    while events.last().unwrap()["kind"] == "message" {
        events = next_events(&mut workers, 1);
    }
    assert_eq!(
        events.last().unwrap()["value"]["error"]["code"],
        "ERR_WORKER_LIMIT"
    );
    start(&mut workers, 2, "jobs/loop.js").unwrap();
    let error = &next_events(&mut workers, 1)[0]["value"]["error"];
    assert_eq!(error["code"], "ERR_WORKER_TIMEOUT");
    start(&mut workers, 3, "jobs/busy.js").unwrap();
    assert_eq!(
        next_events(&mut workers, 1)[0]["value"]["message"],
        "started"
    );
    assert!(workers
        .call(&json!({"workerId":3,"command":"postMessage","message":"x".repeat(65537)}))
        .is_err());
    workers
        .call(&json!({"workerId":3,"command":"terminate"}))
        .unwrap();
    assert!(workers.drain().is_empty());
}

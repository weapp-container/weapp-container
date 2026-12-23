use super::*;
use container_ir::{
    parse_wxml, parse_wxss, AppInfo, CompilerInfo, Integrity, Module, ModuleFormat, ModuleScope,
    Route, RouteKind, Style, StyleScope, Template,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static NETWORK_PACK_ID: AtomicU64 = AtomicU64::new(0);

fn write_blob(root: &Path, bytes: &[u8]) -> String {
    let hash = hex_digest(bytes);
    fs::write(root.join("blobs/sha256").join(&hash), bytes).unwrap();
    hash
}

fn network_pack(page_js: &str) -> PathBuf {
    let nonce = NETWORK_PACK_ID.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "weapp-simulator-network-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(root.join("blobs/sha256")).unwrap();
    let app_json = r#"{"pages":["pages/index/index"]}"#;
    let wxml = parse_wxml("<view>{{message}}</view>")
        .unwrap()
        .canonical_json()
        .unwrap();
    let wxss = parse_wxss("view { color: #123456; }")
        .unwrap()
        .canonical_json()
        .unwrap();
    let app_js = "App({});";
    let app_json_hash = write_blob(&root, app_json.as_bytes());
    let wxml_hash = write_blob(&root, &wxml);
    let wxss_hash = write_blob(&root, &wxss);
    let app_js_hash = write_blob(&root, app_js.as_bytes());
    let page_js_hash = write_blob(&root, page_js.as_bytes());
    let mut manifest = ContainerManifestV1 {
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "sim-network-test".into(),
            platform: "weapp".into(),
        },
        app: AppInfo {
            app_json: "app.json".into(),
            entry_module: "module:app.js".into(),
        },
        routes: vec![Route {
            id: "route:pages/index/index".into(),
            path: "pages/index/index".into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: "module:page.js".into(),
        }],
        templates: vec![Template {
            id: "template:pages/index/index.wxml".into(),
            wxml_ast: format!("sha256:{wxml_hash}"),
            bindings: Vec::new(),
            wxs_modules: Default::default(),
        }],
        styles: vec![Style {
            id: "style:pages/index/index.wxss".into(),
            wxss_ir: format!("sha256:{wxss_hash}"),
            scope: StyleScope::Page,
        }],
        modules: vec![
            Module {
                id: "module:app.json".into(),
                sha256: app_json_hash,
                format: ModuleFormat::Json,
                scope: ModuleScope::App,
                dependencies: Vec::new(),
            },
            Module {
                id: "module:app.js".into(),
                sha256: app_js_hash,
                format: ModuleFormat::Commonjs,
                scope: ModuleScope::App,
                dependencies: Vec::new(),
            },
            Module {
                id: "module:page.js".into(),
                sha256: page_js_hash,
                format: ModuleFormat::Commonjs,
                scope: ModuleScope::Page,
                dependencies: Vec::new(),
            },
        ],
        integrity: Integrity {
            algorithm: "sha256".into(),
            root: String::new(),
        },
        ..Default::default()
    };
    manifest.capabilities.insert(
        "wx.request".into(),
        container_ir::CapabilitySupport::Partial,
    );
    manifest.refresh_integrity().unwrap();
    fs::write(
        root.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    root
}

fn now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
}

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_request_keeps_the_sandbox_response() {
    let root = network_pack(
        "Page({data:{message:'pending'},onLoad(){wx.request({url:'https://example.test/sandbox',success:res=>this.setData({message:res.data.url})})}});",
    );
    let mut simulator = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap();
    simulator.run().unwrap();
    let page = simulator.current_page_state().expect("page");
    assert_eq!(page["data"]["message"], "https://example.test/sandbox");
    assert!(simulator.network_entries().is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_request_reaches_a_real_http_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0_u8; 1024];
        let _ = stream.read(&mut buffer);
        let body = r#"{"ok":true,"source":"devtools-network"}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    let url = format!("http://{address}/fixture");
    let root = network_pack(&format!(
        "Page({{data:{{message:'pending'}},onLoad(){{wx.request({{url:'{url}',success:res=>this.setData({{message:res.data.source,status:res.statusCode}})}})}}}});"
    ));
    let mut simulator = Simulator::from_pack_dir(
        &root,
        SimulatorConfig {
            dev_network: true,
            dev_console: true,
            ..SimulatorConfig::default()
        },
    )
    .unwrap();
    simulator.run().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] == "devtools-network" {
            assert_eq!(page["data"]["status"], 200);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "request did not complete: {page} {:?}",
            simulator.network_entries()
        );
        thread::sleep(Duration::from_millis(20));
    }
    let entry = simulator
        .network_entries()
        .iter()
        .find(|entry| entry["url"] == url)
        .expect("network log");
    assert_eq!(entry["method"], "GET");
    assert_eq!(entry["state"], "completed");
    assert_eq!(entry["statusCode"], 200);
    assert_eq!(entry["response"]["source"], "devtools-network");
    server.join().unwrap();
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_request_failure_reaches_the_fail_callback() {
    let root = network_pack(
        "Page({data:{message:'pending'},onLoad(){wx.request({url:'http://127.0.0.1:1/missing',fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
    );
    let mut simulator = Simulator::from_pack_dir(
        &root,
        SimulatorConfig {
            dev_network: true,
            ..SimulatorConfig::default()
        },
    )
    .unwrap();
    simulator.run().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] != "pending" {
            let message = page["data"]["message"].as_str().unwrap_or("");
            assert!(
                message.contains("wx.request:fail") || message.contains("failed"),
                "unexpected fail message: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "request failure did not complete: {page} {:?}",
            simulator.network_entries()
        );
        thread::sleep(Duration::from_millis(20));
    }
    let entry = simulator
        .network_entries()
        .iter()
        .find(|entry| entry["url"] == "http://127.0.0.1:1/missing")
        .expect("network log");
    assert_eq!(entry["state"], "failed");
    let _ = fs::remove_dir_all(root);
}

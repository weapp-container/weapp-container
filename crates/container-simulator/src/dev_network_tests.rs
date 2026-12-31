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

pub(super) fn network_pack(page_js: &str) -> PathBuf {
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
    for name in [
        "wx.request",
        "wx.uploadFile",
        "wx.downloadFile",
        "wx.getFileSystemManager",
        "wx.connectSocket",
        "wx.chooseImage",
        "wx.chooseMedia",
        "wx.scanCode",
        "wx.getLocation",
        "wx.chooseLocation",
        "wx.openLocation",
        "wx.shareAppMessage",
        "wx.shareTimeline",
        "wx.startLocationUpdate",
        "wx.stopLocationUpdate",
        "wx.onLocationChange",
        "wx.offLocationChange",
        "wx.setClipboardData",
        "wx.getClipboardData",
        "wx.getNetworkType",
        "wx.onNetworkStatusChange",
        "wx.getScreenBrightness",
        "wx.setScreenBrightness",
        "wx.setKeepScreenOn",
        "wx.vibrateShort",
        "wx.getBatteryInfo",
        "wx.getSetting",
        "wx.authorize",
    ] {
        manifest
            .capabilities
            .insert(name.into(), container_ir::CapabilitySupport::Partial);
    }
    manifest.refresh_integrity().unwrap();
    fs::write(
        root.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    root
}

pub(super) fn now_ns() -> u64 {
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
    assert!(entry["requestHeaders"].is_object());
    assert!(entry["requestBody"].is_null());
    server.join().unwrap();
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_request_log_keeps_headers_and_body() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        let text = String::from_utf8_lossy(&request);
        assert!(
            text.contains("x-trace: devtools"),
            "missing trace header: {text}"
        );
        assert!(text.contains("hello"), "missing request body: {text}");
        let body = r#"{"ok":true,"source":"devtools-network"}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nx-reply: loop\r\nset-cookie: session=secret\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    let url = format!("http://{address}/fixture");
    let root = network_pack(&format!(
        "Page({{data:{{message:'pending'}},onLoad(){{wx.request({{url:'{url}',method:'POST',header:{{'x-trace':'devtools',authorization:'secret-token'}},data:{{note:'hello'}},success:res=>this.setData({{message:res.data.source}})}})}}}});"
    ));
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
        if page["data"]["message"] == "devtools-network" {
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
    assert_eq!(entry["method"], "POST");
    assert_eq!(entry["requestHeaders"]["x-trace"], "devtools");
    assert_eq!(entry["requestHeaders"]["authorization"], "***");
    assert_eq!(entry["requestBody"]["note"], "hello");
    assert_eq!(entry["response"]["source"], "devtools-network");
    assert_eq!(entry["responseHeaders"]["x-reply"], "loop");
    assert_eq!(entry["responseHeaders"]["set-cookie"], "***");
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

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_upload_and_download_keep_the_sandbox_response() {
    let root = network_pack(
        "Page({data:{message:'pending'},onLoad(){const fail=error=>this.setData({message:error.errMsg||'failed'});const fs=wx.getFileSystemManager();fs.writeFile({filePath:'tmp/upload.txt',data:'sandbox-upload',fail,success:()=>{wx.uploadFile({url:'https://example.test/upload',filePath:'tmp/upload.txt',name:'file',fail,success:up=>{wx.downloadFile({url:'https://example.test/download',fail,success:down=>{fs.readFile({filePath:down.tempFilePath,encoding:'utf8',fail,success:file=>this.setData({message:up.data+'|'+file.data})})}})}})}})}});",
    );
    let mut simulator = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap();
    simulator.run().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] != "pending" {
            let message = page["data"]["message"].as_str().unwrap_or("");
            assert!(
                message.contains('|'),
                "unexpected sandbox transfer: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "sandbox transfer did not finish: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(simulator.network_entries().is_empty());
    let _ = fs::remove_dir_all(root);
}

fn read_http_request(stream: &mut std::net::TcpStream) -> Vec<u8> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        let read = stream.read(&mut chunk).unwrap();
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(header_end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&buffer[..header_end]);
            let length = headers
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buffer.len() >= header_end + 4 + length {
                break;
            }
        }
    }
    buffer
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_upload_and_download_reach_a_real_http_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_http_request(&mut stream);
            let text = String::from_utf8_lossy(&request);
            let body = if text.starts_with("POST ") {
                assert!(
                    text.contains("devtools-upload"),
                    "upload body missing file: {text}"
                );
                "uploaded"
            } else {
                "downloaded-bytes"
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
        }
    });
    let upload_url = format!("http://{address}/upload");
    let download_url = format!("http://{address}/download");
    let root = network_pack(&format!(
        "Page({{data:{{message:'pending'}},onLoad(){{const fs=wx.getFileSystemManager();fs.writeFile({{filePath:'tmp/upload.txt',data:'devtools-upload',success:()=>{{wx.uploadFile({{url:'{upload_url}',filePath:'tmp/upload.txt',name:'file',success:up=>{{wx.downloadFile({{url:'{download_url}',success:down=>{{fs.readFile({{filePath:down.tempFilePath,encoding:'utf8',success:file=>this.setData({{message:up.data+'|'+file.data,status:up.statusCode}})}})}}}})}}}})}}}})}}}});"
    ));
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
        if page["data"]["message"] == "uploaded|downloaded-bytes" {
            assert_eq!(page["data"]["status"], 200);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "transfer did not complete: {page} {:?}",
            simulator.network_entries()
        );
        thread::sleep(Duration::from_millis(20));
    }
    let entries = simulator.network_entries();
    assert!(entries.iter().any(|entry| {
        entry["method"] == "POST"
            && entry["url"] == upload_url
            && entry["state"] == "completed"
            && entry["responseHeaders"]["content-type"] == "text/plain"
    }));
    assert!(entries.iter().any(|entry| {
        entry["method"] == "GET"
            && entry["url"] == download_url
            && entry["responseHeaders"]["content-type"] == "text/plain"
            && entry["response"]
                .as_str()
                .is_some_and(|path| path.starts_with("temp/"))
    }));
    server.join().unwrap();
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_socket_keeps_the_sandbox_connection() {
    let root = network_pack(
        "Page({data:{message:'pending'},onLoad(){const task=wx.connectSocket({url:'ws://example.test/socket',fail:error=>this.setData({message:error.errMsg||'failed'})});task.onOpen(()=>task.send({data:'sandbox',success:()=>this.setData({message:'opened'})}));}});",
    );
    let mut simulator = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap();
    simulator.run().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] == "opened" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "sandbox socket did not open: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(simulator.network_entries().is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_socket_echoes_a_real_websocket_message() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tokio_tungstenite::tungstenite::accept(stream).unwrap();
        let message = socket.read().unwrap();
        assert_eq!(message.to_text().unwrap(), "devtools-socket");
        socket.send(message).unwrap();
    });
    let url = format!("ws://{address}/socket");
    let root = network_pack(&format!(
        "Page({{data:{{message:'pending'}},onLoad(){{const task=wx.connectSocket({{url:'{url}',fail:error=>this.setData({{message:error.errMsg||'failed'}})}});task.onMessage(res=>this.setData({{message:res.data}}));task.onOpen(()=>task.send({{data:'devtools-socket'}}));}}}});"
    ));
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
        if page["data"]["message"] == "devtools-socket" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "socket echo did not complete: {page} {:?}",
            simulator.network_entries()
        );
        thread::sleep(Duration::from_millis(20));
    }
    let entries = simulator.network_entries();
    assert!(entries.iter().any(|entry| {
        entry["method"] == "WS" && entry["url"] == url && entry["state"] == "open"
    }));
    assert!(entries.iter().any(|entry| {
        entry["method"] == "WS"
            && entry["url"] == url
            && entry["state"] == "message"
            && entry["response"] == "devtools-socket"
    }));
    server.join().unwrap();
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_socket_failure_stays_in_the_page_callback() {
    let root = network_pack(
        "Page({data:{message:'pending'},onLoad(){wx.connectSocket({url:'ws://127.0.0.1:1/missing',fail:error=>this.setData({message:error.errMsg||'failed'})});}});",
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
                message.contains("fail") || message.contains("failed"),
                "unexpected socket failure: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "socket failure did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let entry = simulator
        .network_entries()
        .iter()
        .find(|entry| entry["url"] == "ws://127.0.0.1:1/missing")
        .expect("network log");
    assert_eq!(entry["state"], "failed");
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_choose_image_keeps_the_sandbox_result() {
    let root = network_pack(
        "Page({data:{message:'pending'},onLoad(){wx.chooseImage({count:1,success:res=>this.setData({message:'ok:'+res.tempFilePaths.length}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
    );
    let mut simulator = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap();
    simulator.run().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] != "pending" {
            let message = page["data"]["message"].as_str().unwrap_or("");
            assert!(
                message == "ok:0" || message.contains("permission") || message.contains("fail"),
                "unexpected headless picker result: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "headless picker did not finish: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(simulator.media_picker_state().is_none());
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_choose_image_reads_the_selected_file() {
    let root = network_pack(
        "Page({data:{message:'pending'},onLoad(){wx.chooseImage({count:1,timeout:120000,success:res=>{console.log('chooseImage', res.tempFilePaths[0]);wx.getFileSystemManager().readFile({filePath:res.tempFilePaths[0],encoding:'utf8',success:file=>this.setData({message:file.data}),fail:error=>this.setData({message:error.errMsg||'read failed'})})},fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
    );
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
    let call_id = loop {
        simulator.pump(now_ns()).unwrap();
        if let Some(picker) = simulator.media_picker_state() {
            assert_eq!(picker["name"], "wx.chooseImage");
            break picker["callId"].as_str().unwrap().to_owned();
        }
        let page = simulator.current_page_state().expect("page");
        assert_eq!(
            page["data"]["message"], "pending",
            "picker finished early: {page}"
        );
        assert!(Instant::now() < deadline, "picker did not open");
        thread::sleep(Duration::from_millis(20));
    };
    let body = serde_json::json!({
        "callId": call_id,
        "files": [{"name": "picked.txt", "data": "cGlja2VkLWltYWdl"}]
    });
    simulator
        .apply_media_request(&serde_json::to_vec(&body).unwrap())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] == "picked-image" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "selected file did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(simulator.media_picker_state().is_none());
    assert!(
        simulator.console_entries().iter().any(|entry| {
            entry["message"]
                .as_str()
                .is_some_and(|message| message.contains("chooseImage"))
        }),
        "media success console was not recorded: {:?}",
        simulator.console_entries()
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_choose_image_cancel_reaches_the_fail_callback() {
    let root = network_pack(
        "Page({data:{message:'pending'},onLoad(){wx.chooseImage({count:1,timeout:120000,fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
    let call_id = loop {
        simulator.pump(now_ns()).unwrap();
        if let Some(picker) = simulator.media_picker_state() {
            break picker["callId"].as_str().unwrap().to_owned();
        }
        assert!(Instant::now() < deadline, "picker did not open");
        thread::sleep(Duration::from_millis(20));
    };
    let body = serde_json::json!({"callId": call_id, "cancel": true});
    simulator
        .apply_media_request(&serde_json::to_vec(&body).unwrap())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] != "pending" {
            let message = page["data"]["message"].as_str().unwrap_or("");
            assert!(
                message.contains("cancel") && !message.contains("fail wx.chooseImage"),
                "unexpected cancel result: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "cancel did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let _ = fs::remove_dir_all(root);
}

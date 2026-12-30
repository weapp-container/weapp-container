use super::*;
use crate::dev_network_tests::now_ns;
use std::{
    thread,
    time::{Duration, Instant},
};

fn scan_pack(page_js: &str) -> std::path::PathBuf {
    crate::dev_network_tests::network_pack(page_js)
}

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_scan_code_keeps_the_sandbox_result() {
    let root = scan_pack(
        "Page({data:{message:'pending'},onLoad(){wx.scanCode({success:res=>this.setData({message:'ok:'+res.result}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
                message == "ok:" || message.contains("permission") || message.contains("fail"),
                "unexpected headless scan result: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "headless scan did not finish: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(simulator.scan_code_state().is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_scan_code_returns_the_submitted_result() {
    let root = scan_pack(
        "Page({data:{message:'pending'},onLoad(){wx.scanCode({timeout:120000,success:res=>{console.log('scan', res.result);this.setData({message:res.result+'|'+res.scanType})},fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
        if let Some(scan) = simulator.scan_code_state() {
            assert_eq!(scan["name"], "wx.scanCode");
            break scan["callId"].as_str().unwrap().to_owned();
        }
        let page = simulator.current_page_state().expect("page");
        assert_eq!(
            page["data"]["message"], "pending",
            "scan finished early: {page}"
        );
        assert!(Instant::now() < deadline, "scan did not open");
        thread::sleep(Duration::from_millis(20));
    };
    let body = serde_json::json!({
        "callId": call_id,
        "result": "devtools-scan",
        "scanType": "QR_CODE"
    });
    simulator
        .apply_scan_request(&serde_json::to_vec(&body).unwrap())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] == "devtools-scan|QR_CODE" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "scan result did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(simulator.scan_code_state().is_none());
    assert!(
        simulator.console_entries().iter().any(|entry| {
            entry["message"].as_str().is_some_and(|message| {
                message.contains("scan") && message.contains("devtools-scan")
            })
        }),
        "scan success console was not recorded: {:?}",
        simulator.console_entries()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_scan_code_cancel_reaches_the_fail_callback() {
    let root = scan_pack(
        "Page({data:{message:'pending'},onLoad(){wx.scanCode({timeout:120000,fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
        if let Some(scan) = simulator.scan_code_state() {
            break scan["callId"].as_str().unwrap().to_owned();
        }
        assert!(Instant::now() < deadline, "scan did not open");
        thread::sleep(Duration::from_millis(20));
    };
    let body = serde_json::json!({"callId": call_id, "cancel": true});
    simulator
        .apply_scan_request(&serde_json::to_vec(&body).unwrap())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] != "pending" {
            let message = page["data"]["message"].as_str().unwrap_or("");
            assert!(
                message.contains("cancel") && !message.contains("fail wx.scanCode"),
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
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_scan_code_keeps_the_first_pending_call() {
    let root = scan_pack(
        "Page({data:{message:'pending'},onLoad(){wx.scanCode({timeout:120000,success:res=>this.setData({result:res.result}),fail:error=>this.setData({first:error.errMsg||'failed'})});wx.scanCode({timeout:120000,fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
        let page = simulator.current_page_state().expect("page");
        if let Some(scan) = simulator.scan_code_state() {
            if page["data"]["message"] != "pending" {
                let message = page["data"]["message"].as_str().unwrap_or("");
                assert!(
                    message.contains("a scan is already open"),
                    "unexpected second scan result: {message}"
                );
                break scan["callId"].as_str().unwrap().to_owned();
            }
        }
        assert!(
            Instant::now() < deadline,
            "second scan did not fail while the first stayed pending: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    };
    simulator.pump(now_ns()).unwrap();
    let pending = simulator
        .scan_code_state()
        .expect("first scan stays pending");
    assert_eq!(pending["callId"], call_id);
    let page = simulator.current_page_state().expect("page");
    assert!(page["data"].get("result").is_none() || page["data"]["result"].is_null());
    let _ = std::fs::remove_dir_all(root);
}

use super::*;
use crate::dev_network_tests::now_ns;
use std::{
    thread,
    time::{Duration, Instant},
};

fn clipboard_pack(page_js: &str) -> std::path::PathBuf {
    crate::dev_network_tests::network_pack(page_js)
}

fn wait_for_message(simulator: &mut Simulator, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "clipboard result did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_clipboard_publishes_page_writes_and_accepts_launcher_text() {
    let root = clipboard_pack(
        "Page({data:{message:'pending'},onLoad(){wx.setClipboardData({data:'devtools-clipboard',success:()=>wx.getClipboardData({success:res=>this.setData({message:res.data}),fail:error=>this.setData({message:error.errMsg||'failed'})}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
    wait_for_message(&mut simulator, "devtools-clipboard");
    assert_eq!(simulator.clipboard_state()["data"], "devtools-clipboard");
    simulator
        .apply_clipboard_request(
            &serde_json::to_vec(&serde_json::json!({"data": "from-launcher"})).unwrap(),
        )
        .unwrap();
    assert_eq!(simulator.clipboard_state()["data"], "from-launcher");
    let batch = simulator
        .dispatch(BridgeEnvelope::request(
            simulator.session_id(),
            "get-clipboard",
            op::API_CALL,
            serde_json::json!({"name": "wx.getClipboardData"}),
        ))
        .unwrap();
    assert!(
        batch.messages.iter().any(|message| {
            message.payload["ok"] == true && message.payload["result"]["data"] == "from-launcher"
        }),
        "getClipboardData missed launcher text: {batch:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn clipboard_request_rejects_missing_or_oversized_data() {
    let missing = crate::dev_clipboard::parse_clipboard_update(br#"{"data":1}"#).unwrap_err();
    assert!(missing.message.contains("data"));
    let oversized = "x".repeat(crate::dev_clipboard::CLIPBOARD_LIMIT + 1);
    let error = crate::dev_clipboard::parse_clipboard_update(
        &serde_json::to_vec(&serde_json::json!({"data": oversized})).unwrap(),
    )
    .unwrap_err();
    assert!(error.message.contains("8192"));
}

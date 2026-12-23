use super::*;
use crate::dev_network_tests::now_ns;
use std::{
    thread,
    time::{Duration, Instant},
};

fn network_status_pack(page_js: &str) -> std::path::PathBuf {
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
            "network status did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_network_status_starts_on_wifi_and_notifies_listeners() {
    let root = network_status_pack(
        "Page({data:{message:'pending'},onLoad(){const page=this;wx.onNetworkStatusChange(res=>page.setData({message:res.networkType}));wx.getNetworkType({success:res=>page.setData({message:res.networkType}),fail:error=>page.setData({message:error.errMsg||'failed'})})}});",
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
    wait_for_message(&mut simulator, "wifi");
    assert_eq!(simulator.network_status_state()["networkType"], "wifi");
    simulator
        .apply_network_status_request(
            &serde_json::to_vec(&serde_json::json!({"networkType": "none"})).unwrap(),
        )
        .unwrap();
    wait_for_message(&mut simulator, "none");
    assert_eq!(simulator.network_status_state()["networkType"], "none");
    assert_eq!(simulator.network_status_state()["isConnected"], false);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn network_status_request_rejects_unknown_type() {
    let error =
        crate::dev_network_status::parse_network_status_update(br#"{"networkType":"ethernet"}"#)
            .unwrap_err();
    assert!(error.message.contains("networkType"));
}

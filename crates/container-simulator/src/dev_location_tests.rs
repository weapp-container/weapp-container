use super::*;
use crate::dev_network_tests::now_ns;
use std::{
    thread,
    time::{Duration, Instant},
};

fn location_pack(page_js: &str) -> std::path::PathBuf {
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
            "location result did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_location_keeps_the_sandbox_permission_and_zero_coordinate() {
    let root = location_pack(
        "Page({data:{message:'pending'},onLoad(){wx.getLocation({success:res=>this.setData({message:'ok:'+res.latitude+','+res.longitude}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
                message.contains("permission") || message.contains("fail"),
                "unexpected headless location result: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "headless location did not finish: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(simulator.location_state().is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_location_returns_the_simulated_coordinate() {
    let root = location_pack(
        "Page({data:{message:'pending'},onLoad(){wx.getLocation({type:'gcj02',success:res=>this.setData({message:res.latitude+','+res.longitude}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
    );
    let mut simulator = Simulator::from_pack_dir(
        &root,
        SimulatorConfig {
            dev_network: true,
            ..SimulatorConfig::default()
        },
    )
    .unwrap();
    simulator
        .apply_location_request(
            &serde_json::to_vec(&serde_json::json!({
                "latitude": 31.2304,
                "longitude": 121.4737,
                "accuracy": 12
            }))
            .unwrap(),
        )
        .unwrap();
    simulator.run().unwrap();
    wait_for_message(&mut simulator, "31.2304,121.4737");
    let state = simulator.location_state().expect("development location");
    assert_eq!(state["latitude"], 31.2304);
    assert_eq!(state["longitude"], 121.4737);
    assert_eq!(state["accuracy"], 12.0);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_location_rejects_an_out_of_range_update() {
    let root = location_pack("Page({data:{message:'pending'}});");
    let mut simulator = Simulator::from_pack_dir(
        &root,
        SimulatorConfig {
            dev_network: true,
            ..SimulatorConfig::default()
        },
    )
    .unwrap();
    let error = simulator
        .apply_location_request(
            &serde_json::to_vec(&serde_json::json!({
                "latitude": 120,
                "longitude": 0
            }))
            .unwrap(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("latitude"));
    let state = simulator.location_state().expect("development location");
    assert_eq!(state["latitude"], 0.0);
    let _ = std::fs::remove_dir_all(root);
}

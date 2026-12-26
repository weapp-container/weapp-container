use super::*;
use crate::dev_network_tests::now_ns;
use std::{
    thread,
    time::{Duration, Instant},
};

fn location_update_pack(page_js: &str) -> std::path::PathBuf {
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
            "location update did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_location_update_keeps_the_sandbox_permission() {
    let root = location_update_pack(
        "Page({data:{message:'pending'},onLoad(){wx.startLocationUpdate({success:()=>this.setData({message:'started'}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
                "unexpected headless location update result: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "headless location update did not finish: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!simulator.location_updates_active());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_location_update_delivers_the_simulated_coordinate() {
    let root = location_update_pack(
        "Page({data:{message:'pending'},onLoad(){wx.onLocationChange(res=>{console.log('locationChange', res.latitude, res.longitude);this.setData({message:res.latitude+','+res.longitude})});wx.startLocationUpdate({type:'gcj02',fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
    wait_for_message(&mut simulator, "0,0");
    assert!(simulator.location_updates_active());
    simulator
        .apply_location_request(
            &serde_json::to_vec(&serde_json::json!({
                "latitude": 31.2304,
                "longitude": 121.4737
            }))
            .unwrap(),
        )
        .unwrap();
    wait_for_message(&mut simulator, "31.2304,121.4737");
    simulator
        .apply_permission_request(br#"{"permission":"location","granted":false}"#)
        .unwrap();
    assert!(!simulator.location_updates_active());
    simulator
        .apply_location_request(br#"{"latitude":22.53,"longitude":113.94}"#)
        .unwrap();
    simulator.pump(now_ns()).unwrap();
    simulator
        .apply_permission_request(br#"{"permission":"location","granted":true}"#)
        .unwrap();
    simulator.pump(now_ns()).unwrap();
    assert_eq!(
        simulator.current_page_state().unwrap()["data"]["message"],
        "31.2304,121.4737"
    );
    assert!(
        simulator.console_entries().iter().any(|entry| {
            entry["message"].as_str().is_some_and(|message| {
                message.contains("locationChange") && message.contains("31.2304")
            })
        }),
        "location change log missing: {:?}",
        simulator.console_entries()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_location_update_stops_after_stop() {
    let root = location_update_pack(
        "Page({data:{message:'pending'},onLoad(){const page=this;wx.onLocationChange(res=>page.setData({message:res.latitude+','+res.longitude}));wx.startLocationUpdate({fail:error=>page.setData({message:error.errMsg||'failed'})})}});",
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
    wait_for_message(&mut simulator, "0,0");
    let batch = simulator
        .dispatch(BridgeEnvelope::request(
            simulator.session_id(),
            "stop-location",
            op::API_CALL,
            serde_json::json!({"name": "wx.stopLocationUpdate"}),
        ))
        .unwrap();
    assert!(
        batch
            .messages
            .iter()
            .any(|message| message.payload["ok"] == true),
        "stopLocationUpdate failed: {batch:?}"
    );
    simulator.pump(now_ns()).unwrap();
    assert!(!simulator.location_updates_active());
    simulator
        .apply_location_request(
            &serde_json::to_vec(&serde_json::json!({
                "latitude": 31.2304,
                "longitude": 121.4737
            }))
            .unwrap(),
        )
        .unwrap();
    simulator.pump(now_ns()).unwrap();
    let page = simulator.current_page_state().expect("page");
    assert_eq!(page["data"]["message"], "0,0");
    let _ = std::fs::remove_dir_all(root);
}

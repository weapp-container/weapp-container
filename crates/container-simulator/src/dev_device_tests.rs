use super::*;
use crate::dev_network_tests::now_ns;
use std::{
    thread,
    time::{Duration, Instant},
};

fn device_pack(page_js: &str) -> std::path::PathBuf {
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
            "device state did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_device_state_follows_page_and_launcher_changes() {
    let root = device_pack(
        "Page({data:{message:'pending'},onLoad(){const page=this;wx.setKeepScreenOn({keepScreenOn:true});wx.vibrateShort({type:'light'});wx.getScreenBrightness({success:brightness=>wx.getBatteryInfo({success:battery=>page.setData({message:brightness.value+','+battery.level}),fail:error=>page.setData({message:error.errMsg||'battery failed'})}),fail:error=>page.setData({message:error.errMsg||'brightness failed'})})}});",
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
    wait_for_message(&mut simulator, "1,100");
    let device = simulator.device_state();
    assert_eq!(device["keepScreenOn"], true);
    assert_eq!(device["vibrations"][0]["kind"], "light");
    simulator
        .apply_device_request(
            &serde_json::to_vec(&serde_json::json!({
                "brightness": 0.4,
                "batteryLevel": 15,
                "batteryCharging": true
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(simulator.device_state()["brightness"], 0.4);
    assert_eq!(simulator.device_state()["batteryLevel"], 15);
    assert_eq!(simulator.device_state()["batteryCharging"], true);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn device_request_rejects_out_of_range_brightness() {
    let error = crate::dev_device::parse_device_update(br#"{"brightness":1.5}"#).unwrap_err();
    assert!(error.message.contains("brightness"));
}

use super::*;
use crate::dev_network_tests::now_ns;
use std::{
    thread,
    time::{Duration, Instant},
};

fn choose_location_pack(page_js: &str) -> std::path::PathBuf {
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
fn headless_choose_location_keeps_the_sandbox_permission() {
    let root = choose_location_pack(
        "Page({data:{message:'pending'},onLoad(){wx.chooseLocation({success:res=>this.setData({message:'ok:'+res.latitude}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
                "unexpected headless chooseLocation result: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "headless chooseLocation did not finish: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert!(simulator.choose_location_state().is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_choose_location_returns_the_submitted_place() {
    let root = choose_location_pack(
        "Page({data:{message:'pending'},onLoad(){wx.chooseLocation({timeout:120000,success:res=>{console.log('chooseLocation', res.name, res.latitude, res.longitude);this.setData({message:res.name+'|'+res.latitude+'|'+res.longitude})},fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
        if let Some(choice) = simulator.choose_location_state() {
            assert_eq!(choice["name"], "wx.chooseLocation");
            break choice["callId"].as_str().unwrap().to_owned();
        }
        let page = simulator.current_page_state().expect("page");
        assert_eq!(
            page["data"]["message"], "pending",
            "chooseLocation finished early: {page}"
        );
        assert!(Instant::now() < deadline, "chooseLocation did not open");
        thread::sleep(Duration::from_millis(20));
    };
    let body = serde_json::json!({
        "callId": call_id,
        "name": "Bund",
        "address": "Zhongshan East 1st Road",
        "latitude": 31.2304,
        "longitude": 121.4737
    });
    simulator
        .apply_choose_location_request(&serde_json::to_vec(&body).unwrap())
        .unwrap();
    wait_for_message(&mut simulator, "Bund|31.2304|121.4737");
    assert!(simulator.choose_location_state().is_none());
    assert!(
        simulator.console_entries().iter().any(|entry| {
            entry["message"].as_str().is_some_and(|message| {
                message.contains("chooseLocation") && message.contains("Bund")
            })
        }),
        "chooseLocation success log missing: {:?}",
        simulator.console_entries()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_choose_location_cancel_reaches_the_fail_callback() {
    let root = choose_location_pack(
        "Page({data:{message:'pending'},onLoad(){wx.chooseLocation({timeout:120000,fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
        if let Some(choice) = simulator.choose_location_state() {
            break choice["callId"].as_str().unwrap().to_owned();
        }
        assert!(Instant::now() < deadline, "chooseLocation did not open");
        thread::sleep(Duration::from_millis(20));
    };
    simulator
        .apply_choose_location_request(
            &serde_json::to_vec(&serde_json::json!({"callId": call_id, "cancel": true})).unwrap(),
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] != "pending" {
            let message = page["data"]["message"].as_str().unwrap_or("");
            assert!(
                message.contains("cancel") && !message.contains("fail wx.chooseLocation"),
                "unexpected cancel result: {message}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "chooseLocation cancel did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_open_location_records_the_requested_place() {
    let root = choose_location_pack(
        "Page({data:{message:'pending'},onLoad(){wx.openLocation({latitude:31.2304,longitude:121.4737,name:'Bund',scale:16,success:res=>this.setData({message:res.errMsg}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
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
    wait_for_message(&mut simulator, "openLocation:ok");
    let opened = simulator.opened_location_state().expect("opened location");
    assert_eq!(opened["latitude"], 31.2304);
    assert_eq!(opened["longitude"], 121.4737);
    assert_eq!(opened["name"], "Bund");
    assert_eq!(opened["scale"], 16.0);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_choose_location_rejects_an_out_of_range_place() {
    let error = crate::dev_choose_location::parse_choose_location_request(
        br#"{"callId":"choice-1","latitude":120,"longitude":0}"#,
    )
    .unwrap_err();
    assert!(error.message.contains("latitude"));
}

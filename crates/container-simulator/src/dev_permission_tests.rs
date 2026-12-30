use super::*;
use crate::dev_network_tests::now_ns;
use std::{
    thread,
    time::{Duration, Instant},
};

fn permission_pack(page_js: &str) -> std::path::PathBuf {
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
            "permission result did not reach the page: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for_finished_message(simulator: &mut Simulator) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        simulator.pump(now_ns()).unwrap();
        let page = simulator.current_page_state().expect("page");
        if page["data"]["message"] != "pending" {
            return page["data"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "permission call did not finish: {page}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn development_simulator(root: &std::path::Path) -> Simulator {
    Simulator::from_pack_dir(
        root,
        SimulatorConfig {
            dev_network: true,
            ..SimulatorConfig::default()
        },
    )
    .unwrap()
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_permissions_start_granted_and_can_be_denied() {
    let root = permission_pack(
        "Page({data:{message:'pending'},onLoad(){const page=this;wx.getSetting({success:setting=>{const granted=setting.authSetting&&setting.authSetting['scope.userLocation'];wx.getLocation({success:res=>page.setData({message:granted+','+res.latitude}),fail:error=>page.setData({message:error.errMsg||'location failed'})})},fail:error=>page.setData({message:error.errMsg||'setting failed'})})}});",
    );
    let mut simulator = development_simulator(&root);
    simulator.run().unwrap();
    wait_for_message(&mut simulator, "true,0");
    let permissions = simulator.permission_state();
    assert_eq!(permissions["location"], true);
    assert_eq!(permissions["camera"], true);
    assert_eq!(permissions["clipboard"], true);
    assert_eq!(permissions["device"], true);
    assert_eq!(permissions["profile"], false);

    simulator
        .apply_permission_request(
            &serde_json::to_vec(&serde_json::json!({
                "permission": "location",
                "granted": false
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(simulator.permission_state()["location"], false);
    let denied = simulator
        .dispatch(BridgeEnvelope::request(
            simulator.session_id(),
            "deny-location",
            op::API_CALL,
            serde_json::json!({"name": "wx.getLocation"}),
        ))
        .unwrap();
    assert!(
        denied.messages.iter().any(|message| {
            message.payload["ok"] == false
                && message.payload["error"]["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("permission denied: location"))
        }),
        "denied location did not fail: {denied:?}"
    );

    simulator
        .apply_permission_request(
            &serde_json::to_vec(&serde_json::json!({
                "permission": "location",
                "granted": true
            }))
            .unwrap(),
        )
        .unwrap();
    let granted = simulator
        .dispatch(BridgeEnvelope::request(
            simulator.session_id(),
            "grant-location",
            op::API_CALL,
            serde_json::json!({"name": "wx.getLocation"}),
        ))
        .unwrap();
    assert!(
        granted.messages.iter().any(|message| {
            message.payload["ok"] == true && message.payload["result"]["latitude"] == 0.0
        }),
        "granted location did not succeed: {granted:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_camera_denial_fails_scan_without_pending_state() {
    let root = permission_pack(
        "Page({data:{message:'pending'},onLoad(){wx.scanCode({success:res=>this.setData({message:res.result}),fail:error=>this.setData({message:error.errMsg||'scan failed'})})}});",
    );
    let mut simulator = development_simulator(&root);
    simulator
        .apply_permission_request(
            &serde_json::to_vec(&serde_json::json!({
                "permission": "camera",
                "granted": false
            }))
            .unwrap(),
        )
        .unwrap();
    simulator.run().unwrap();
    let message = wait_for_finished_message(&mut simulator);
    assert!(
        message.contains("permission") || message.contains("fail"),
        "denied scan did not fail: {message}"
    );
    assert!(simulator.scan_code_state().is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn development_clipboard_and_device_denials_fail_the_matching_calls() {
    let root = permission_pack(
        "Page({data:{message:'pending'},onLoad(){wx.getClipboardData({success:res=>this.setData({message:res.data}),fail:error=>this.setData({message:error.errMsg||'clipboard failed'})})}});",
    );
    let mut simulator = development_simulator(&root);
    simulator
        .apply_permission_request(
            &serde_json::to_vec(&serde_json::json!({
                "permission": "clipboard",
                "granted": false
            }))
            .unwrap(),
        )
        .unwrap();
    simulator.run().unwrap();
    let message = wait_for_finished_message(&mut simulator);
    assert!(
        message.contains("permission") || message.contains("fail"),
        "denied clipboard did not fail: {message}"
    );

    simulator
        .apply_permission_request(
            &serde_json::to_vec(&serde_json::json!({
                "permission": "device",
                "granted": false
            }))
            .unwrap(),
        )
        .unwrap();
    let denied = simulator
        .dispatch(BridgeEnvelope::request(
            simulator.session_id(),
            "deny-device",
            op::API_CALL,
            serde_json::json!({"name": "wx.setKeepScreenOn", "keepScreenOn": true}),
        ))
        .unwrap();
    assert!(
        denied.messages.iter().any(|message| {
            message.payload["ok"] == false
                && message.payload["error"]["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("permission denied: device"))
        }),
        "denied device did not fail: {denied:?}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_location_stays_denied_until_the_sandbox_grants_it() {
    let root = permission_pack(
        "Page({data:{message:'pending'},onLoad(){wx.getLocation({success:res=>this.setData({message:'ok:'+res.latitude}),fail:error=>this.setData({message:error.errMsg||'failed'})})}});",
    );
    let mut simulator = Simulator::from_pack_dir(&root, SimulatorConfig::default()).unwrap();
    simulator.run().unwrap();
    let message = wait_for_finished_message(&mut simulator);
    assert!(
        message.contains("permission") || message.contains("fail"),
        "headless location unexpectedly succeeded: {message}"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn permission_request_rejects_unknown_names_and_missing_grants() {
    let unknown = crate::dev_permission::parse_permission_update(
        br#"{"permission":"network","granted":true}"#,
    )
    .unwrap_err();
    assert!(unknown.message.contains("permission"));
    let missing = crate::dev_permission::parse_permission_update(br#"{"permission":"location"}"#)
        .unwrap_err();
    assert!(missing.message.contains("granted"));
}

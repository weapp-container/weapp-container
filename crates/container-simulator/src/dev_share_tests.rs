use crate::{Simulator, SimulatorConfig};

#[test]
#[cfg(feature = "quickjs-native")]
fn development_share_app_message_records_snapshot_with_monotonic_sequence() {
    let root = crate::dev_network_tests::network_pack(
        "Page({data:{},onLoad(){wx.shareAppMessage({title:'阿澄 送你一束花',path:'/pages/receive/index?g=abc',imageUrl:'/assets/bg/stage.webp'});wx.shareAppMessage({title:'第二次分享',path:'/pages/receive/index?g=def'});}});",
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
    let share = simulator
        .share_app_message_state()
        .expect("shareAppMessage state should be recorded in dev mode");
    assert_eq!(share["sequence"], 2);
    assert_eq!(share["api"], "wx.shareAppMessage");
    assert_eq!(share["title"], "第二次分享");
    assert_eq!(share["path"], "/pages/receive/index?g=def");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[cfg(feature = "quickjs-native")]
fn headless_share_app_message_keeps_dev_ui_state_absent() {
    let root = crate::dev_network_tests::network_pack(
        "Page({data:{},onLoad(){wx.shareAppMessage({title:'Headless Share',path:'/pages/receive/index?g=1'});}});",
    );
    let mut simulator = Simulator::from_pack_dir(
        &root,
        SimulatorConfig {
            dev_network: false,
            ..SimulatorConfig::default()
        },
    )
    .unwrap();
    simulator.run().unwrap();
    assert!(
        simulator.share_app_message_state().is_none(),
        "headless runs must not expose dev share card state"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn simulator_web_ui_includes_mock_share_card_controls() {
    let html = include_str!("web-ui.html");
    assert!(html.contains("id=\"shareCard\""));
    assert!(html.contains("id=\"shareCardOpen\""));
    assert!(html.contains("id=\"shareCardClose\""));
    assert!(html.contains("renderShareCard()"));
    assert!(html.contains("openSharePath()"));
}

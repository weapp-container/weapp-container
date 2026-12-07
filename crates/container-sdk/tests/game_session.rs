#![cfg(feature = "quickjs-native")]

use container_ir::{
    hex_digest, AppInfo, CapabilitySupport, CompilerInfo, ContainerManifestV1, Module,
    ModuleFormat, ModuleScope, GAME_MANIFEST_SCHEMA_VERSION,
};
use container_sdk::{ContainerConfig, ContainerSession, LoadOptions, PackSource};
use serde_json::json;
use std::fs;

const GAME: &str = r#"
const canvas = wx.createCanvas();
const context = canvas.getContext('2d');
function paint(color) {
  context.fillStyle = color;
  context.fillRect(0, 0, canvas.width, canvas.height);
}
paint('#ff0000');
wx.onTouchEnd(event => {
  if (event.changedTouches[0].x === 5) paint('#0000ff');
});
wx.onShow(() => requestAnimationFrame(() => paint('#00ff00')));
"#;

fn game_pack(game: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let blobs = directory.path().join("blobs/sha256");
    fs::create_dir_all(&blobs).unwrap();
    let modules = [
        ("game.js", game, ModuleFormat::Commonjs),
        ("game.json", "{}", ModuleFormat::Json),
    ]
    .into_iter()
    .map(|(path, source, format)| {
        let sha256 = hex_digest(source.as_bytes());
        fs::write(blobs.join(&sha256), source).unwrap();
        Module {
            id: format!("module:{path}"),
            sha256,
            format,
            scope: ModuleScope::App,
            dependencies: Vec::new(),
        }
    })
    .collect();
    let mut manifest = ContainerManifestV1 {
        schema_version: GAME_MANIFEST_SCHEMA_VERSION,
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "sdk-game-session".into(),
            platform: "weapp".into(),
        },
        app: AppInfo {
            app_json: "game.json".into(),
            entry_module: "game.js".into(),
        },
        modules,
        capabilities: [
            "wx.createCanvas",
            "wx.createCanvasContext",
            "wx.canvas.draw",
            "wx.onTouchEnd",
            "wx.onShow",
            "requestAnimationFrame",
        ]
        .into_iter()
        .map(|name| (name.to_owned(), CapabilitySupport::Partial))
        .collect(),
        ..ContainerManifestV1::default()
    };
    manifest.refresh_integrity().unwrap();
    fs::write(
        directory.path().join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    directory
}

#[test]
fn sdk_game_uses_route_free_frames_and_native_touch_lifecycle() {
    let directory = game_pack(GAME);
    let config = ContainerConfig {
        gpu_required: Some(false),
        ..ContainerConfig::default()
    };
    let mut session = ContainerSession::new(config).unwrap();
    let source = PackSource::Directory(directory.path().into());
    session
        .load(source.clone(), LoadOptions::default())
        .unwrap();
    let state = session.state().unwrap();
    assert!(state["page"].is_null());
    let (first_revision, first) = session.frame_snapshot().unwrap().unwrap();
    assert_eq!(&first.pixels[..4], &[255, 0, 0, 255]);
    let point = json!({ "identifier": 1, "clientX": 5, "clientY": 10, "pageX": 5, "pageY": 10 });
    let touch =
        json!({ "type": "touchend", "touches": [], "changedTouches": [point], "timeStamp": 12 });
    session
        .input(vec![touch.clone(), json!({ "type": "tap" })])
        .unwrap();
    let (touch_revision, tapped) = session.frame_snapshot().unwrap().unwrap();
    assert!(touch_revision > first_revision);
    assert_eq!(&tapped.pixels[..4], &[0, 0, 255, 255]);

    session.set_foreground(false).unwrap();
    assert_eq!(
        session.input(vec![touch]).unwrap_err().code,
        "ERR_BACKGROUND"
    );
    let clock = container_sdk::clock_now_ns();
    session.pump(clock).unwrap();
    assert_eq!(session.frame_snapshot().unwrap().unwrap().0, touch_revision);
    session.set_foreground(true).unwrap();
    session.pump(clock + 100_000_000).unwrap();
    let (_, resumed) = session.frame_snapshot().unwrap().unwrap();
    assert_eq!(&resumed.pixels[..4], &[0, 255, 0, 255]);

    session.resize(600, 300).unwrap();
    let (_, resized) = session.frame_snapshot().unwrap().unwrap();
    assert_eq!((resized.width, resized.height), (600, 300));
    session.load(source, LoadOptions::default()).unwrap();
    let (_, reopened) = session.frame_snapshot().unwrap().unwrap();
    assert_eq!(&reopened.pixels[..4], &[255, 0, 0, 255]);
}

#[test]
fn sdk_game_has_a_drawable_before_the_first_animation_callback() {
    let directory = game_pack(&GAME.replace(
        "paint('#ff0000');",
        "requestAnimationFrame(() => paint('#ff0000'));",
    ));
    let mut session = ContainerSession::new(ContainerConfig::default()).unwrap();
    session
        .load(
            PackSource::Directory(directory.path().into()),
            LoadOptions::default(),
        )
        .unwrap();
    let (_, startup) = session.frame_snapshot().unwrap().unwrap();
    assert_eq!(startup.frame_id, 0);
    assert_eq!(&startup.pixels[..4], &[0, 0, 0, 0]);
    session
        .pump(container_sdk::clock_now_ns() + 100_000_000)
        .unwrap();
    let (_, drawn) = session.frame_snapshot().unwrap().unwrap();
    assert_ne!(drawn.frame_id, 0);
}

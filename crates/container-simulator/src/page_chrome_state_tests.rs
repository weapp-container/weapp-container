use super::*;
use container_ir::{
    parse_wxml, parse_wxss, AppInfo, CompilerInfo, Integrity, Module, ModuleFormat, ModuleScope,
    Route, RouteKind, Style, StyleScope, Template,
};
use std::sync::atomic::{AtomicU64, Ordering};

static CHROME_PACK_ID: AtomicU64 = AtomicU64::new(0);

fn write_blob(root: &Path, bytes: &[u8]) -> String {
    let hash = hex_digest(bytes);
    fs::write(root.join("blobs/sha256").join(&hash), bytes).unwrap();
    hash
}

fn chrome_pack() -> PathBuf {
    let nonce = CHROME_PACK_ID.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "weapp-simulator-chrome-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(root.join("blobs/sha256")).unwrap();
    let app_json = r##"{"pages":["pages/home/index","pages/mine/index","pages/detail/index"],"window":{"navigationBarTitleText":"DevTools development loop","navigationBarBackgroundColor":"#ffffff","navigationBarTextStyle":"black"},"tabBar":{"color":"#53616c","selectedColor":"#177245","backgroundColor":"#ffffff","list":[{"pagePath":"pages/home/index","text":"Home"},{"pagePath":"pages/mine/index","text":"Mine"}]}}"##;
    let home_wxml = parse_wxml("<view>Home</view>")
        .unwrap()
        .canonical_json()
        .unwrap();
    let mine_wxml = parse_wxml("<view>Mine</view>")
        .unwrap()
        .canonical_json()
        .unwrap();
    let detail_wxml = parse_wxml("<view>Detail</view>")
        .unwrap()
        .canonical_json()
        .unwrap();
    let wxss = parse_wxss("view { color: #123456; }")
        .unwrap()
        .canonical_json()
        .unwrap();
    let app_js = "App({});";
    let page_js = "Page({data:{}});";
    let app_json_hash = write_blob(&root, app_json.as_bytes());
    let home_hash = write_blob(&root, &home_wxml);
    let mine_hash = write_blob(&root, &mine_wxml);
    let detail_hash = write_blob(&root, &detail_wxml);
    let wxss_hash = write_blob(&root, &wxss);
    let app_js_hash = write_blob(&root, app_js.as_bytes());
    let page_js_hash = write_blob(&root, page_js.as_bytes());
    let route = |path: &str| Route {
        id: format!("route:{path}"),
        path: path.into(),
        kind: RouteKind::Page,
        config: None,
        entry_module: "module:page.js".into(),
    };
    let mut manifest = ContainerManifestV1 {
        compiler: CompilerInfo {
            name: "weapp-vite".into(),
            commit: "sim-chrome-test".into(),
            platform: "weapp".into(),
        },
        app: AppInfo {
            app_json: "app.json".into(),
            entry_module: "module:app.js".into(),
        },
        routes: vec![
            route("pages/home/index"),
            route("pages/mine/index"),
            route("pages/detail/index"),
        ],
        templates: vec![
            Template {
                id: "template:pages/home/index.wxml".into(),
                wxml_ast: format!("sha256:{home_hash}"),
                bindings: Vec::new(),
                wxs_modules: Default::default(),
            },
            Template {
                id: "template:pages/mine/index.wxml".into(),
                wxml_ast: format!("sha256:{mine_hash}"),
                bindings: Vec::new(),
                wxs_modules: Default::default(),
            },
            Template {
                id: "template:pages/detail/index.wxml".into(),
                wxml_ast: format!("sha256:{detail_hash}"),
                bindings: Vec::new(),
                wxs_modules: Default::default(),
            },
        ],
        styles: ["pages/home/index", "pages/mine/index", "pages/detail/index"]
            .into_iter()
            .map(|path| Style {
                id: format!("style:{path}.wxss"),
                wxss_ir: format!("sha256:{wxss_hash}"),
                scope: StyleScope::Page,
            })
            .collect(),
        modules: vec![
            Module {
                id: "module:app.json".into(),
                sha256: app_json_hash,
                format: ModuleFormat::Json,
                scope: ModuleScope::App,
                dependencies: Vec::new(),
            },
            Module {
                id: "module:app.js".into(),
                sha256: app_js_hash,
                format: ModuleFormat::Commonjs,
                scope: ModuleScope::App,
                dependencies: Vec::new(),
            },
            Module {
                id: "module:page.js".into(),
                sha256: page_js_hash,
                format: ModuleFormat::Commonjs,
                scope: ModuleScope::Page,
                dependencies: Vec::new(),
            },
        ],
        integrity: Integrity {
            algorithm: "sha256".into(),
            root: String::new(),
        },
        ..Default::default()
    };
    manifest.refresh_integrity().unwrap();
    fs::write(
        root.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    root
}

#[test]
#[cfg(feature = "quickjs-native")]
fn page_chrome_state_reports_title_and_visible_tab_bar() {
    let root = chrome_pack();
    let mut simulator = Simulator::from_pack_dir(
        &root,
        SimulatorConfig {
            route: Some("pages/home/index".into()),
            ..SimulatorConfig::default()
        },
    )
    .unwrap();
    simulator.run().unwrap();
    let chrome = simulator.page_chrome_state().expect("page chrome");
    assert_eq!(chrome["title"], "DevTools development loop");
    assert_eq!(chrome["navigationStyle"], "default");
    assert_eq!(chrome["canGoBack"], false);
    assert_eq!(chrome["tabBar"]["visible"], true);
    assert_eq!(chrome["tabBar"]["selectedIndex"], 0);
    assert_eq!(chrome["tabBar"]["list"][0]["text"], "Home");
    assert_eq!(chrome["tabBar"]["list"][1]["text"], "Mine");
    let _ = fs::remove_dir_all(root);
}

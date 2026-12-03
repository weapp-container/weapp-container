use container_bridge::{op, BridgeBatch, BridgeEnvelope, EnvelopeKind};
use container_core::EngineKind;
use container_ir::{PresentationKey, RendererProfile};
use container_render_skia::PageRenderMode;

#[cfg(feature = "desktop-window")]
mod desktop;
mod device_dev;
use container_runtime::engine_provider_compiled;
use container_simulator::browser_dev_runner::{
    run_browser_dev, BrowserDevReportLocation, BrowserDevRunConfig,
};
use container_simulator::dev::{DevConfig, DevEvent, DevSupervisor};
use container_simulator::presentation::{
    FrameCadence, PresentationRequest, PresentationSettings, RenderScale,
};
use container_simulator::web::{DevDiagnostic as WebDiagnostic, WebSurface};
use container_simulator::{Simulator, SimulatorConfig};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

fn usage() {
    eprintln!("Web dev host fixtures: --host-fixtures <json-file> (loopback only)");
    eprintln!("Portable game packs run with: weapp-simulator dev --pack <dir> [--host <address>] [--port <number>]");
    eprintln!("Usage: weapp-simulator <run|dispatch> --pack <dir> [options]\n       weapp-simulator dev --project <dir> [options]\n\nRun/dispatch options:\n  --pack <dir>       container-pack output directory\n  --engine <name>    quickjs (default) or v8\n  --route <path>     initial page route\n  --viewport <WxH>   logical viewport (default 375x667)\n  --data-json <json> initial WXML data object\n  --trace <file>     write normalized JSON bridge trace\n  --snapshot <file>  write RGBA snapshot JSON\n  --report <file>    write simulator report JSON\n  --script <file>    JSONL bridge fixture; run executes after startup, dispatch is complete input; '-' reads stdin\n\nDev options:\n  --project <dir>    weapp-vite project root\n  --surface <name>   web, desktop, both, or devices\n  --engine <name>    quickjs (default) or v8\n  --route <path>     initial page route\n  --viewport <WxH>   logical viewport (default 375x667)\n  --data-json <json> initial WXML data object\n  --render-scale <value> auto (display DPR, explicit target budget), 1, 1.5, 2, 3 or 4\n  --renderer <name> auto (default), skia or webview\n  --web-runtime <name> remote (default) or browser\n  --browser-runtime-dir <dir> completed, independently pinned Worker producer\n  --browser-runtime-pins <file> independent producer pins (required with browser)\n  --renderer-assets <dir> pinned CanvasKit/font asset bundle\n  --software         explicitly use legacy CPU raster + RGBA preview\n  --fps <number>    automatic presentation target: 15, 30, 60 (default), 120\n  --host <address>   Web surface bind address (default: 127.0.0.1)\n  --port <number>    Web surface port (default: 5179)\n  --device-host <ip> native device bind (default: 0.0.0.0)\n  --device-port <n> native device TLS port (default: 5180)\n  --device-advertise-host <host> LAN/VPN address for pairing\n  --wv-bin <path>    wv executable (default: wv)\n  --node-bin <path>  node executable (default: node)\n  --out-dir <dir>    pack generations directory\n  --open             open the Web surface in the default browser\n\nThe desktop surface requires `--features desktop-window`; `both` requires the\nsame feature and shares one simulator session with the Web surface.\nBrowser development requires web + quickjs + explicit webview or skia and IPv4\nloopback. Skia requires an independently pinned CanvasKit runtime producer. It uses --viewport/default 375x667, not saved remote presentation\npreferences. Skia accepts --render-scale (default auto, display DPR with explicit target budget); DOM uses browser density. It rejects --software, --wv-bin, renderer assets and FPS.\nKeep its original preview open until Stop reports closed; page loss has no takeover.\nA run --script JSONL file may include {{\"simulatorControl\":\"advance\",\"advanceMs\":N}} to pump the host clock after startup. N is an integer from 0 through 60000 and is not a guest API.");
}

fn main() {
    if let Err(error) = run_cli() {
        eprintln!("weapp-simulator: {error}");
        std::process::exit(1);
    }
}

// Package managers may forward their argument separator unchanged (for
// example `pnpm simulator:dev -- --project ...`). This CLI has no positional
// operands after the subcommand, so separators between options are optional.
// Only skip while reading an option/command; option values are read directly
// so literal values such as `--route --` are not silently rewritten.
fn next_cli_option(args: &mut impl Iterator<Item = String>) -> Option<String> {
    args.find(|argument| argument != "--")
}

fn run_cli() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let command = next_cli_option(&mut args).unwrap_or_else(|| "run".into());
    if command == "--help" || command == "-h" {
        usage();
        return Ok(());
    }
    if command == "dev" {
        return run_dev_cli(args.collect());
    }
    if command != "run" && command != "dispatch" {
        usage();
        return Err(format!("unknown command {command}").into());
    }
    let mut pack: Option<PathBuf> = None;
    let mut config = SimulatorConfig::default();
    let mut trace = None;
    let mut snapshot = None;
    let mut report = None;
    let mut script = None;
    while let Some(arg) = next_cli_option(&mut args) {
        match arg.as_str() {
            "--pack" => pack = Some(PathBuf::from(args.next().ok_or("--pack requires a path")?)),
            "--engine" => {
                config.engine = match args
                    .next()
                    .ok_or("--engine requires quickjs or v8")?
                    .as_str()
                {
                    "quickjs" | "quick-js" => EngineKind::Quickjs,
                    "v8" => EngineKind::V8,
                    value => return Err(format!("unknown engine {value}").into()),
                }
            }
            "--route" => config.route = Some(args.next().ok_or("--route requires a path")?),
            "--data-json" => {
                config.initial_data = serde_json::from_str(
                    &args.next().ok_or("--data-json requires a JSON object")?,
                )?;
                if !config.initial_data.is_object() {
                    return Err("--data-json must be a JSON object".into());
                }
            }
            "--viewport" => {
                let value = args.next().ok_or("--viewport requires WIDTHxHEIGHT")?;
                let (width, height) = value
                    .split_once('x')
                    .ok_or("--viewport must be WIDTHxHEIGHT")?;
                config.viewport.width = width.parse()?;
                config.viewport.height = height.parse()?;
            }
            "--trace" => trace = Some(PathBuf::from(args.next().ok_or("--trace requires a path")?)),
            "--snapshot" => {
                snapshot = Some(PathBuf::from(
                    args.next().ok_or("--snapshot requires a path")?,
                ))
            }
            "--report" => {
                report = Some(PathBuf::from(
                    args.next().ok_or("--report requires a path")?,
                ))
            }
            "--script" => script = Some(args.next().ok_or("--script requires a path")?),
            "--help" | "-h" => {
                usage();
                return Ok(());
            }
            value => return Err(format!("unknown option {value}").into()),
        }
    }
    let pack = pack.ok_or("--pack is required")?;
    let mut simulator = Simulator::from_pack_dir(pack, config)?;
    if command == "run" {
        let result = simulator.run()?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        // A run may be followed by a deterministic JSONL bridge fixture. This
        // keeps the canonical startup lifecycle in one place while allowing
        // engine/host conformance to exercise API calls against the live
        // session. Each line remains one complete envelope or batch, so no
        // per-node boundary is introduced.
        if let Some(script) = script {
            let source = if script == "-" {
                let mut source = String::new();
                io::stdin().read_to_string(&mut source)?;
                source
            } else {
                fs::read_to_string(script)?
            };
            for value in simulator.execute_headless_script(&source)? {
                println!("{}", serde_json::to_string(&value)?);
            }
        }
    } else {
        let script = script.ok_or("dispatch requires --script <file|->")?;
        let source = if script == "-" {
            let mut source = String::new();
            io::stdin().read_to_string(&mut source)?;
            source
        } else {
            fs::read_to_string(script)?
        };
        for batch in simulator.dispatch_jsonl(&source)? {
            println!("{}", serde_json::to_string(&batch)?);
        }
    }
    if let Some(path) = trace {
        simulator.write_trace(path)?;
    }
    if let Some(path) = snapshot {
        simulator.write_snapshot(path)?;
    }
    if let Some(path) = report {
        let value = if command == "run" {
            simulator.report("passed")
        } else {
            simulator.report("dispatched")
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, serde_json::to_vec_pretty(&value)?)?;
    }
    Ok(())
}

fn run_dev_cli(arguments: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let mut project = None;
    let mut pack = None;
    let mut wv_bin = None;
    let mut node_bin = None;
    let mut out_dir = None;
    let mut host_fixtures = None;
    let mut browser_runtime_dir = None;
    let mut browser_runtime_pins = None;
    let mut config = SimulatorConfig::default();
    let mut surface = "web".to_owned();
    let mut host = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    let mut port: u16 = 5179;
    let mut device_host = "0.0.0.0".to_owned();
    let mut device_port: u16 = 5180;
    let mut device_advertise_host = None;
    let mut open = false;
    let mut software = false;
    let mut renderer_assets = env::var_os("WEAPP_CONTAINER_RENDERER_ASSETS").map(PathBuf::from);
    let mut web_runtime = "remote".to_owned();
    let mut renderer = "auto".to_owned();
    let mut explicit_viewport = false;
    let mut explicit_scale = None;
    let mut explicit_fps = None;
    let mut args = arguments.into_iter();
    while let Some(arg) = next_cli_option(&mut args) {
        match arg.as_str() {
            "--pack" => pack = Some(PathBuf::from(args.next().ok_or("--pack requires a path")?)),
            "--project" => {
                project = Some(PathBuf::from(
                    args.next().ok_or("--project requires a path")?,
                ))
            }
            "--wv-bin" => {
                wv_bin = Some(PathBuf::from(
                    args.next().ok_or("--wv-bin requires a path")?,
                ))
            }
            "--node-bin" => {
                node_bin = Some(PathBuf::from(
                    args.next().ok_or("--node-bin requires a path")?,
                ))
            }
            "--out-dir" => {
                out_dir = Some(PathBuf::from(
                    args.next().ok_or("--out-dir requires a path")?,
                ))
            }
            "--host-fixtures" => {
                host_fixtures = Some(PathBuf::from(
                    args.next().ok_or("--host-fixtures requires a JSON file")?,
                ));
            }
            "--browser-runtime-dir" => {
                let path =
                    PathBuf::from(args.next().ok_or("--browser-runtime-dir requires a path")?);
                if browser_runtime_dir.replace(path).is_some() {
                    return Err("duplicate --browser-runtime-dir".into());
                }
            }
            "--browser-runtime-pins" => {
                let path = PathBuf::from(
                    args.next()
                        .ok_or("--browser-runtime-pins requires a file")?,
                );
                if browser_runtime_pins.replace(path).is_some() {
                    return Err("duplicate --browser-runtime-pins".into());
                }
            }
            "--surface" => {
                surface = args
                    .next()
                    .ok_or("--surface requires web, desktop, both, or devices")?
            }
            "--host" => {
                let value = args.next().ok_or("--host requires an IP address")?;
                host = value
                    .parse()
                    .map_err(|_| format!("invalid --host address: {value}"))?;
            }
            "--port" => {
                let value = args.next().ok_or("--port requires a number")?;
                port = value
                    .parse()
                    .map_err(|_| format!("invalid --port: {value}"))?;
            }
            "--device-host" => {
                device_host = args.next().ok_or("--device-host requires an IP address")?;
                let _: std::net::IpAddr = device_host.parse()?;
            }
            "--device-port" => {
                device_port = args
                    .next()
                    .ok_or("--device-port requires a port")?
                    .parse()?;
            }
            "--device-advertise-host" => {
                device_advertise_host = Some(
                    args.next()
                        .ok_or("--device-advertise-host requires a hostname or IP")?,
                );
            }
            "--open" => open = true,
            "--software" => software = true,
            "--renderer-assets" => {
                renderer_assets = Some(PathBuf::from(
                    args.next().ok_or("--renderer-assets requires a path")?,
                ))
            }
            "--web-runtime" => {
                web_runtime = args
                    .next()
                    .ok_or("--web-runtime requires remote or browser")?
            }
            "--renderer" => {
                renderer = args
                    .next()
                    .ok_or("--renderer requires auto, skia or webview")?
            }
            "--engine" => {
                config.engine =
                    parse_engine(&args.next().ok_or("--engine requires quickjs or v8")?)?;
            }
            "--route" => config.route = Some(args.next().ok_or("--route requires a path")?),
            "--data-json" => {
                config.initial_data =
                    serde_json::from_str(&args.next().ok_or("--data-json requires JSON")?)?;
                if !config.initial_data.is_object() {
                    return Err("--data-json must be a JSON object".into());
                }
            }
            "--viewport" => {
                explicit_viewport = true;
                let value = args.next().ok_or("--viewport requires WIDTHxHEIGHT")?;
                let (width, height) = value
                    .split_once('x')
                    .ok_or("--viewport must be WIDTHxHEIGHT")?;
                config.viewport.width = width.parse()?;
                config.viewport.height = height.parse()?;
            }
            "--render-scale" => {
                explicit_scale = Some(RenderScale::parse(
                    &args
                        .next()
                        .ok_or("--render-scale requires auto or a number")?,
                )?);
            }
            "--fps" => {
                explicit_fps = Some(
                    args.next()
                        .ok_or("--fps requires 15, 30, 60 or 120")?
                        .parse::<u32>()?,
                );
            }
            "--help" | "-h" => {
                usage();
                return Ok(());
            }
            value => return Err(format!("unknown dev option {value}").into()),
        }
    }
    if pack.is_some() && project.is_some() {
        return Err("dev accepts either --pack or --project".into());
    }
    if let Some(pack) = pack {
        if surface != "web"
            || config.engine != EngineKind::Quickjs
            || renderer != "auto"
            || web_runtime != "remote"
            || software
            || host_fixtures.is_some()
            || browser_runtime_dir.is_some()
            || browser_runtime_pins.is_some()
            || renderer_assets.is_some()
            || explicit_scale.is_some()
            || explicit_fps.is_some()
        {
            return Err("ERR_UNSUPPORTED_CAPABILITY: dev --pack currently requires the QuickJS Web surface with automatic software presentation".into());
        }
        return run_game_web(pack, host, port, open, config);
    }
    let project = project.ok_or("dev requires --project <path>")?;
    if let Some(path) = host_fixtures {
        if surface != "web" || web_runtime != "remote" || !host.is_loopback() {
            return Err(
                "--host-fixtures requires the default Web runtime on a loopback address".into(),
            );
        }
        config.host_fixtures = container_simulator::HostFixtures::read(&path)
            .map_err(|error| format!("Invalid host fixtures {}: {error}", path.display()))?;
    }
    if !matches!(surface.as_str(), "web" | "desktop" | "both" | "devices") {
        return Err(
            format!("unknown surface {surface}; expected web, desktop, both, or devices").into(),
        );
    }
    if surface == "devices" {
        if config.engine != EngineKind::Quickjs {
            return Err(
                "ERR_ENGINE: native Dev Player requires quickjs; no watcher was started".into(),
            );
        }
        if web_runtime != "remote"
            || renderer == "webview"
            || software
            || browser_runtime_dir.is_some()
            || browser_runtime_pins.is_some()
            || renderer_assets.is_some()
            || explicit_viewport
            || explicit_scale.is_some()
            || explicit_fps.is_some()
            || config.initial_data != json!({})
        {
            return Err("ERR_UNSUPPORTED_CAPABILITY: devices own their native GPU, viewport and startup state; browser/software/presentation overrides are unavailable; no watcher was started".into());
        }
        if !matches!(renderer.as_str(), "auto" | "skia") {
            return Err("--renderer requires auto or skia for devices".into());
        }
        let mut dev = DevConfig::new(project, config);
        if let Some(value) = wv_bin {
            dev.wv_bin = value;
        }
        if let Some(value) = node_bin {
            dev.node_bin = value;
        }
        if let Some(value) = out_dir {
            dev.output_dir = value;
        }
        return device_dev::run(
            dev,
            device_dev::DeviceOptions {
                host: device_host,
                port: device_port,
                admin_port: port,
                advertise_host: device_advertise_host,
                open,
            },
        );
    }
    if !matches!(web_runtime.as_str(), "remote" | "browser") {
        return Err("--web-runtime requires remote or browser; no watcher was started".into());
    }
    if !matches!(renderer.as_str(), "auto" | "skia" | "webview") {
        return Err("--renderer requires auto, skia or webview; no watcher was started".into());
    }
    if web_runtime == "browser" {
        if config.engine != EngineKind::Quickjs {
            return Err("ERR_ENGINE: Browser development requires the pinned quickjs-wasm Worker; v8 is unavailable; no watcher was started".into());
        }
        if surface != "web" || !matches!(renderer.as_str(), "webview" | "skia") || software {
            return Err("ERR_UNSUPPORTED_CAPABILITY: Browser development requires --surface web --renderer webview|skia without --software; auto and native surfaces are not attached; no watcher was started".into());
        }
        if !matches!(host, std::net::IpAddr::V4(address) if address.is_loopback()) {
            return Err("ERR_UNSUPPORTED_CAPABILITY: Browser development requires an IPv4 loopback --host; no watcher was started".into());
        }
        if wv_bin.is_some() {
            return Err("ERR_UNSUPPORTED_CAPABILITY: Browser development uses the fixed vendor compiler and does not accept --wv-bin; no watcher was started".into());
        }
        if renderer_assets.is_some() {
            return Err("ERR_UNSUPPORTED_CAPABILITY: Browser development uses its pinned runtime producer and does not accept --renderer-assets or WEAPP_CONTAINER_RENDERER_ASSETS; no watcher was started".into());
        }
        if explicit_fps.is_some() {
            return Err("ERR_UNSUPPORTED_CAPABILITY: Browser development does not yet apply --fps; no watcher was started".into());
        }
        if renderer == "webview" && explicit_scale.is_some() {
            return Err("ERR_UNSUPPORTED_CAPABILITY: DOM density belongs to the browser; --render-scale requires --renderer skia; no watcher was started".into());
        }
        let producer_directory = browser_runtime_dir
            .ok_or("Browser development requires --browser-runtime-dir; no watcher was started")?;
        let pins_file = browser_runtime_pins
            .ok_or("Browser development requires --browser-runtime-pins; no watcher was started")?;
        // The browser owns presentation. Do not read the remote raster
        // surface's density/FPS preferences and silently ignore them.
        // Its logical viewport is explicitly supplied or the fixed default.
        let profile = if renderer == "skia" {
            RendererProfile::Skia
        } else {
            RendererProfile::WebView
        };
        let startup_intent = browser_startup_intent(
            &config,
            profile,
            (renderer == "skia").then(|| explicit_scale.unwrap_or_default()),
        )?;
        let output_dir =
            out_dir.unwrap_or_else(|| DevConfig::new(&project, config.clone()).output_dir);
        // Install the cooperative handler before the runner creates a listener,
        // credential process, preparation owner, compiler or immutable store.
        let shutdown = install_shutdown_handler()?;
        return run_browser_dev(
            BrowserDevRunConfig {
                project,
                producer_directory,
                pins_file,
                node_bin: node_bin.unwrap_or_else(|| PathBuf::from("node")),
                output_dir,
                host,
                port,
                startup_intent,
                duration: None,
                report_location: BrowserDevReportLocation::RunDirectory,
            },
            shutdown,
            |url| {
                if open {
                    open_browser(url);
                }
            },
        );
    }
    if browser_runtime_dir.is_some() || browser_runtime_pins.is_some() {
        return Err("--browser-runtime-dir and --browser-runtime-pins require --web-runtime browser; no watcher was started".into());
    }
    let mut presentation = PresentationSettings::load(&project)?;
    if explicit_viewport {
        if !config.viewport.width.is_finite()
            || !config.viewport.height.is_finite()
            || config.viewport.width.fract() != 0.0
            || config.viewport.height.fract() != 0.0
            || config.viewport.width <= 0.0
            || config.viewport.height <= 0.0
        {
            return Err("dev logical viewport must have positive integer dimensions".into());
        }
        presentation.logical_width = config.viewport.width as u32;
        presentation.logical_height = config.viewport.height as u32;
    }
    if let Some(scale) = explicit_scale {
        presentation.render_scale = scale;
    }
    if let Some(fps) = explicit_fps {
        presentation.fps = fps;
    }
    presentation.effective_scale = presentation.render_scale.effective(1.0)?;
    presentation.validate()?;
    config.viewport.width = presentation.logical_width as f32;
    config.viewport.height = presentation.logical_height as f32;
    config.render_scale = presentation.effective_scale;
    if open && surface == "desktop" {
        return Err("--open requires --surface web or both; no watcher was started".into());
    }
    if !engine_provider_compiled(config.engine) {
        let engine = match config.engine {
            EngineKind::Quickjs => "quickjs-native",
            EngineKind::V8 => "v8-native",
        };
        return Err(format!(
            "ERR_ENGINE: requested engine provider is not compiled: enable `--features {engine}`; no watcher was started"
        )
        .into());
    }
    #[cfg(not(feature = "desktop-window"))]
    if matches!(surface.as_str(), "desktop" | "both") {
        return Err(format!(
            "{surface} surface requires `--features desktop-window`; no watcher was started"
        )
        .into());
    }
    config.renderer_override = match renderer.as_str() {
        "skia" => Some(RendererProfile::Skia),
        "webview" => Some(RendererProfile::WebView),
        _ => None,
    };
    if renderer == "webview" && (surface != "web" || software) {
        return Err("ERR_UNSUPPORTED_CAPABILITY: the attached DOM presenter requires --surface web without --software; native WebView adapters are not yet attached; no watcher was started".into());
    }
    config.browser_view_enabled = surface == "web" && !software;
    if !software && surface != "web" {
        #[cfg(feature = "desktop-window")]
        desktop::DesktopPresenter::ensure_supported(false)?;
    }
    config.page_render_mode = if software {
        PageRenderMode::Raster
    } else if surface == "web" {
        PageRenderMode::ExternalFrame
    } else {
        PageRenderMode::NativeGpu
    };
    // Validate assets and bind before launching any owned watch process.
    let mut web_surface = if surface != "desktop" {
        Some(WebSurface::bind(host, port)?)
    } else {
        None
    };
    if config.browser_view_enabled {
        if let Some(web) = web_surface.as_mut() {
            web.handle().configure_browser_view();
        }
    }
    if !software && renderer != "webview" {
        if let Some(web) = web_surface.as_mut() {
            let asset_path = renderer_assets.unwrap_or_else(|| {
                container_simulator::tool_distribution_root()
                    .join("artifacts/dual-renderer-dev-assets")
            });
            web.configure_canvaskit_assets(&asset_path)?;
        }
    }
    let mut dev = DevConfig::new(project, config);
    if let Some(path) = wv_bin {
        dev.wv_bin = path;
    }
    if let Some(path) = node_bin {
        dev.node_bin = path;
    }
    if let Some(path) = out_dir {
        dev.output_dir = path;
    }
    let (supervisor, first_event) = DevSupervisor::spawn(dev)?;
    // A terminated CLI process cannot run `Drop` handlers automatically. Use
    // a cooperative signal flag so the event loop returns normally and drops
    // the supervisor, which in turn terminates the long-running `wv` child.
    let shutdown = install_shutdown_handler()?;
    match surface.as_str() {
        "web" => {
            let web = web_surface
                .take()
                .expect("web surface prepared before watcher");
            let url = web.url();
            eprintln!("weapp-simulator: web surface {url}");
            if open {
                open_browser(&url);
            }
            run_web_dev(supervisor, web, first_event, shutdown, presentation)
        }
        "desktop" => {
            #[cfg(feature = "desktop-window")]
            {
                run_desktop_dev(
                    supervisor,
                    None,
                    first_event,
                    shutdown,
                    presentation,
                    software,
                )
            }
            #[cfg(not(feature = "desktop-window"))]
            {
                let _ = (supervisor, first_event);
                Err("desktop surface requires `--features desktop-window`".into())
            }
        }
        "both" => {
            let web = web_surface
                .take()
                .expect("web surface prepared before watcher");
            let url = web.url();
            eprintln!("weapp-simulator: web surface {url}");
            if open {
                open_browser(&url);
            }
            #[cfg(feature = "desktop-window")]
            {
                run_desktop_dev(
                    supervisor,
                    Some(web),
                    first_event,
                    shutdown,
                    presentation,
                    software,
                )
            }
            #[cfg(not(feature = "desktop-window"))]
            {
                let _ = (supervisor, first_event, web);
                Err("both surfaces require `--features desktop-window`".into())
            }
        }
        _ => unreachable!(),
    }
}

fn browser_startup_intent(
    config: &SimulatorConfig,
    profile: RendererProfile,
    render_scale: Option<RenderScale>,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if !matches!(profile, RendererProfile::Skia | RendererProfile::WebView) {
        return Err("ERR_UNSUPPORTED_CAPABILITY: Browser development requires an explicit webview or skia renderer; no watcher was started".into());
    }
    if !config.initial_data.is_object() {
        return Err("--data-json must be a JSON object; no watcher was started".into());
    }
    let viewport = config.viewport;
    if [viewport.width, viewport.height]
        .into_iter()
        .any(|size| !size.is_finite() || size <= 0.0 || size.fract() != 0.0 || size > 4096.0)
    {
        return Err("Browser logical viewport must have positive integer dimensions up to 4096; no watcher was started".into());
    }
    let mut intent = json!({
        "schemaVersion": 1,
        "execution": "worker",
        "engine": "quickjs",
        "viewport": { "width": viewport.width as u32, "height": viewport.height as u32 },
        "rendererPolicy": { "mode": "force", "profile": profile },
        "data": config.initial_data,
    });
    if let Some(scale) = render_scale {
        if profile == RendererProfile::WebView {
            return Err("ERR_UNSUPPORTED_CAPABILITY: DOM density belongs to the browser; no watcher was started".into());
        }
        let effective = scale.effective(1.0)?;
        container_render_skia::RenderTargetSize::for_viewport(viewport, effective)?;
        intent["renderScale"] = json!(scale);
    }
    if let Some(route) = &config.route {
        // CLI routes accept a single conventional leading slash. The shared
        // stage parser validates the canonical result before any side effects.
        intent["route"] = json!(route.strip_prefix('/').unwrap_or(route));
    }
    Ok(serde_json::to_vec(&intent)?)
}

fn install_shutdown_handler() -> Result<Arc<AtomicBool>, Box<dyn std::error::Error>> {
    let shutdown = Arc::new(AtomicBool::new(false));
    let flag = shutdown.clone();
    ctrlc::set_handler(move || {
        flag.store(true, Ordering::SeqCst);
    })?;
    Ok(shutdown)
}

fn parse_engine(value: &str) -> Result<EngineKind, Box<dyn std::error::Error>> {
    Ok(match value {
        "quickjs" | "quick-js" => EngineKind::Quickjs,
        "v8" => EngineKind::V8,
        other => return Err(format!("unknown engine {other}").into()),
    })
}

#[cfg(feature = "desktop-window")]
fn report_dev_event(event: DevEvent, supervisor: &mut DevSupervisor) -> bool {
    match event {
        DevEvent::BuildStarted => {
            eprintln!("weapp-simulator: watching weapp-vite project");
            false
        }
        DevEvent::BrowserRuntimePrepared { .. } => {
            eprintln!("weapp-simulator: verified static browser runtime; execution and presentation are not ready");
            false
        }
        DevEvent::PortableReady { revision, .. } => {
            eprintln!("weapp-simulator: ERR_UNSUPPORTED_CAPABILITY: portable generation {revision} requires a browser Worker coordinator; no local runtime was started");
            true
        }
        DevEvent::PackReady {
            revision,
            reload,
            report,
        } => {
            let kind = reload
                .map(|value| format!(" ({value:?})"))
                .unwrap_or_default();
            println!(
                "{}",
                serde_json::json!({"event":"reload", "revision":revision, "kind":kind, "report":report})
            );
            let batch = supervisor
                .simulator_mut()
                .map(|simulator| simulator.take_dev_errors())
                .unwrap_or_else(|| BridgeBatch::new(Vec::new()));
            let diagnostics = runtime_error_diagnostics(&batch);
            for (code, message) in &diagnostics {
                eprintln!("weapp-simulator: {code}: {message}");
            }
            !diagnostics.is_empty()
        }
        DevEvent::Diagnostic(diagnostic) => {
            eprintln!(
                "weapp-simulator: {}: {}",
                diagnostic.code, diagnostic.message
            );
            diagnostic.severity == "error"
        }
        DevEvent::RuntimeUpdated {
            revision, batch, ..
        } => {
            println!(
                "{}",
                json!({"event": "runtime", "revision": revision, "batch": batch})
            );
            let diagnostics = runtime_error_diagnostics(&batch);
            for (code, message) in &diagnostics {
                eprintln!("weapp-simulator: {code}: {message}");
            }
            !diagnostics.is_empty()
        }
        DevEvent::Exited(status) => {
            eprintln!("weapp-simulator: watch process exited with {status}");
            true
        }
    }
}

#[cfg(feature = "desktop-window")]
fn desktop_error_status(previous: bool, recovered: bool, has_errors: bool) -> bool {
    has_errors || (previous && !recovered)
}

#[cfg(feature = "desktop-window")]
fn publish_desktop_shutdown(web: &mut Option<WebSurface>, reason: &str) {
    let Some(surface) = web.as_mut() else {
        return;
    };
    surface
        .handle()
        .publish("shutdown", json!({"reason": reason}));
    // The winit callback is the last opportunity to flush the event before
    // the shared Web listener is dropped. Ignore a peer disconnect here: the
    // desktop surface is already terminating and its owner must still close
    // the listener and native window.
    let _ = surface.poll();
}

#[cfg(feature = "desktop-window")]
fn finish_desktop_shutdown(
    supervisor: &mut DevSupervisor,
    web: &mut Option<WebSurface>,
    reason: &str,
) {
    supervisor.shutdown();
    publish_desktop_shutdown(web, reason);
    drop(web.take());
}

fn run_web_dev(
    mut supervisor: DevSupervisor,
    mut surface: WebSurface,
    first_event: DevEvent,
    shutdown: Arc<AtomicBool>,
    mut presentation: PresentationSettings,
) -> Result<(), Box<dyn std::error::Error>> {
    let handle = surface.handle();
    handle.set_presentation(serde_json::to_value(&presentation)?);
    let mut cadence = FrameCadence::new(presentation.fps);
    let mut shutdown_reason = "error";
    // Keep all `?` exits inside this scope so cleanup order does not depend
    // on the reverse Drop order of function parameters.
    let result: Result<(), Box<dyn std::error::Error>> = (|| {
        publish_dev_event(&handle, &mut supervisor, first_event);
        loop {
            if shutdown.load(Ordering::SeqCst) {
                shutdown_reason = "signal";
                break;
            }
            surface.poll()?;
            apply_web_preview_requests(&mut supervisor, &handle);
            apply_web_presentation(&mut supervisor, &handle, &mut presentation);
            dispatch_web_requests(&mut supervisor, &handle);
            let redraw = cadence.due(std::time::Instant::now(), presentation.fps);
            if let Some(event) = supervisor.pump_runtime_with_render(now_ns(), redraw)? {
                publish_dev_event(&handle, &mut supervisor, event);
            }
            if let Some(event) = supervisor.poll()? {
                let exited = matches!(event, DevEvent::Exited(_));
                publish_dev_event(&handle, &mut supervisor, event);
                if exited {
                    shutdown_reason = "wv-exited";
                    break;
                }
            }
            surface.wait(Duration::from_millis(1))?;
        }
        Ok(())
    })();
    supervisor.shutdown();
    handle.publish("shutdown", json!({"reason": shutdown_reason}));
    // One nonblocking best-effort flush preserves the terminal SSE event for
    // writable clients; slow clients cannot delay the cleanup barrier.
    let shutdown_flush = surface.poll();
    drop(surface);
    result?;
    shutdown_flush?;
    Ok(())
}

/// Host a verified portable game pack without starting the source watcher.
/// Games have no page route or compiler process, so the owner lane drives the
/// simulator directly while retaining the same WebSurface transport used by
/// the project watcher.
fn run_game_web(
    pack: PathBuf,
    host: std::net::IpAddr,
    port: u16,
    open: bool,
    mut config: SimulatorConfig,
) -> Result<(), Box<dyn std::error::Error>> {
    config.page_render_mode = PageRenderMode::Raster;
    config.renderer_override = Some(RendererProfile::Skia);
    let viewport = config.viewport;
    if [viewport.width, viewport.height]
        .into_iter()
        .any(|size| !size.is_finite() || size.fract() != 0.0 || size <= 0.0 || size > 4096.0)
    {
        return Err("game Web viewport must have positive integer dimensions up to 4096".into());
    }
    let mut simulator = Simulator::from_pack_dir(pack, config)?;
    if !simulator.manifest().is_game() {
        return Err(
            "ERR_UNSUPPORTED_CAPABILITY: dev --pack currently accepts game manifests only".into(),
        );
    }
    let report = simulator.run()?;
    let mut surface = WebSurface::bind(host, port)?;
    let handle = surface.handle();
    let mut presentation = PresentationSettings {
        logical_width: viewport.width as u32,
        logical_height: viewport.height as u32,
        render_scale: RenderScale::Fixed(1.0),
        ..PresentationSettings::default()
    };
    presentation.validate()?;
    handle.set_presentation(serde_json::to_value(&presentation)?);
    publish_simulator_report_with_runtime(&handle, Some(&simulator), 0, &report, "ready");
    handle.publish("ready", json!({"revision": 0, "report": report}));
    let url = surface.url();
    eprintln!("weapp-simulator: game Web surface {url}");
    if open {
        open_browser(&url);
    }
    let shutdown = install_shutdown_handler()?;
    let mut cadence = FrameCadence::new(presentation.fps);
    let mut shutdown_reason = "error";
    let result: Result<(), Box<dyn std::error::Error>> = (|| {
        loop {
            if shutdown.load(Ordering::SeqCst) {
                shutdown_reason = "signal";
                break;
            }
            surface.poll()?;
            apply_game_web_presentation(&handle, &mut presentation);
            let mut handled_bridge = false;
            for request in handle.take_fenced_bridge_requests() {
                handled_bridge = true;
                let result =
                    dispatch_web_bridge(&request.body, &handle.presentation(), |envelope| {
                        handle
                            .validate_preview_envelope(&request, &envelope)
                            .and_then(|()| handle.validate_render_input(&envelope))?;
                        if simulator.manifest().is_game() && envelope.op == op::EVENT_BATCH {
                            dispatch_game_surface_batch(&mut simulator, envelope)
                                .map_err(|error| error.to_string())
                        } else {
                            simulator
                                .dispatch(envelope)
                                .map_err(|error| error.to_string())
                        }
                    });
                match result {
                    Ok(batch) => {
                        let diagnostics = runtime_error_diagnostics(&batch);
                        handle.publish(
                            "bridge",
                            serde_json::to_value(&batch)
                                .unwrap_or_else(|_| json!({"messages": []})),
                        );
                        for (code, message) in diagnostics {
                            publish_diagnostic(&handle, 0, "runtime", &code, message);
                        }
                    }
                    Err(error) => publish_diagnostic(&handle, 0, "bridge", "BRIDGE_FAILED", error),
                }
            }
            let redraw = cadence.due(std::time::Instant::now(), presentation.fps);
            let batch = simulator.pump_with_render(now_ns(), redraw)?;
            if !batch.messages.is_empty() {
                handle.publish(
                    "bridge",
                    serde_json::to_value(&batch).unwrap_or_else(|_| json!({"messages": []})),
                );
            }
            if handled_bridge {
                let report = simulator.report("ready");
                publish_simulator_report_with_runtime(
                    &handle,
                    Some(&simulator),
                    0,
                    &report,
                    "ready",
                );
            }
            if redraw {
                publish_game_frame(&handle, &simulator, &presentation);
            }
            if simulator.host().lifecycle_state().ok()
                == Some(container_core::LifecycleState::Destroyed)
            {
                shutdown_reason = "runtime-exited";
                break;
            }
            surface.wait(Duration::from_millis(1))?;
        }
        Ok(())
    })();
    handle.publish("shutdown", json!({"reason": shutdown_reason}));
    let flush = surface.poll();
    drop(surface);
    result?;
    flush?;
    Ok(())
}

fn publish_game_frame(
    handle: &container_simulator::web::WebSurfaceHandle,
    simulator: &Simulator,
    presentation: &PresentationSettings,
) {
    let Ok(snapshot) = simulator.host().canvas_snapshot("game") else {
        return;
    };
    if let Err(error) = handle.publish_frame(
        simulator.session_id(),
        presentation.generation,
        presentation.logical_width as f32,
        presentation.logical_height as f32,
        &snapshot,
    ) {
        publish_diagnostic(handle, 0, "presentation", "ERR_GAME_FRAME", error);
    }
}

fn apply_game_web_presentation(
    handle: &container_simulator::web::WebSurfaceHandle,
    settings: &mut PresentationSettings,
) {
    for mut value in handle.take_presentation_requests() {
        let request_id = value.get("requestId").cloned().unwrap_or(Value::Null);
        let result = (|| -> Result<PresentationSettings, String> {
            handle.validate_presentation_owner(&value)?;
            if let Some(object) = value.as_object_mut() {
                object.remove("preview");
            }
            let request: PresentationRequest =
                serde_json::from_value(value).map_err(|error| error.to_string())?;
            let candidate = settings.candidate(&request)?;
            if candidate.logical_width != settings.logical_width
                || candidate.logical_height != settings.logical_height
                || candidate.effective_scale != settings.effective_scale
            {
                return Err(
                    "ERR_PRESENTATION_CONFIG: game Canvas viewport is fixed by the pack".into(),
                );
            }
            Ok(candidate)
        })();
        match result {
            Ok(candidate) => {
                *settings = candidate;
                let committed = serde_json::to_value(&*settings).unwrap_or_else(|_| json!({}));
                handle.set_presentation(committed.clone());
                handle.publish(
                    "presentation",
                    json!({"requestId":request_id,"ok":true,"presentation":committed}),
                );
            }
            Err(error) => {
                handle.publish(
                    "presentation",
                    json!({"requestId":request_id,"ok":false,"presentation":settings,"error":{"code":"ERR_PRESENTATION_CONFIG","message":error}}),
                );
            }
        }
    }
}

/// Preview leases are host state, but retiring their contacts and presentation
/// authority must happen on the same owner thread as every runtime operation.
fn apply_web_preview_requests(
    supervisor: &mut DevSupervisor,
    handle: &container_simulator::web::WebSurfaceHandle,
) {
    for request in handle.take_preview_requests() {
        let result = (|| -> Result<(), String> {
            let transfer = handle.preview_transfer_required(&request)?;
            if transfer {
                if let Some(simulator) = supervisor.simulator_mut() {
                    let batch = simulator
                        .retire_browser_preview("preview-owner-changed")
                        .map_err(|error| error.to_string())?;
                    if !batch.messages.is_empty() {
                        handle
                            .publish("bridge", serde_json::to_value(&batch).expect("bridge JSON"));
                    }
                    for (code, message) in runtime_error_diagnostics(&batch) {
                        publish_diagnostic(
                            handle,
                            supervisor.revision(),
                            "preview",
                            &code,
                            message,
                        );
                    }
                }
            }
            handle.commit_preview_request(&request, transfer)?;
            publish_simulator_state(handle, supervisor, "ready");
            Ok(())
        })();
        if let Err(error) = result {
            handle.reject_preview_request(&request, &error);
        }
    }
}

fn apply_web_presented(
    supervisor: &mut DevSupervisor,
    handle: &container_simulator::web::WebSurfaceHandle,
) {
    for receipt in handle.take_render_presented() {
        let result = (|| -> Result<BridgeBatch, String> {
            let simulator = supervisor.simulator_mut().ok_or("runtime not ready")?;
            if receipt["sessionId"].as_str() != Some(simulator.session_id()) {
                return Err("ERR_CANCELLED: stale presentation session".into());
            }
            let revision = receipt["renderRevision"]
                .as_u64()
                .ok_or("missing renderRevision")?;
            if revision != simulator.host().render_revision() {
                return Err("ERR_CANCELLED: stale presentation revision".into());
            }
            let batch = simulator
                .acknowledge_presentation(revision)
                .map_err(|error| error.to_string())?;
            handle.confirm_render_presented(&receipt)?;
            Ok(batch)
        })();
        match result {
            Ok(batch) => {
                handle.publish("presented", receipt);
                publish_simulator_state(handle, supervisor, "ready");
                for (code, message) in runtime_error_diagnostics(&batch) {
                    publish_diagnostic(
                        handle,
                        supervisor.revision(),
                        "presentation",
                        &code,
                        message,
                    );
                }
                if !batch.messages.is_empty() {
                    handle.publish("bridge", serde_json::to_value(batch).expect("bridge JSON"));
                }
            }
            Err(error) => {
                handle.publish(
                    "presentation-rejected",
                    json!({"receipt":receipt,"error":error}),
                );
            }
        }
    }
}

fn dispatch_web_requests(
    supervisor: &mut DevSupervisor,
    handle: &container_simulator::web::WebSurfaceHandle,
) -> bool {
    apply_web_presented(supervisor, handle);
    let mut has_errors = false;
    let requests = handle.take_fenced_bridge_requests();
    let handled_requests = !requests.is_empty();
    for request in requests {
        let mut diagnostics = Vec::new();
        let result = dispatch_web_bridge(&request.body, &handle.presentation(), |envelope| {
            // Return correlated final errors: a queued HTTP receipt must not
            // leave the browser waiting until its timeout on a stale lease.
            if let Err(error) = handle
                .validate_preview_envelope(&request, &envelope)
                .and_then(|()| handle.validate_render_input(&envelope))
            {
                return Ok(rejected_web_envelope(envelope, &error));
            }
            let simulator = supervisor
                .simulator_mut()
                .ok_or_else(|| "simulator is not ready".to_owned())?;
            let abort_key = (envelope.op == op::VIEW_ABORT)
                .then(|| serde_json::from_value::<PresentationKey>(envelope.payload.clone()).ok())
                .flatten();
            let result = if simulator.manifest().is_game() && envelope.op == op::EVENT_BATCH {
                dispatch_game_surface_batch(simulator, envelope)
            } else {
                simulator.dispatch(envelope)
            };
            let mut batch = match result {
                Ok(batch) => batch,
                Err(error) => {
                    synchronize_browser_retained_state(handle, simulator);
                    return Err(error.to_string());
                }
            };
            synchronize_browser_publication(handle, simulator, &mut batch, abort_key.as_ref());
            diagnostics.extend(runtime_error_diagnostics(&batch));
            Ok(batch)
        });
        match result {
            Ok(batch) => {
                let payload =
                    serde_json::to_value(&batch).unwrap_or_else(|_| json!({"messages": []}));
                handle.publish("bridge", payload);
                for (code, message) in diagnostics {
                    has_errors = true;
                    publish_diagnostic(handle, supervisor.revision(), "runtime", &code, message);
                }
            }
            Err(error) => {
                has_errors = true;
                publish_diagnostic(
                    handle,
                    supervisor.revision(),
                    "bridge",
                    "BRIDGE_FAILED",
                    error,
                );
            }
        }
    }
    // Responses preserve every operation's semantics. Presentation is a
    // latest-value stream: encode only the final accepted pixels of this
    // runtime turn, rather than copying intermediate frames for each input.
    if handled_requests {
        publish_simulator_state(handle, supervisor, "ready");
    }
    has_errors
}

fn dispatch_game_surface_batch(
    simulator: &mut Simulator,
    envelope: BridgeEnvelope,
) -> Result<BridgeBatch, container_simulator::SimulatorError> {
    let events = envelope
        .payload
        .get("events")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            container_simulator::SimulatorError::Config(
                "game surface event.batch requires an events array".into(),
            )
        })?;
    let mut event_results = Vec::new();
    let mut saw_touch_end = false;
    for (index, event) in events.iter().enumerate() {
        let Some(event_type) = event.get("type").and_then(Value::as_str) else {
            continue;
        };
        if event_type == "tap" && saw_touch_end {
            continue;
        }
        let mut mapped_types = match event_type {
            "tap" => vec!["touchstart", "touchend"],
            "pointerdown" => vec!["touchstart"],
            "pointermove" => vec!["touchmove"],
            "pointerup" => vec!["touchend"],
            "pointercancel" => vec!["touchcancel"],
            _ if event_type.starts_with("touch") => vec![event_type],
            _ => continue,
        };
        for (phase, mapped_type) in mapped_types.drain(..).enumerate() {
            if mapped_type == "touchend" {
                saw_touch_end = true;
            }
            let point = event
                .get("changedTouches")
                .and_then(Value::as_array)
                .and_then(|points| points.first())
                .cloned()
                .unwrap_or_else(|| {
                    json!({
                        "identifier": 0,
                        "x": event.get("x").and_then(Value::as_f64).unwrap_or(0.0),
                        "y": event.get("y").and_then(Value::as_f64).unwrap_or(0.0),
                        "pageX": event.get("x").and_then(Value::as_f64).unwrap_or(0.0),
                        "pageY": event.get("y").and_then(Value::as_f64).unwrap_or(0.0)
                    })
                });
            let request_id = format!("{}-game-{index}-{phase}", envelope.request_id);
            let request = BridgeEnvelope::request(
                envelope.session_id.clone(),
                request_id,
                op::GAME_EVENT,
                json!({
                    "type": mapped_type,
                    "touches": if mapped_type == "touchend" || mapped_type == "touchcancel" {
                        json!([])
                    } else {
                        json!([point.clone()])
                    },
                    "changedTouches": [point],
                }),
            );
            let batch = simulator.dispatch(request)?;
            event_results.extend(
                batch
                    .messages
                    .into_iter()
                    .filter(|message| message.kind == EnvelopeKind::Response)
                    .map(|message| message.payload),
            );
        }
    }
    let mut response = envelope;
    response.kind = EnvelopeKind::Response;
    response.payload = json!({"ok":true,"events":event_results});
    Ok(BridgeBatch::new(vec![response]))
}

fn rejected_web_envelope(mut envelope: BridgeEnvelope, error: &str) -> BridgeBatch {
    envelope.kind = EnvelopeKind::Response;
    let code = error
        .split(':')
        .next()
        .filter(|code| code.starts_with("ERR_"))
        .unwrap_or("ERR_RENDER");
    envelope.payload = json!({"ok":false,"error":{"code":code,"message":error}});
    BridgeBatch::new(vec![envelope])
}

/// Publish bytes before exposing a preparation response. A document only grants
/// access to its declared encoded resources, never arbitrary pack blobs.
fn synchronize_browser_publication(
    handle: &container_simulator::web::WebSurfaceHandle,
    simulator: &mut Simulator,
    batch: &mut BridgeBatch,
    abort_key: Option<&PresentationKey>,
) {
    let mut cleanup_messages = Vec::new();
    for message in &mut batch.messages {
        if message.kind != EnvelopeKind::Response || message.payload["ok"] != true {
            continue;
        }
        let result = (|| -> Result<(), String> {
            match message.op.as_str() {
                op::VIEW_PREPARE => {
                    let submission = message.payload["submission"].clone();
                    let key: PresentationKey = serde_json::from_value(submission["key"].clone())
                        .map_err(|error| error.to_string())?;
                    handle.publish_view_submission(submission, |hash| {
                        simulator
                            .host()
                            .browser_view_resource(&key, hash)
                            .map_err(|error| error.to_string())
                    })
                }
                op::VIEW_PRESENTED => {
                    let key: PresentationKey =
                        serde_json::from_value(message.payload["key"].clone())
                            .map_err(|error| error.to_string())?;
                    handle.confirm_view_presented(&key, message.payload["inputEnabled"] == true)
                }
                op::VIEW_ABORT => {
                    if let Some(key) = abort_key {
                        handle.abort_view_submission(key);
                    }
                    Ok(())
                }
                _ => Ok(()),
            }
        })();
        if let Err(error) = result {
            let cleanup = if message.op == op::VIEW_PREPARE {
                let key = message.payload["submission"]["key"].clone();
                if let Ok(parsed) = serde_json::from_value::<PresentationKey>(key.clone()) {
                    handle.abort_view_submission(&parsed);
                }
                simulator.dispatch(BridgeEnvelope::request(
                    simulator.session_id(),
                    format!("{}-resource-abort", message.request_id),
                    op::VIEW_ABORT,
                    key,
                ))
            } else {
                simulator.retire_browser_preview("host-publication-failed")
            };
            match cleanup {
                Ok(cleanup) => cleanup_messages.extend(cleanup.messages),
                Err(cleanup) => cleanup_messages.push(BridgeEnvelope::event(
                    simulator.session_id(), op::ERROR,
                    json!({"code":"ERR_RENDER","message":format!("publication cleanup failed: {cleanup}")}),
                )),
            }
            message.payload = json!({"ok":false,"error":{"code":"ERR_RENDER","message":error}});
        }
    }
    batch.messages.extend(cleanup_messages);
    synchronize_browser_retained_state(handle, simulator);
}

fn synchronize_browser_retained_state(
    handle: &container_simulator::web::WebSurfaceHandle,
    simulator: &Simulator,
) {
    handle.retain_browser_pending(|key| {
        simulator
            .host()
            .is_browser_view_pending(key)
            .unwrap_or(false)
    });
    handle.set_browser_input_enabled(
        simulator
            .host()
            .is_browser_view_presented()
            .unwrap_or(false),
    );
}

// The Web boundary accepts both the individual envelope and BridgeBatch wire
// forms. Decode the entire input before dispatching so a malformed batch
// cannot partially mutate the runtime. Validate each input at this boundary;
// headless dispatch intentionally does not depend on browser presentation.
fn dispatch_web_bridge(
    input: &[u8],
    presentation: &serde_json::Value,
    mut dispatch: impl FnMut(BridgeEnvelope) -> Result<BridgeBatch, String>,
) -> Result<BridgeBatch, String> {
    let value: serde_json::Value =
        serde_json::from_slice(input).map_err(|error| error.to_string())?;
    let requests = if value.get("messages").is_some() {
        serde_json::from_value::<BridgeBatch>(value)
            .map_err(|error| error.to_string())?
            .messages
    } else {
        vec![serde_json::from_value::<BridgeEnvelope>(value).map_err(|error| error.to_string())?]
    };
    let mut messages = Vec::new();
    for mut request in requests {
        let stale_input = request.op == op::EVENT_BATCH
            && request.payload.get("logicalViewport").is_some_and(|size| {
                size["width"] != presentation["logicalWidth"]
                    || size["height"] != presentation["logicalHeight"]
            });
        if stale_input {
            request.kind = EnvelopeKind::Response;
            request.payload = json!({"ok":false,"error":{
                "code":"ERR_CANCELLED",
                "message":"input belongs to a previous logical viewport"
            }});
            messages.push(request);
        } else {
            messages.extend(dispatch(request)?.messages);
        }
    }
    Ok(BridgeBatch::new(messages))
}

fn apply_web_presentation(
    supervisor: &mut DevSupervisor,
    handle: &container_simulator::web::WebSurfaceHandle,
    settings: &mut PresentationSettings,
) {
    for mut value in handle.take_presentation_requests() {
        let request_id = value
            .get("requestId")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let result = (|| -> Result<PresentationSettings, String> {
            let control = handle.capture_presentation_control(&value)?;
            let accepted_settings = serde_json::to_value(&*settings).map_err(|e| e.to_string())?;
            if handle.presentation() != accepted_settings {
                return Err("ERR_PRESENTATION_REVISION: owner settings were superseded".into());
            }
            if let Some(object) = value.as_object_mut() {
                object.remove("preview");
            }
            let request: PresentationRequest =
                serde_json::from_value(value).map_err(|e| e.to_string())?;
            let candidate = settings.candidate(&request)?;
            let viewport = container_render_skia::Rect {
                x: 0.0,
                y: 0.0,
                width: candidate.logical_width as f32,
                height: candidate.logical_height as f32,
            };
            let simulator = supervisor
                .simulator_mut()
                .ok_or("ERR_PRESENTATION_NOT_READY: simulator is not ready")?;
            let batch = apply_web_presentation_candidate_with_control(
                handle,
                simulator,
                &candidate,
                candidate.generation != settings.generation,
                &control,
                reserve_web_presentation,
            )?;
            let errors = runtime_error_diagnostics(&batch);
            for (code, message) in errors {
                publish_diagnostic(handle, supervisor.revision(), "runtime", &code, message);
            }
            supervisor.set_presentation_config(viewport, candidate.effective_scale);
            Ok(candidate)
        })();
        match result {
            Ok(candidate) => {
                *settings = candidate;
                if let Err(error) = settings.save(supervisor.project()) {
                    publish_diagnostic(
                        handle,
                        supervisor.revision(),
                        "presentation",
                        "ERR_PRESENTATION_PERSIST",
                        error.to_string(),
                    );
                }
                // Skia joint publication already installed matching settings
                // and frame. DOM remains a separate asynchronous transaction.
                let committed = serde_json::to_value(&*settings).expect("presentation is JSON");
                if handle.presentation() != committed {
                    handle.set_presentation(committed);
                }
                handle.publish(
                    "presentation",
                    json!({"requestId":request_id,"ok":true,"presentation":settings}),
                );
                publish_simulator_state(handle, supervisor, "ready");
            }
            Err(error) => {
                handle.publish("presentation",json!({"requestId":request_id,"ok":false,"presentation":settings,"error":{"code":"ERR_PRESENTATION_CONFIG","message":error}}));
                // Failed preparation preserves accepted pixels and any real hook effects.
                publish_simulator_state(handle, supervisor, "ready");
            }
        }
    }
}

fn reserve_web_presentation<'a>(
    handle: &'a container_simulator::web::WebSurfaceHandle,
    session_id: &str,
    candidate: &PresentationSettings,
) -> Result<container_simulator::web::WebFrameReservation<'a>, String> {
    handle.reserve_frame(
        session_id,
        candidate.generation,
        candidate.logical_width as f32,
        candidate.logical_height as f32,
        (f64::from(candidate.logical_width) * candidate.effective_scale).ceil() as u32,
        (f64::from(candidate.logical_height) * candidate.effective_scale).ceil() as u32,
    )
}

/// Keep recoverable Web resource failures on the safe side of application
/// resize callbacks. The injectable reservation operation also lets the main
/// runtime boundary exercise allocation rejection deterministically.
#[cfg(test)]
fn apply_web_presentation_candidate<'a>(
    handle: &'a container_simulator::web::WebSurfaceHandle,
    simulator: &mut Simulator,
    candidate: &PresentationSettings,
    frame_changed: bool,
    reserve: impl FnOnce(
        &'a container_simulator::web::WebSurfaceHandle,
        &str,
        &PresentationSettings,
    ) -> Result<container_simulator::web::WebFrameReservation<'a>, String>,
) -> Result<BridgeBatch, String> {
    let control = handle.capture_presentation_control(&json!({}))?;
    apply_web_presentation_candidate_with_control(
        handle,
        simulator,
        candidate,
        frame_changed,
        &control,
        reserve,
    )
}

fn apply_web_presentation_candidate_with_control<'a>(
    handle: &'a container_simulator::web::WebSurfaceHandle,
    simulator: &mut Simulator,
    candidate: &PresentationSettings,
    frame_changed: bool,
    control: &container_simulator::web::PresentationControlFence,
    reserve: impl FnOnce(
        &'a container_simulator::web::WebSurfaceHandle,
        &str,
        &PresentationSettings,
    ) -> Result<container_simulator::web::WebFrameReservation<'a>, String>,
) -> Result<BridgeBatch, String> {
    if simulator.current_renderer_profile() == RendererProfile::WebView {
        candidate.validate()?;
        return simulator
            .apply_presentation(
                container_render_skia::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: candidate.logical_width as f32,
                    height: candidate.logical_height as f32,
                },
                candidate.effective_scale,
            )
            .map_err(|error| error.to_string());
    }
    if simulator.viewport().width == candidate.logical_width as f32
        && simulator.viewport().height == candidate.logical_height as f32
    {
        return simulator.apply_web_density(handle, candidate, frame_changed);
    }
    candidate.validate()?;
    let mode = simulator
        .host()
        .session()
        .ok_or("ERR_ENGINE: runtime session is not loaded")?
        .page_render_mode();
    // Existing fault injection stays at preflight; neither export/GPU nor the
    // final acceptance receives an arbitrary caller-supplied callback.
    let reservation = if mode == PageRenderMode::Raster && simulator.has_current_skia_scene() {
        Some(reserve(handle, simulator.session_id(), candidate)?)
    } else {
        None
    };
    simulator.apply_web_logical_resize(handle, candidate, control, reservation)
}

/// Extract structured runtime failures from a successful bridge dispatch.
///
/// The runtime represents operation failures as `ok: false` response
/// envelopes so the transport itself remains healthy.  Development surfaces
/// still need those failures in the same diagnostic stream as build/reload
/// errors; otherwise capability and permission errors are only visible in the
/// raw bridge panel and never reach the overlay or `/api/state`.
fn runtime_error_diagnostics(batch: &BridgeBatch) -> Vec<(String, String)> {
    batch
        .messages
        .iter()
        .flat_map(|message| {
            let mut errors = Vec::new();
            if message
                .payload
                .get("ok")
                .and_then(serde_json::Value::as_bool)
                == Some(false)
            {
                errors.extend(message.payload.get("error"));
            }
            // Timer callbacks and other asynchronous JS failures are emitted
            // as error events after the batched engine effects are drained.
            if message.op == container_bridge::op::ERROR {
                if let Some(values) = message
                    .payload
                    .get("errors")
                    .and_then(serde_json::Value::as_array)
                {
                    errors.extend(values);
                }
            }
            errors
        })
        .map(|error| {
            let code = error
                .get("code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("ERR_RUNTIME")
                .to_owned();
            let message = error
                .get("message")
                .or_else(|| error.get("errMsg"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| {
                    error
                        .get("code")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("runtime bridge request failed")
                })
                .to_owned();
            (code, message)
        })
        .collect()
}

/// Dispatch one host pointer event through the live simulator session.  The
/// runtime resolves `x`/`y` against the committed render tree and fills the
/// target/path/dataset fields before invoking the page handlers, so desktop
/// input follows the same hit-test path as Web input.
#[cfg(feature = "desktop-window")]
struct DesktopPointerEvent<'a> {
    event_type: &'a str,
    x: f32,
    y: f32,
    button: Option<u8>,
    buttons: u16,
    modifiers: winit::keyboard::ModifiersState,
}

#[cfg(feature = "desktop-window")]
fn dispatch_pointer_event(
    supervisor: &mut DevSupervisor,
    request_id: &mut u64,
    pointer: DesktopPointerEvent<'_>,
    scale: (f64, f64),
) -> Result<BridgeBatch, String> {
    dispatch_input_event(
        supervisor,
        request_id,
        json!({
            "type": pointer.event_type,
            "x": pointer.x,
            "y": pointer.y,
            "detail": {"x": pointer.x, "y": pointer.y},
            "button": pointer.button,
            "buttons": pointer.buttons,
            "modifiers": modifier_value(pointer.modifiers),
            "bubbles": true
        }),
        scale,
    )
}

#[cfg(feature = "desktop-window")]
fn dispatch_input_event(
    supervisor: &mut DevSupervisor,
    request_id: &mut u64,
    mut event: serde_json::Value,
    scale: (f64, f64),
) -> Result<BridgeBatch, String> {
    let simulator = supervisor
        .simulator_mut()
        .ok_or_else(|| "simulator is not ready".to_owned())?;
    desktop_event_to_logical(&mut event, scale)?;
    // Keyboard events do not have pointer coordinates from which the runtime
    // can infer a target. Route them to the committed root so they still use
    // the same capture/target/bubble event contract as Web input. Hosts can
    // add focus tracking later by supplying an explicit target/path here.
    let event_type = event.get("type").and_then(serde_json::Value::as_str);
    if matches!(event_type, Some("keydown" | "keyup")) {
        let has_target = event
            .get("target")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|target| !target.is_empty());
        if !has_target {
            let root_id = simulator
                .host()
                .render_root_id()
                .map_err(|error| error.to_string())?;
            let object = event
                .as_object_mut()
                .ok_or_else(|| "desktop input event must be an object".to_owned())?;
            object.insert("target".into(), serde_json::Value::String(root_id.clone()));
            object.insert(
                "path".into(),
                serde_json::Value::Array(vec![serde_json::Value::String(root_id)]),
            );
            object.entry("detail").or_insert_with(|| json!({}));
        }
    }
    *request_id = request_id.saturating_add(1);
    let envelope = BridgeEnvelope::request(
        simulator.session_id(),
        format!("desktop-event-{request_id}"),
        op::EVENT_BATCH,
        json!({"events": [event]}),
    );
    simulator
        .dispatch(envelope)
        .map_err(|error| error.to_string())
}

/// The desktop surface owns physical pixels; runtime hit testing and wheel
/// geometry use logical pixels. Line/page wheel units remain unit counts.
#[cfg(any(feature = "desktop-window", test))]
fn desktop_event_to_logical(
    event: &mut serde_json::Value,
    scale: (f64, f64),
) -> Result<(), String> {
    if !scale.0.is_finite() || scale.0 <= 0.0 || !scale.1.is_finite() || scale.1 <= 0.0 {
        return Err("desktop input render scale must be finite and positive".into());
    }
    let pixel_wheel = event.get("type").and_then(serde_json::Value::as_str) == Some("wheel")
        && event
            .get("deltaMode")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
            == 0;
    let divide = |object: &mut serde_json::Value, key: &str| {
        if let Some(value) = object.get_mut(key) {
            if let Some(number) = value.as_f64() {
                let axis = if matches!(key, "x" | "deltaX") {
                    scale.0
                } else {
                    scale.1
                };
                *value = json!(number / axis);
            }
        }
    };
    for key in ["x", "y"] {
        divide(event, key);
    }
    if let Some(detail) = event.get_mut("detail") {
        for key in ["x", "y"] {
            divide(detail, key);
        }
    }
    if pixel_wheel {
        for key in ["deltaX", "deltaY"] {
            divide(event, key);
        }
    }
    Ok(())
}

#[cfg(feature = "desktop-window")]
fn publish_desktop_batch(
    web_handle: &Option<container_simulator::web::WebSurfaceHandle>,
    revision: u64,
    batch: BridgeBatch,
) -> bool {
    let diagnostics = runtime_error_diagnostics(&batch);
    let has_errors = !diagnostics.is_empty();
    if let Some(handle) = web_handle {
        handle.publish(
            "bridge",
            serde_json::to_value(&batch).unwrap_or_else(|_| json!({"messages": []})),
        );
        for (code, message) in &diagnostics {
            publish_diagnostic(handle, revision, "runtime", code, message);
        }
    } else {
        println!("{}", json!({"event": "input", "batch": batch}));
    }
    for (code, message) in diagnostics {
        eprintln!("weapp-simulator: {code}: {message}");
    }
    has_errors
}

#[cfg(feature = "desktop-window")]
fn mouse_button_index(button: winit::event::MouseButton) -> u8 {
    match button {
        winit::event::MouseButton::Left => 0,
        winit::event::MouseButton::Middle => 1,
        winit::event::MouseButton::Right => 2,
        winit::event::MouseButton::Back => 3,
        winit::event::MouseButton::Forward => 4,
        winit::event::MouseButton::Other(value) => value.min(u16::from(u8::MAX)) as u8,
    }
}

#[cfg(feature = "desktop-window")]
fn modifier_value(modifiers: winit::keyboard::ModifiersState) -> serde_json::Value {
    json!({
        "shift": modifiers.shift_key(),
        "ctrl": modifiers.control_key(),
        "alt": modifiers.alt_key(),
        "meta": modifiers.super_key(),
    })
}

#[cfg(feature = "desktop-window")]
fn physical_key_name(key: winit::keyboard::PhysicalKey) -> String {
    format!("{key:?}")
}

#[cfg(feature = "desktop-window")]
fn logical_key_name(key: &winit::keyboard::Key) -> String {
    use winit::keyboard::Key;
    match key {
        Key::Character(value) => value.to_string(),
        Key::Named(value) => format!("{value:?}"),
        Key::Unidentified(value) => format!("{value:?}"),
        Key::Dead(value) => value
            .map(|character| character.to_string())
            .unwrap_or_else(|| "Dead".to_owned()),
    }
}

#[cfg(feature = "desktop-window")]
fn touch_phase_name(phase: winit::event::TouchPhase) -> &'static str {
    match phase {
        winit::event::TouchPhase::Started => "started",
        winit::event::TouchPhase::Moved => "moved",
        winit::event::TouchPhase::Ended => "ended",
        winit::event::TouchPhase::Cancelled => "cancelled",
    }
}

fn publish_dev_event(
    handle: &container_simulator::web::WebSurfaceHandle,
    supervisor: &mut DevSupervisor,
    event: DevEvent,
) -> bool {
    match event {
        DevEvent::BuildStarted => {
            handle.clear_diagnostics();
            let engine = match supervisor.engine() {
                EngineKind::Quickjs => "quickjs",
                EngineKind::V8 => "v8",
            };
            let state = json!({
                "schemaVersion": 1,
                "revision": 0,
                "status": "starting",
                "engine": engine,
            });
            handle.set_state_json(state.clone());
            handle.publish("state", handle.state());
            false
        }
        DevEvent::BrowserRuntimePrepared { .. } => {
            eprintln!("weapp-simulator: verified static browser runtime; execution and presentation are not ready");
            false
        }
        DevEvent::PortableReady { revision, .. } => {
            publish_diagnostic(
                handle,
                revision,
                "pack",
                "ERR_UNSUPPORTED_CAPABILITY",
                "portable generation requires a browser Worker coordinator; no local runtime was started",
            );
            true
        }
        DevEvent::PackReady {
            revision,
            reload,
            report,
        } => {
            handle.clear_diagnostics();
            publish_simulator_report(handle, supervisor, revision, &report, "ready");
            handle.publish("ready", json!({"revision": revision, "report": report}));
            handle.publish(
                "reload",
                json!({"revision": revision, "kind": reload.map(|kind| format!("{kind:?}")), "report": report}),
            );
            // Emit route fallback after the successful reload so the warning
            // remains visible while stale build errors are already cleared.
            if let Some(diagnostic) = supervisor.take_route_warning() {
                publish_web_diagnostic(handle, diagnostic, false);
            }
            let batch = supervisor
                .simulator_mut()
                .map(|simulator| simulator.take_dev_errors())
                .unwrap_or_else(|| BridgeBatch::new(Vec::new()));
            let diagnostics = runtime_error_diagnostics(&batch);
            for (code, message) in &diagnostics {
                publish_diagnostic(handle, revision, "runtime", code, message);
            }
            !diagnostics.is_empty()
        }
        DevEvent::Diagnostic(diagnostic) => {
            let has_errors = diagnostic.severity == "error";
            publish_web_diagnostic(handle, diagnostic, true);
            has_errors
        }
        DevEvent::RuntimeUpdated {
            revision,
            batch,
            report,
        } => {
            handle.publish(
                "bridge",
                serde_json::to_value(&batch).unwrap_or_else(|_| json!({"messages": []})),
            );
            publish_simulator_report(handle, supervisor, revision, &report, "ready");
            let diagnostics = runtime_error_diagnostics(&batch);
            for (code, message) in &diagnostics {
                publish_diagnostic(handle, revision, "runtime", code, message);
            }
            !diagnostics.is_empty()
        }
        DevEvent::Exited(status) => {
            handle.publish(
                "error",
                json!({"code":"BUILD_EXITED","message":status.to_string()}),
            );
            // Publish the terminal state as an SSE event as well as storing it
            // for /api/state. Otherwise a connected browser keeps rendering
            // the last `ready` header forever when the watch process exits.
            let state = json!({
                "schemaVersion": 1,
                "revision": supervisor.revision(),
                "status": "stopped",
            });
            handle.set_state_json(state.clone());
            handle.publish("state", handle.state());
            true
        }
    }
}

fn publish_web_diagnostic(
    handle: &container_simulator::web::WebSurfaceHandle,
    diagnostic: container_simulator::dev::DevDiagnostic,
    publish_error: bool,
) {
    let message = diagnostic.message.clone();
    let code = diagnostic.code.clone();
    handle.publish_diagnostic(WebDiagnostic {
        schema_version: diagnostic.schema_version,
        revision: diagnostic.revision,
        phase: diagnostic.phase,
        severity: diagnostic.severity,
        code: code.clone(),
        file: diagnostic.file,
        message: message.clone(),
        stack: diagnostic.stack,
        timestamp: diagnostic.timestamp_ms.to_string(),
    });
    if publish_error {
        handle.publish("error", json!({"code": code, "message": message}));
    }
}

fn publish_simulator_state(
    handle: &container_simulator::web::WebSurfaceHandle,
    supervisor: &DevSupervisor,
    status: &str,
) {
    if let Some(simulator) = supervisor.simulator() {
        let report = simulator.report(status);
        publish_simulator_report(handle, supervisor, supervisor.revision(), &report, status);
    }
}

fn publish_simulator_report(
    handle: &container_simulator::web::WebSurfaceHandle,
    supervisor: &DevSupervisor,
    revision: u64,
    report: &container_simulator::SimulatorReport,
    status: &str,
) {
    publish_simulator_report_with_runtime(handle, supervisor.simulator(), revision, report, status);
}

fn publish_simulator_report_with_runtime(
    handle: &container_simulator::web::WebSurfaceHandle,
    simulator: Option<&Simulator>,
    revision: u64,
    report: &container_simulator::SimulatorReport,
    status: &str,
) {
    let mut state = serde_json::to_value(report).unwrap_or_else(|_| json!({}));
    if let Some(object) = state.as_object_mut() {
        object.insert("revision".into(), json!(revision));
        object.insert("status".into(), json!(status));
        object.insert(
            "gameSurface".into(),
            json!(simulator.is_some_and(|simulator| simulator.manifest().is_game())),
        );
        // Page instances, including repeated visits to one route, own input
        // gestures. Read current runtime authority rather than the retained
        // render document, which may still belong to a previous page.
        let page_id = simulator
            .and_then(|simulator| simulator.host().session())
            .and_then(|session| session.app_service().pages().current())
            .map(|page| page.id.0.to_string());
        object.insert("currentPageId".into(), json!(page_id));
    }
    if let Some(simulator) = simulator {
        let publication = handle
            .set_renderer_profile(simulator.current_renderer_profile())
            .and_then(|()| {
                if let Some(request) = simulator.browser_render_request() {
                    handle.set_browser_view_request(simulator.session_id(), request)
                } else {
                    Ok(())
                }
            });
        if let Err(error) = publication {
            publish_diagnostic(handle, revision, "presentation", "ERR_RENDER", error);
        }
        synchronize_browser_retained_state(handle, simulator);
    }
    handle.set_state_json(state.clone());
    handle.publish("state", handle.state());
    if let Some(simulator) = simulator {
        if simulator.current_renderer_profile() == RendererProfile::WebView {
            // Browser layout and presentation are acknowledged by view.*.
            // No Skia frame or CPU page snapshot exists on this path.
            return;
        }
        if simulator.manifest().is_game() {
            if let Ok(snapshot) = simulator.host().canvas_snapshot("game") {
                let presentation = handle.presentation();
                let generation = presentation["generation"].as_u64().unwrap_or(1);
                let logical_width = presentation["logicalWidth"]
                    .as_f64()
                    .unwrap_or(snapshot.width as f64) as f32;
                let logical_height = presentation["logicalHeight"]
                    .as_f64()
                    .unwrap_or(snapshot.height as f64) as f32;
                if let Err(error) = handle.publish_frame_with_revision(
                    simulator.session_id(),
                    generation,
                    logical_width,
                    logical_height,
                    &snapshot,
                    snapshot.frame_id,
                ) {
                    publish_diagnostic(handle, revision, "presentation", "ERR_GAME_FRAME", error);
                } else {
                    handle.publish("state", handle.state());
                }
            }
            return;
        }
        if !simulator.has_current_skia_scene() {
            // State/configuration notifications can precede the visible page's
            // next render in every Skia mode. Retain diagnostic pixels without
            // publishing them as that page under a new transport identity.
            return;
        }
        if let Some(session) = simulator
            .host()
            .session()
            .filter(|s| s.page_render_mode() != PageRenderMode::Raster)
        {
            if let Some(frame) = session
                .accepted_page_observation()
                .map(|observation| observation.frame)
            {
                let generation = handle.presentation()["generation"].as_u64().unwrap_or(1);
                if let Err(error) = handle.publish_render_frame(
                    simulator.session_id(),
                    generation,
                    frame,
                    simulator.host().render_revision(),
                    simulator.host().render_duration_ms().unwrap_or(0.0),
                ) {
                    publish_diagnostic(handle, revision, "presentation", "ERR_RENDER_FRAME", error);
                }
            }
            return;
        }
        if let Ok(snapshot) = simulator.host().render_snapshot_ref() {
            let viewport = simulator.viewport();
            handle.set_render_time(simulator.host().render_duration_ms().unwrap_or(0.0));
            let generation = handle
                .presentation()
                .get("generation")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(1);
            if let Err(error) = handle.publish_frame_with_revision(
                simulator.session_id(),
                generation,
                viewport.width,
                viewport.height,
                snapshot,
                simulator.host().render_revision(),
            ) {
                publish_diagnostic(handle, revision, "presentation", "ERR_FRAME", error);
            }
        }
    }
}

fn publish_diagnostic(
    handle: &container_simulator::web::WebSurfaceHandle,
    revision: u64,
    phase: &str,
    code: &str,
    message: impl Into<String>,
) {
    let message = message.into();
    let diagnostic = WebDiagnostic {
        schema_version: 1,
        revision,
        phase: phase.to_owned(),
        severity: "error".to_owned(),
        code: code.to_owned(),
        file: None,
        message: message.clone(),
        stack: None,
        timestamp: format!("{}", now_ms()),
    };
    handle.publish_diagnostic(diagnostic);
    handle.publish("error", json!({"code": code, "message": message}));
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn now_ns() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(u128::from(u64::MAX)) as u64
}

fn open_browser(url: &str) {
    let result = browser_open_command(std::env::consts::OS, url)
        .and_then(|command| spawn_browser_opener(command, url.to_owned()));
    if let Err(error) = result {
        eprintln!("weapp-simulator: cannot request browser opening: {error}; open {url} manually");
    }
    // Detach only the reaper thread. Some desktop launchers remain attached
    // until the browser closes; neither the runtime loop nor its shutdown may
    // wait for that user-owned window, and we must never terminate it.
}

fn browser_open_command(platform: &str, url: &str) -> io::Result<std::process::Command> {
    // WebSurface builds this exact URL shape from a numeric SocketAddr. Keep
    // that boundary explicit before passing anything through Windows `start`,
    // whose arguments are interpreted by cmd rather than by an ordinary argv
    // parser. Query strings, fragments and shell metacharacters are not input
    // to this convenience launcher.
    url.strip_prefix("http://")
        .and_then(|address| address.strip_suffix('/'))
        .and_then(|address| address.parse::<std::net::SocketAddr>().ok())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "expected an HTTP listener URL")
        })?;
    let mut command = match platform {
        "macos" => std::process::Command::new("open"),
        "linux" => std::process::Command::new("xdg-open"),
        "windows" => {
            let mut command = std::process::Command::new("cmd");
            // Disable cmd AutoRun, separate the /C switch from its command,
            // and supply start's empty window title before the URL.
            command.args(["/D", "/C", "start", ""]);
            command
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("default browser opening is unavailable on {platform}"),
            ))
        }
    };
    command.arg(url);
    Ok(command)
}

fn spawn_browser_opener(
    mut command: std::process::Command,
    url: String,
) -> io::Result<std::thread::JoinHandle<io::Result<std::process::ExitStatus>>> {
    let program = command.get_program().to_string_lossy().into_owned();
    std::thread::Builder::new()
        .name("weapp-browser-opener".into())
        .spawn(move || {
            // Spawn inside the worker so a thread-creation failure cannot
            // leave an unowned Child. status() always waits/reaps a started
            // launcher without blocking the surface/runtime thread.
            let result = command.stdin(std::process::Stdio::null()).status();
            match &result {
                Ok(status) if !status.success() => eprintln!(
                    "weapp-simulator: browser launcher {program} exited with {status}; open {url} manually"
                ),
                Err(error) => eprintln!(
                    "weapp-simulator: browser launcher {program} failed: {error}; open {url} manually"
                ),
                _ => {}
            }
            result
        })
}

#[cfg(feature = "desktop-window")]
#[allow(deprecated)]
fn run_desktop_dev(
    mut supervisor: DevSupervisor,
    mut web: Option<WebSurface>,
    first_event: DevEvent,
    shutdown: Arc<AtomicBool>,
    mut presentation: PresentationSettings,
    software: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use desktop::DesktopPresenter;
    use winit::event::{ElementState, Event, MouseScrollDelta, WindowEvent};
    use winit::event_loop::{ControlFlow, EventLoop};
    use winit::keyboard::ModifiersState;

    let web_handle = web.as_ref().map(WebSurface::handle);
    if let Some(handle) = &web_handle {
        handle.set_presentation(serde_json::to_value(&presentation)?);
    }
    let mut cadence = FrameCadence::new(presentation.fps);
    let mut window_error = if let Some(handle) = &web_handle {
        publish_dev_event(handle, &mut supervisor, first_event)
    } else {
        report_dev_event(first_event, &mut supervisor)
    };
    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            finish_desktop_shutdown(&mut supervisor, &mut web, "initialization-error");
            return Err(error.into());
        }
    };
    let (viewport_width, viewport_height) = supervisor.viewport_size();
    let mut presenter = match DesktopPresenter::new(
        &event_loop,
        "Weapp Container simulator",
        viewport_width,
        viewport_height,
        software,
    ) {
        Ok(presenter) => presenter,
        Err(error) => {
            finish_desktop_shutdown(&mut supervisor, &mut web, "initialization-error");
            return Err(error.into());
        }
    };
    let mut last_cursor = (0.0_f32, 0.0_f32);
    let mut pointer_request_id = 0_u64;
    let mut pressed_buttons = 0_u16;
    let mut modifiers = ModifiersState::default();
    let mut last_presented_frame = None;
    let mut last_title = String::new();
    let mut shutdown_reason = "event-loop-exit";
    let mut web_error = None;
    let mut detach_result = None;
    // winit 0.30 permits a borrowed callback. Retain ownership outside it so
    // a run error that skips LoopExiting still has the same cleanup barrier.
    let run_result = event_loop.run(|event, target| match event {
        Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            window_id,
        } if window_id == presenter.window_id() => {
            // In `--surface both`, the browser is a peer of the desktop
            // window and must observe the same terminal lifecycle event. The
            // terminal event is flushed after watcher/packer shutdown in
            // LoopExiting, while the native window is still owned here.
            shutdown_reason = "window-closed";
            target.exit();
        }
        Event::WindowEvent {
            event: WindowEvent::Resized(size),
            window_id,
        } if window_id == presenter.window_id() => {
            if let Err(error) = presenter.resize(size) {
                window_error = true;
                if let Some(handle) = &web_handle {
                    publish_diagnostic(
                        handle,
                        supervisor.revision(),
                        "render",
                        "ERR_RENDER",
                        error.to_string(),
                    );
                }
                eprintln!("weapp-simulator: desktop resize failed: {error}");
            }
            // Resizing invalidates the native buffer even when the logical
            // runtime frame has not changed.
            presenter.request_redraw();
        }
        Event::WindowEvent {
            event: WindowEvent::RedrawRequested,
            window_id,
        } if window_id == presenter.window_id() => {
            if let Some(simulator) = supervisor.simulator_mut() {
                if simulator.host().render_revision() > 0 {
                    match presenter.present(simulator.host_mut()) {
                        Ok(()) => {
                            last_presented_frame = Some((
                                simulator.session_id().to_owned(),
                                simulator.host().render_revision(),
                            ));
                        }
                        Err(error) => {
                            window_error = true;
                            eprintln!("weapp-simulator: desktop presentation failed: {error}");
                        }
                    }
                }
            }
        }

        Event::WindowEvent {
            event: WindowEvent::CursorMoved { position, .. },
            window_id,
        } if window_id == presenter.window_id() => {
            let Ok(input_scale) = presenter.input_scale() else {
                return;
            };
            if supervisor
                .simulator()
                .map(|s| (s.session_id().to_owned(), s.host().render_revision()))
                != last_presented_frame
            {
                return;
            }
            last_cursor = (position.x as f32, position.y as f32);
            match dispatch_pointer_event(
                &mut supervisor,
                &mut pointer_request_id,
                DesktopPointerEvent {
                    event_type: "pointermove",
                    x: last_cursor.0,
                    y: last_cursor.1,
                    button: None,
                    buttons: pressed_buttons,
                    modifiers,
                },
                input_scale,
            ) {
                Ok(batch) => {
                    window_error |=
                        publish_desktop_batch(&web_handle, supervisor.revision(), batch);
                }
                Err(error) => {
                    window_error = true;
                    if let Some(handle) = &web_handle {
                        publish_diagnostic(
                            handle,
                            supervisor.revision(),
                            "event",
                            "EVENT_FAILED",
                            &error,
                        );
                    }
                    eprintln!("weapp-simulator: pointer event failed: {error}");
                }
            }
        }
        Event::WindowEvent {
            event: WindowEvent::ModifiersChanged(next),
            window_id,
        } if window_id == presenter.window_id() => {
            modifiers = next.state();
        }
        Event::WindowEvent {
            event: WindowEvent::MouseInput { state, button, .. },
            window_id,
        } if window_id == presenter.window_id() => {
            let Ok(input_scale) = presenter.input_scale() else {
                return;
            };
            if supervisor
                .simulator()
                .map(|s| (s.session_id().to_owned(), s.host().render_revision()))
                != last_presented_frame
            {
                return;
            }
            let button_index = mouse_button_index(button);
            let bit = 1_u16.checked_shl(u32::from(button_index)).unwrap_or(0);
            if state == ElementState::Pressed {
                pressed_buttons |= bit;
            } else {
                pressed_buttons &= !bit;
            }
            // Keep the mini-program-facing tap event for the common left
            // button release while exposing pointer phases for other mouse
            // buttons. This preserves existing bindtap fixtures and still
            // gives desktop adapters the richer key/mouse stream.
            let event_type = if state == ElementState::Pressed {
                "pointerdown"
            } else if button_index == 0 {
                "tap"
            } else {
                "pointerup"
            };
            match dispatch_pointer_event(
                &mut supervisor,
                &mut pointer_request_id,
                DesktopPointerEvent {
                    event_type,
                    x: last_cursor.0,
                    y: last_cursor.1,
                    button: Some(button_index),
                    buttons: pressed_buttons,
                    modifiers,
                },
                input_scale,
            ) {
                Ok(batch) => {
                    window_error |=
                        publish_desktop_batch(&web_handle, supervisor.revision(), batch);
                }
                Err(error) => {
                    window_error = true;
                    if let Some(handle) = &web_handle {
                        publish_diagnostic(
                            handle,
                            supervisor.revision(),
                            "event",
                            "EVENT_FAILED",
                            error,
                        );
                    } else {
                        eprintln!("weapp-simulator: pointer event failed: {error}");
                    }
                }
            }
        }
        Event::WindowEvent {
            event: WindowEvent::MouseWheel { delta, phase, .. },
            window_id,
        } if window_id == presenter.window_id() => {
            let Ok(input_scale) = presenter.input_scale() else {
                return;
            };
            if supervisor
                .simulator()
                .map(|s| (s.session_id().to_owned(), s.host().render_revision()))
                != last_presented_frame
            {
                return;
            }
            let (delta_x, delta_y, delta_mode) = match delta {
                // winit positive deltas move content down/right; the bridge
                // uses DOM wheel signs (positive increases scroll offset).
                MouseScrollDelta::LineDelta(x, y) => (-f64::from(x), -f64::from(y), 1_u8),
                MouseScrollDelta::PixelDelta(position) => (-position.x, -position.y, 0_u8),
            };
            let payload = json!({
                "type": "wheel",
                "x": last_cursor.0,
                "y": last_cursor.1,
                "deltaX": delta_x,
                "deltaY": delta_y,
                "deltaMode": delta_mode,
                "phase": touch_phase_name(phase),
                "modifiers": modifier_value(modifiers),
                "bubbles": true,
            });
            match dispatch_input_event(
                &mut supervisor,
                &mut pointer_request_id,
                payload,
                input_scale,
            ) {
                Ok(batch) => {
                    window_error |=
                        publish_desktop_batch(&web_handle, supervisor.revision(), batch);
                }
                Err(error) => {
                    window_error = true;
                    if let Some(handle) = &web_handle {
                        publish_diagnostic(
                            handle,
                            supervisor.revision(),
                            "event",
                            "EVENT_FAILED",
                            error,
                        );
                    } else {
                        eprintln!("weapp-simulator: wheel event failed: {error}");
                    }
                }
            }
        }
        Event::WindowEvent {
            event: WindowEvent::KeyboardInput { event, .. },
            window_id,
        } if window_id == presenter.window_id() => {
            let Ok(input_scale) = presenter.input_scale() else {
                return;
            };
            if supervisor
                .simulator()
                .map(|s| (s.session_id().to_owned(), s.host().render_revision()))
                != last_presented_frame
            {
                return;
            }
            let event_type = match event.state {
                ElementState::Pressed => "keydown",
                ElementState::Released => "keyup",
            };
            let payload = json!({
                "type": event_type,
                "code": physical_key_name(event.physical_key),
                "key": logical_key_name(&event.logical_key),
                "text": event.text.as_ref().map(ToString::to_string),
                "repeat": event.repeat,
                "modifiers": modifier_value(modifiers),
                "bubbles": true,
            });
            match dispatch_input_event(
                &mut supervisor,
                &mut pointer_request_id,
                payload,
                input_scale,
            ) {
                Ok(batch) => {
                    window_error |=
                        publish_desktop_batch(&web_handle, supervisor.revision(), batch);
                }
                Err(error) => {
                    window_error = true;
                    if let Some(handle) = &web_handle {
                        publish_diagnostic(
                            handle,
                            supervisor.revision(),
                            "event",
                            "EVENT_FAILED",
                            error,
                        );
                    } else {
                        eprintln!("weapp-simulator: keyboard event failed: {error}");
                    }
                }
            }
        }
        Event::AboutToWait => {
            // Timers, file watching and the shared Web listener need regular
            // turns even when no OS input/redraw events arrive. Waking the
            // pump is independent from presenting a new frame.
            target.set_control_flow(ControlFlow::WaitUntil(
                std::time::Instant::now() + Duration::from_millis(1),
            ));
            if shutdown.load(Ordering::SeqCst) {
                shutdown_reason = "signal";
                if web_handle.is_none() {
                    eprintln!("weapp-simulator: shutting down after signal");
                }
                target.exit();
                return;
            }
            if let Some(surface) = web.as_mut() {
                if let Err(error) = surface.poll() {
                    if let Some(handle) = &web_handle {
                        publish_diagnostic(
                            handle,
                            supervisor.revision(),
                            "web",
                            "WEB_SURFACE_FAILED",
                            error.to_string(),
                        );
                    }
                    eprintln!("weapp-simulator: shared Web surface failed: {error}");
                    shutdown_reason = "web-error";
                    web_error = Some(error);
                    target.exit();
                    return;
                }
                if let Some(handle) = &web_handle {
                    apply_web_presentation(&mut supervisor, handle, &mut presentation);
                    window_error |= dispatch_web_requests(&mut supervisor, handle);
                }
            }
            let redraw = cadence.due(std::time::Instant::now(), presentation.fps);
            match supervisor.pump_runtime_with_render(now_ns(), redraw) {
                Ok(Some(event)) => {
                    let recovered = matches!(&event, DevEvent::PackReady { .. });
                    let has_errors = if let Some(handle) = &web_handle {
                        publish_dev_event(handle, &mut supervisor, event)
                    } else {
                        report_dev_event(event, &mut supervisor)
                    };
                    window_error = desktop_error_status(window_error, recovered, has_errors);
                }
                Ok(None) => {}
                Err(error) => {
                    window_error = true;
                    if let Some(handle) = &web_handle {
                        publish_diagnostic(
                            handle,
                            supervisor.revision(),
                            "runtime",
                            "DEV_FAILED",
                            error.to_string(),
                        );
                    } else {
                        eprintln!("weapp-simulator: {error}");
                    }
                }
            }
            match supervisor.poll() {
                Ok(Some(event)) => {
                    let exited = matches!(event, DevEvent::Exited(_));
                    let pack_ready = matches!(&event, DevEvent::PackReady { .. });
                    let has_errors = if let Some(handle) = &web_handle {
                        publish_dev_event(handle, &mut supervisor, event)
                    } else {
                        let has_errors = report_dev_event(event, &mut supervisor);
                        if pack_ready {
                            if let Some(diagnostic) = supervisor.take_route_warning() {
                                eprintln!(
                                    "weapp-simulator: {}: {}",
                                    diagnostic.code, diagnostic.message
                                );
                            }
                        }
                        has_errors
                    };
                    window_error = desktop_error_status(window_error, pack_ready, has_errors);
                    if exited {
                        shutdown_reason = "wv-exited";
                        target.exit();
                        return;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    window_error = true;
                    if let Some(handle) = &web_handle {
                        publish_diagnostic(
                            handle,
                            supervisor.revision(),
                            "supervisor",
                            "DEV_FAILED",
                            error.to_string(),
                        );
                    } else {
                        eprintln!("weapp-simulator: {error}");
                    }
                }
            }
            let route = supervisor
                .simulator()
                .and_then(|simulator| simulator.report("ready").route)
                .unwrap_or_else(|| "—".into());
            let status = if window_error {
                "error"
            } else if supervisor.simulator().is_some() {
                "ready"
            } else {
                "starting"
            };
            let title = format!(
                "Weapp Container simulator · rev {} · {} · {}",
                supervisor.revision(),
                route,
                status
            );
            if title != last_title {
                presenter.set_title(&title);
                last_title = title;
            }
            let current_frame = supervisor.simulator().and_then(|simulator| {
                let revision = simulator.host().render_revision();
                (revision > 0).then(|| (simulator.session_id().to_owned(), revision))
            });
            if current_frame.is_some() && current_frame != last_presented_frame {
                presenter.request_redraw();
            }
        }
        Event::LoopExiting => {
            detach_result = Some(match supervisor.simulator_mut() {
                Some(simulator) => presenter.detach(simulator.host_mut()),
                None => Ok(()),
            });
            finish_desktop_shutdown(&mut supervisor, &mut web, shutdown_reason);
        }
        _ => {}
    });
    // Idempotent fallback for a controlled winit error without LoopExiting.
    // The supervisor still owns the runtime; detach its Skia resources before
    // dropping the window/context, and preserve teardown failures for callers.
    let detach_result = detach_result.unwrap_or_else(|| match supervisor.simulator_mut() {
        Some(simulator) => presenter.detach(simulator.host_mut()),
        None => Ok(()),
    });
    finish_desktop_shutdown(&mut supervisor, &mut web, shutdown_reason);
    drop(presenter);
    run_result?;
    detach_result?;
    if let Some(error) = web_error {
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;

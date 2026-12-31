const LOCAL_CLI_ENGINE: EngineKind = if cfg!(all(
    feature = "experiment-v8-default",
    any(
        target_os = "macos",
        target_os = "linux",
        target_os = "windows"
    )
)) {
    EngineKind::V8
} else {
    EngineKind::Quickjs
};

fn usage() {
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    eprintln!("  dev --metal-window  macOS QuickJS WebView or game preview in a native Metal window (loopback only)");
    eprintln!("Web dev host fixtures: --host-fixtures <json-file> (loopback only)");
    eprintln!("Portable game packs run with: weapp-simulator dev --pack <dir> [--host <address>] [--port <number>]");
    let (run_engines, dev_engines) = match LOCAL_CLI_ENGINE {
        EngineKind::Quickjs => ("quickjs (default) or v8", "quickjs (default) or v8"),
        EngineKind::V8 => (
            "quickjs or v8 (default)",
            "quickjs or v8 (experiment: v8 for loopback projects without an installed toolchain\n                     on desktop, both or remote web with --software or --renderer skia; otherwise quickjs)",
        ),
    };
    eprintln!("Usage: weapp-simulator <run|dispatch> --pack <dir> [options]\n       weapp-simulator dev --project <dir> [options]\n\nRun/dispatch options:\n  --pack <dir>       container-pack output directory\n  --engine <name>    {run_engines}\n  --route <path>     initial page route\n  --viewport <WxH>   logical viewport (default 375x667)\n  --data-json <json> initial WXML data object\n  --trace <file>     write normalized JSON bridge trace\n  --snapshot <file>  write RGBA snapshot JSON\n  --report <file>    write simulator report JSON\n  --script <file>    JSONL bridge fixture; run executes after startup, dispatch is complete input; '-' reads stdin\n\nDev options:\n  --project <dir>    weapp-vite project root\n  --surface <name>   web, desktop, both, or devices\n  --engine <name>    {dev_engines}\n  --route <path>     initial page route\n  --viewport <WxH>   logical viewport (default 375x667)\n  --data-json <json> initial WXML data object\n  --render-scale <value> auto (display DPR, explicit target budget), 1, 1.5, 2, 3 or 4\n  --renderer <name> auto (default), skia or webview\n  --web-runtime <name> remote (default) or browser\n  --browser-runtime-dir <dir> completed, independently pinned Worker producer\n  --browser-runtime-pins <file> independent producer pins (required with browser)\n  --renderer-assets <dir> pinned CanvasKit/font asset bundle\n  --software         explicitly use legacy CPU raster + RGBA preview\n  --fps <number>    automatic presentation target: 15, 30, 60 (default), 120\n  --host <address>   Web surface bind address (default: 127.0.0.1)\n  --port <number>    Web surface port (default: 5179)\n  --device-host <ip> native device bind (default: 0.0.0.0)\n  --device-port <n> native device TLS port (default: 5180)\n  --device-advertise-host <host> LAN/VPN address for pairing\n  --toolchain-manifest <file> installed packer, watch adapter and compiler paths\n  --wv-bin <path>    wv executable (default: wv)\n  --node-bin <path>  node executable (default: node)\n  --out-dir <dir>    pack generations directory\n  --open             open the Web surface in the default browser\n\nThe desktop surface requires `--features desktop-window` and also publishes the\nloopback control surface. `both` requires the same feature and shares one\nsimulator session with the Web surface.\nBrowser development requires web + quickjs + explicit webview or skia and IPv4\nloopback. Skia requires an independently pinned CanvasKit runtime producer. It uses --viewport/default 375x667, not saved remote presentation\npreferences. Skia accepts --render-scale (default auto, display DPR with explicit target budget); DOM uses browser density. It rejects --software, --wv-bin, renderer assets and FPS.\nKeep its original preview open until Stop reports closed; page loss has no takeover.\nA run --script JSONL file may include {{\"simulatorControl\":\"advance\",\"advanceMs\":N}} to pump the host clock after startup. N is an integer from 0 through 60000 and is not a guest API.");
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
    let mut config = SimulatorConfig {
        engine: LOCAL_CLI_ENGINE,
        ..SimulatorConfig::default()
    };
    let mut trace = None;
    let mut snapshot = None;
    let mut report = None;
    let mut script = None;
    while let Some(arg) = next_cli_option(&mut args) {
        match arg.as_str() {
            "--pack" => pack = Some(PathBuf::from(args.next().ok_or("--pack requires a path")?)),
            "--engine" => {
                config.engine =
                    parse_engine(&args.next().ok_or("--engine requires quickjs or v8")?)?;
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
    container_simulator::apply_launch_route_query(&mut config)
        .map_err(|error| error.to_string())?;
    let mut simulator = Simulator::from_pack_dir(pack, config)?;
    {
        let _qos_guard = macos_qos::ForegroundQosGuard::from_env();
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

// Leave explicit requests intact for the mode and provider checks below.
// Auto and WebView remote previews can use the QuickJS-only preview Worker
// and WebView can also attach an embedded Metal host.
fn dev_project_engine(
    requested: Option<EngineKind>,
    host: std::net::IpAddr,
    installed_toolchain: bool,
    surface: &str,
    renderer: &str,
    software: bool,
) -> EngineKind {
    if let Some(engine) = requested {
        return engine;
    }
    if host.is_loopback() && !installed_toolchain {
        match surface {
            "desktop" | "both" => return LOCAL_CLI_ENGINE,
            "web" if software || renderer == "skia" => return LOCAL_CLI_ENGINE,
            _ => {}
        }
    }
    EngineKind::Quickjs
}

fn run_dev_cli(arguments: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let mut project = None;
    let mut pack = None;
    let mut toolchain_manifest = None;
    let mut wv_bin = None;
    let mut node_bin = None;
    let mut out_dir = None;
    let mut host_fixtures = None;
    let mut browser_runtime_dir = None;
    let mut browser_runtime_pins = None;
    let mut config = SimulatorConfig::default();
    let mut requested_engine = None;
    let mut surface = "web".to_owned();
    let mut host = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
    let mut port: u16 = 5179;
    let mut device_host = "0.0.0.0".to_owned();
    let mut device_port: u16 = 5180;
    let mut device_advertise_host = None;
    let mut open = false;
    let mut metal_window = false;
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
            "--toolchain-manifest" => {
                toolchain_manifest = Some(PathBuf::from(
                    args.next().ok_or("--toolchain-manifest requires a path")?,
                ));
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
            "--metal-window" => metal_window = true,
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
                requested_engine = Some(parse_engine(
                    &args.next().ok_or("--engine requires quickjs or v8")?,
                )?);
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
    container_simulator::apply_launch_route_query(&mut config)
        .map_err(|error| error.to_string())?;
    let toolchain = toolchain_manifest
        .as_deref()
        .map(container_simulator::development_toolchain::DevelopmentToolchain::load)
        .transpose()?;
    if toolchain.is_some() && web_runtime != "remote" {
        return Err("installed toolchain requires --web-runtime remote".into());
    }
    if pack.is_some() && project.is_some() {
        return Err("dev accepts either --pack or --project".into());
    }
    config.engine = if pack.is_some() || metal_window || web_runtime != "remote" {
        requested_engine.unwrap_or(EngineKind::Quickjs)
    } else {
        dev_project_engine(
            requested_engine,
            host,
            toolchain.is_some(),
            &surface,
            &renderer,
            software,
        )
    };
    if metal_window {
        #[cfg(not(all(feature = "native-webgl", target_os = "macos")))]
        return Err("--metal-window requires a macOS build with native-webgl".into());
        #[cfg(all(feature = "native-webgl", target_os = "macos"))]
        if open
            || !host.is_loopback()
            || web_runtime != "remote"
            || surface != "web"
            || config.engine != EngineKind::Quickjs
            || software
            || renderer_assets.is_some()
            || (pack.is_none() && renderer != "webview")
        {
            return Err("--metal-window requires local QuickJS dev --renderer webview or dev --pack, without --open or --software".into());
        }
    }
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    let metal_target = if metal_window {
        Some(metal_window::Target::Standalone)
    } else if !open
        && host == std::net::Ipv4Addr::LOCALHOST
        && web_runtime == "remote"
        && surface == "web"
        && config.engine == EngineKind::Quickjs
        && !software
        && (pack.is_some() || renderer == "webview")
    {
        env::var("WEAPP_CONTAINER_METAL_HOST")
            .ok()
            .map(metal_window::Target::Embedded)
    } else {
        None
    };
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
        return run_game_web(
            pack,
            host,
            port,
            open,
            config,
            #[cfg(all(feature = "native-webgl", target_os = "macos"))]
            metal_target,
        );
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
        dev.toolchain = toolchain.clone();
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
    if renderer_assets.is_none() {
        renderer_assets = toolchain
            .as_ref()
            .and_then(|value| value.renderer_assets.clone());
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
    config.dev_console = true;
    config.dev_network = true;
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
    // Desktop Player keeps the native window, and also binds the loopback
    // control surface so the launcher can read state and navigate pages.
    // Validate assets and bind before launching any owned watch process.
    let mut web_surface = if matches!(surface.as_str(), "web" | "desktop" | "both") {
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
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    let metal = match web_surface.as_ref() {
        Some(web) => metal_window::Window::open(&web.url(), metal_target)?,
        None => None,
    };
    let mut dev = DevConfig::new(project, config);
    dev.toolchain = toolchain.clone();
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
            run_web_dev(
                supervisor,
                web,
                first_event,
                shutdown,
                presentation,
                #[cfg(all(feature = "native-webgl", target_os = "macos"))]
                metal,
            )
        }
        "desktop" => {
            #[cfg(feature = "desktop-window")]
            {
                let web = web_surface
                    .take()
                    .expect("web surface prepared before watcher");
                let url = web.url();
                eprintln!("weapp-simulator: web surface {url}");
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
        let (path, query) =
            container_simulator::split_launch_route(route).map_err(|error| error.to_string())?;
        intent["route"] = json!(path);
        if !query.is_empty() {
            let mut launch_options = if config.launch_options.is_object() {
                config.launch_options.clone()
            } else {
                return Err("launch_options must be a JSON object; no watcher was started".into());
            };
            let existing = launch_options
                .as_object_mut()
                .expect("launch_options object")
                .entry("query")
                .or_insert_with(|| json!({}));
            let Some(existing) = existing.as_object_mut() else {
                return Err(
                    "launch_options.query must be a JSON object; no watcher was started".into(),
                );
            };
            for (key, value) in query {
                existing.entry(key).or_insert(value);
            }
            intent["launchOptions"] = launch_options;
        }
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

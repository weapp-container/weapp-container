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
                // Network API failures are delivered to the page fail callback
                // and recorded in the development network log. They are not
                // player faults.
                let request_failure = message.op == container_bridge::op::API_RESULT
                    && matches!(
                        message.payload.get("name").and_then(serde_json::Value::as_str),
                        Some(
                            "wx.request"
                                | "wx.uploadFile"
                                | "wx.downloadFile"
                                | "wx.connectSocket"
                                | "wx.socketTask.send"
                                | "wx.socketTask.close"
                                | "wx.chooseImage"
                                | "wx.chooseMedia"
                                | "wx.scanCode"
                                | "wx.getLocation"
                                | "wx.chooseLocation"
                                | "wx.openLocation"
                        )
                    );
                if !request_failure {
                    errors.extend(message.payload.get("error"));
                }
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
    dispatch_logical_desktop_events(simulator, request_id, vec![event])
}

#[cfg(any(feature = "desktop-window", all(test, feature = "quickjs-native")))]
fn dispatch_logical_desktop_events(
    simulator: &mut Simulator,
    request_id: &mut u64,
    events: Vec<Value>,
) -> Result<BridgeBatch, String> {
    *request_id = request_id.saturating_add(1);
    let envelope = BridgeEnvelope::request(
        simulator.session_id(),
        format!("desktop-event-{request_id}"),
        op::EVENT_BATCH,
        json!({"events": events}),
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

fn interaction_call_id(state: Option<Value>) -> Option<String> {
    state.and_then(|value| {
        value
            .get("callId")
            .and_then(Value::as_str)
            .map(str::to_owned)
    })
}

fn simulator_interaction_ids(
    simulator: &Simulator,
) -> (Option<String>, Option<String>, Option<String>) {
    (
        interaction_call_id(simulator.media_picker_state()),
        interaction_call_id(simulator.scan_code_state()),
        interaction_call_id(simulator.choose_location_state()),
    )
}

/// Pending media, scan, and place-choice calls are held during the host pump,
/// after the bridge turn has already published `/api/state`. Holding either
/// call produces an empty pump batch, so the player and launcher would keep
/// the previous snapshot until another input arrived. Republish when that
/// pending identity changes, including when the call completes or cancels.
fn publish_changed_simulator_interaction(
    handle: &container_simulator::web::WebSurfaceHandle,
    simulator: &Simulator,
    revision: u64,
    published: &mut (Option<String>, Option<String>, Option<String>),
) {
    let current = simulator_interaction_ids(simulator);
    if current == *published {
        return;
    }
    *published = current;
    let report = simulator.report("ready");
    publish_simulator_report_with_runtime(handle, Some(simulator), revision, &report, "ready");
}

fn publish_changed_supervisor_interaction(
    handle: &container_simulator::web::WebSurfaceHandle,
    supervisor: &DevSupervisor,
    published: &mut (Option<String>, Option<String>, Option<String>),
) {
    let Some(simulator) = supervisor.simulator() else {
        return;
    };
    publish_changed_simulator_interaction(handle, simulator, supervisor.revision(), published);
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
        object.insert(
            "console".into(),
            json!(simulator
                .map(|simulator| simulator.console_entries())
                .unwrap_or(&[])),
        );
        object.insert(
            "pageData".into(),
            json!(simulator.and_then(|simulator| simulator.current_page_state())),
        );
        object.insert(
            "storage".into(),
            json!(simulator.and_then(|simulator| simulator.storage_state())),
        );
        object.insert(
            "pageStack".into(),
            json!(simulator.and_then(|simulator| simulator.page_stack_state())),
        );
        object.insert(
            "pageChrome".into(),
            json!(simulator.and_then(|simulator| simulator.page_chrome_state())),
        );
        if let Some(session) = simulator.and_then(|sim| sim.host().session()) {
            object.insert("previewChrome".into(), session.preview_chrome_snapshot());
        }
        object.insert(
            "network".into(),
            json!(simulator
                .map(|simulator| simulator.network_entries())
                .unwrap_or(&[])),
        );
        object.insert(
            "mediaPicker".into(),
            json!(simulator.and_then(|simulator| simulator.media_picker_state())),
        );
        object.insert(
            "scanCode".into(),
            json!(simulator.and_then(|simulator| simulator.scan_code_state())),
        );
        object.insert(
            "location".into(),
            json!(simulator.and_then(|simulator| simulator.location_state())),
        );
        object.insert(
            "chooseLocation".into(),
            json!(simulator.and_then(|simulator| simulator.choose_location_state())),
        );
        object.insert(
            "openedLocation".into(),
            json!(simulator.and_then(|simulator| simulator.opened_location_state())),
        );
        object.insert(
            "shareAppMessage".into(),
            json!(simulator.and_then(|simulator| simulator.share_app_message_state())),
        );
        object.insert(
            "locationUpdates".into(),
            json!(simulator.is_some_and(|simulator| simulator.location_updates_active())),
        );
        object.insert(
            "clipboard".into(),
            json!(simulator.map(|simulator| simulator.clipboard_state())),
        );
        object.insert(
            "networkStatus".into(),
            json!(simulator.map(|simulator| simulator.network_status_state())),
        );
        object.insert(
            "device".into(),
            json!(simulator.map(|simulator| simulator.device_state())),
        );
        object.insert(
            "permissions".into(),
            json!(simulator.map(|simulator| simulator.permission_state())),
        );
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
    handle.set_state_json(state);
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

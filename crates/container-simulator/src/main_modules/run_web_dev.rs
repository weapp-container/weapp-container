fn run_web_dev(
    mut supervisor: DevSupervisor,
    mut surface: WebSurface,
    first_event: DevEvent,
    shutdown: Arc<AtomicBool>,
    mut presentation: PresentationSettings,
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    mut metal: Option<metal_window::Window>,
) -> Result<(), Box<dyn std::error::Error>> {
    let handle = surface.handle();
    handle.set_presentation(serde_json::to_value(&presentation)?);
    let mut cadence = FrameCadence::new(presentation.fps);
    let mut shutdown_reason = "error";
    let mut published_interaction = (None, None, None);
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
            // A full source reload replaces the Simulator and drops its link.
            #[cfg(target_os = "macos")]
            if let Some(simulator) = supervisor.simulator_mut() {
                simulator.enable_web_display_clock();
            }
            let redraw = cadence.due(std::time::Instant::now(), presentation.fps);
            if let Some(event) = supervisor.pump_runtime_with_render(now_ns(), redraw)? {
                publish_dev_event(&handle, &mut supervisor, event);
            }
            #[cfg(all(feature = "native-webgl", target_os = "macos"))]
            if let Some(window) = metal.as_mut() {
                if !window.pump(supervisor.simulator_mut(), &handle, &presentation, redraw)? {
                    shutdown_reason = "window-closed";
                    break;
                }
            }
            publish_changed_supervisor_interaction(&handle, &supervisor, &mut published_interaction);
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
    if let Err(error) = &result {
        eprintln!("weapp-simulator: Web development loop failed: {error}");
    }
    eprintln!("weapp-simulator: Web development loop stopped ({shutdown_reason})");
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
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    metal_target: Option<metal_window::Target>,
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
    let mut surface = WebSurface::bind(host, port)?;
    #[cfg(all(feature = "native-webgl", target_os = "macos"))]
    let mut metal = metal_window::Window::open(&surface.url(), metal_target)?;
    let mut simulator = Simulator::from_pack_dir(pack, config)?;
    if !simulator.manifest().is_game() {
        return Err(
            "ERR_UNSUPPORTED_CAPABILITY: dev --pack currently accepts game manifests only".into(),
        );
    }
    #[cfg(target_os = "macos")]
    simulator.enable_web_display_clock();
    let report = simulator.run()?;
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
    let mut published_interaction = (None, None, None);
    let result: Result<(), Box<dyn std::error::Error>> = (|| {
        loop {
            if shutdown.load(Ordering::SeqCst) {
                shutdown_reason = "signal";
                break;
            }
            surface.poll()?;
            apply_game_web_presentation(&handle, &mut presentation);
            apply_web_media_requests(&mut simulator, &handle);
            apply_web_scan_requests(&mut simulator, &handle);
            apply_web_choose_location_requests(&mut simulator, &handle);
            let location_applied = apply_web_location_requests(&mut simulator, &handle)
                | apply_web_clipboard_requests(&mut simulator, &handle)
                | apply_web_network_status_requests(&mut simulator, &handle)
                | apply_web_device_requests(&mut simulator, &handle)
                | apply_web_permission_requests(&mut simulator, &handle);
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
            if handled_bridge || location_applied {
                let report = simulator.report("ready");
                publish_simulator_report_with_runtime(
                    &handle,
                    Some(&simulator),
                    0,
                    &report,
                    "ready",
                );
            }
            publish_changed_simulator_interaction(
                &handle,
                &simulator,
                0,
                &mut published_interaction,
            );
            if redraw {
                publish_game_frame(&handle, &simulator, &presentation);
            }
            #[cfg(all(feature = "native-webgl", target_os = "macos"))]
            if let Some(window) = metal.as_mut() {
                if !window.pump(Some(&mut simulator), &handle, &presentation, redraw)? {
                    shutdown_reason = "window-closed";
                    break;
                }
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
            // An initial bind needs a fresh epoch but has no outgoing owner.
            // Retiring the runtime here would cancel queries queued by onLoad.
            if transfer && handle.has_preview_owner()? {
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

fn apply_web_media_requests(
    simulator: &mut Simulator,
    handle: &container_simulator::web::WebSurfaceHandle,
) {
    for body in handle.take_media_requests() {
        if let Err(error) = simulator.apply_media_request(&body) {
            publish_diagnostic(handle, 0, "media", "MEDIA_PICKER_FAILED", error.to_string());
        }
    }
}

fn apply_web_scan_requests(
    simulator: &mut Simulator,
    handle: &container_simulator::web::WebSurfaceHandle,
) {
    for body in handle.take_scan_requests() {
        if let Err(error) = simulator.apply_scan_request(&body) {
            publish_diagnostic(handle, 0, "scan", "SCAN_CODE_FAILED", error.to_string());
        }
    }
}

fn apply_web_choose_location_requests(
    simulator: &mut Simulator,
    handle: &container_simulator::web::WebSurfaceHandle,
) {
    for body in handle.take_choose_location_requests() {
        if let Err(error) = simulator.apply_choose_location_request(&body) {
            publish_diagnostic(
                handle,
                0,
                "choose-location",
                "CHOOSE_LOCATION_FAILED",
                error.to_string(),
            );
        }
    }
}

fn apply_web_device_requests(
    simulator: &mut Simulator,
    handle: &container_simulator::web::WebSurfaceHandle,
) -> bool {
    let mut applied = false;
    for body in handle.take_device_requests() {
        applied = true;
        if let Err(error) = simulator.apply_device_request(&body) {
            publish_diagnostic(handle, 0, "device", "DEVICE_FAILED", error.to_string());
        }
    }
    applied
}

fn apply_web_permission_requests(
    simulator: &mut Simulator,
    handle: &container_simulator::web::WebSurfaceHandle,
) -> bool {
    let mut applied = false;
    for body in handle.take_permission_requests() {
        applied = true;
        if let Err(error) = simulator.apply_permission_request(&body) {
            publish_diagnostic(
                handle,
                0,
                "permission",
                "PERMISSION_FAILED",
                error.to_string(),
            );
        }
    }
    applied
}

fn apply_web_network_status_requests(
    simulator: &mut Simulator,
    handle: &container_simulator::web::WebSurfaceHandle,
) -> bool {
    let mut applied = false;
    for body in handle.take_network_status_requests() {
        applied = true;
        if let Err(error) = simulator.apply_network_status_request(&body) {
            publish_diagnostic(
                handle,
                0,
                "network-status",
                "NETWORK_STATUS_FAILED",
                error.to_string(),
            );
        }
    }
    applied
}

fn apply_web_clipboard_requests(
    simulator: &mut Simulator,
    handle: &container_simulator::web::WebSurfaceHandle,
) -> bool {
    let mut applied = false;
    for body in handle.take_clipboard_requests() {
        applied = true;
        if let Err(error) = simulator.apply_clipboard_request(&body) {
            publish_diagnostic(handle, 0, "clipboard", "CLIPBOARD_FAILED", error.to_string());
        }
    }
    applied
}

fn apply_web_location_requests(
    simulator: &mut Simulator,
    handle: &container_simulator::web::WebSurfaceHandle,
) -> bool {
    let mut applied = false;
    for body in handle.take_location_requests() {
        applied = true;
        if let Err(error) = simulator.apply_location_request(&body) {
            publish_diagnostic(handle, 0, "location", "LOCATION_FAILED", error.to_string());
        }
    }
    applied
}

fn dispatch_web_requests(
    supervisor: &mut DevSupervisor,
    handle: &container_simulator::web::WebSurfaceHandle,
) -> bool {
    apply_web_presented(supervisor, handle);
    let mut location_applied = false;
    if let Some(simulator) = supervisor.simulator_mut() {
        apply_web_media_requests(simulator, handle);
        apply_web_scan_requests(simulator, handle);
        apply_web_choose_location_requests(simulator, handle);
        location_applied = apply_web_location_requests(simulator, handle)
            | apply_web_clipboard_requests(simulator, handle)
            | apply_web_network_status_requests(simulator, handle)
            | apply_web_device_requests(simulator, handle)
            | apply_web_permission_requests(simulator, handle);
    }
    let mut has_errors = false;
    let requests = handle.take_fenced_bridge_requests();
    let handled_requests = !requests.is_empty() || location_applied;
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
            if envelope.op.starts_with("view.wx.") {
                return Ok(simulator.dispatch_preview_wx(envelope));
            }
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
                    if let Some(session) = simulator.host().session() {
                        handle.restore_webgl_frames(
                            &key,
                            |id| session.retains_webgl_frame(&key, id),
                            &mut cleanup_messages,
                        );
                    }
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


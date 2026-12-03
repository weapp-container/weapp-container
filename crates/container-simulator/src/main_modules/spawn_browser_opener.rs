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
#[path = "../main_tests.rs"]
mod tests;


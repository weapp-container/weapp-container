impl WebSurface {
    fn route_request(
        &mut self,
        stream: &mut TcpStream,
        headers: &[u8],
        body: &[u8],
    ) -> io::Result<()> {
        let request_line = headers
            .split(|byte| *byte == b'\n')
            .next()
            .and_then(|line| std::str::from_utf8(line).ok())
            .unwrap_or("")
            .trim();
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("/");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if method == "OPTIONS" {
            self.queue_options_response(stream)?;
            return Ok(());
        }
        let strict_raster = self
            .shared
            .lock()
            .map_err(|_| io::Error::other("Web surface unavailable"))?
            .strict_raster;
        if strict_raster
            && ((method == "POST" && matches!(path, "/api/presentation" | "/api/render-presented"))
                || (method == "GET" && path == "/api/render-frame"))
        {
            self.queue_response(stream,409,"application/json",
                br#"{"ok":false,"error":{"code":"ERR_UNSUPPORTED_CAPABILITY","message":"operation is unavailable in ticketed-raster-v1"}}"#)?;
            return Ok(());
        }
        if method == "GET" && path == "/" {
            let ui = if strict_raster {
                DEV_RASTER_UI_HTML
            } else {
                UI_HTML
            };
            self.queue_response(stream, 200, "text/html; charset=utf-8", ui.as_bytes())?;
        } else if method == "GET" && browser_renderer_module(path).is_some() {
            self.queue_response(
                stream,
                200,
                "text/javascript; charset=utf-8",
                browser_renderer_module(path).expect("matched browser module"),
            )?;
        } else if method == "GET" && path.starts_with("/api/canvas-frames/") {
            let frame = path.strip_prefix("/api/canvas-frames/")
                .and_then(|raw| raw.parse::<u64>().ok())
                .and_then(|id| {
                    let encoded = query_parameter(query, "key")?;
                    let key = serde_json::from_str(&dom::decode_query(encoded)?).ok()?;
                    self.shared.lock().ok()?.dom.canvas_bytes(&key, id)
                });
            if let Some(bytes) = frame {
                self.queue_shared_body(stream, 200, "application/octet-stream", bytes)?;
            } else {
                self.queue_response(stream, 404, "application/json", br#"{"error":"canvas frame retired"}"#)?;
            }
        } else if method == "GET" && path.starts_with("/api/view-resources/") {
            let resource = path
                .strip_prefix("/api/view-resources/")
                .filter(|hash| container_ir::is_sha256(hash))
                .and_then(|hash| {
                    let encoded = query_parameter(query, "key")?;
                    let key = serde_json::from_str::<container_ir::PresentationKey>(
                        &dom::decode_query(encoded)?,
                    )
                    .ok()?;
                    self.shared.lock().ok()?.dom.resource(&key, hash)
                });
            if let Some((mime, bytes)) = resource {
                self.queue_shared_body(stream, 200, &mime, bytes)?;
            } else {
                self.queue_response(stream, 403, "application/json",
                    br#"{"ok":false,"error":{"code":"ERR_PERMISSION_DENIED","message":"resource does not belong to a current browser presentation"}}"#)?;
            }
        } else if method == "GET"
            && (path.starts_with("/renderer-assets/") || path == "/api/renderer-config")
        {
            let bytes = self
                .shared
                .lock()
                .ok()
                .and_then(|shared| shared.renderer_assets.get(path).cloned());
            if let Some(bytes) = bytes {
                self.queue_shared_response_bytes(stream, bytes)?;
            } else {
                self.queue_response(
                    stream,
                    404,
                    "application/json",
                    br#"{"error":"ERR_RENDER: pinned renderer assets are not configured"}"#,
                )?;
            }
        } else if method == "GET"
            && (path == "/api/render-frame" || path.starts_with("/api/render-resources/"))
        {
            let bytes = self.shared.lock().ok().and_then(|shared| {
                if shared.dom.enabled {
                    return None;
                }
                shared.render_frame.as_ref().and_then(|frame| {
                    if path == "/api/render-frame" {
                        Some(Arc::clone(&frame.response))
                    } else {
                        frame.resources.get(path).cloned()
                    }
                })
            });
            if let Some(bytes) = bytes {
                self.queue_shared_response_bytes(stream, bytes)?;
            } else {
                self.queue_response(
                    stream,
                    404,
                    "application/json",
                    br#"{"error":"render frame or current-generation resource unavailable"}"#,
                )?;
            }
        } else if method == "POST" && path == "/api/render-presented" {
            let value = serde_json::from_slice::<Value>(body).unwrap_or(Value::Null);
            let mut shared = self
                .shared
                .lock()
                .map_err(|_| io::Error::other("Web surface unavailable"))?;
            let valid = !shared.dom.enabled && shared.matches_render_receipt(&value);
            let (status, receipt) = if !valid {
                (
                    409,
                    json!({"ok":false,"error":"ERR_RENDER: stale or invalid presentation receipt"}),
                )
            } else if shared.render_presented.len() >= MAX_PRESENTATION_REQUESTS {
                (
                    503,
                    json!({"ok":false,"error":"ERR_RENDER: presentation receipt queue full"}),
                )
            } else {
                shared.render_presented.push_back(value);
                (202, json!({"queued":true}))
            };
            drop(shared);
            self.queue_response(
                stream,
                status,
                "application/json",
                &serde_json::to_vec(&receipt).map_err(io::Error::other)?,
            )?;
        } else if method == "GET" && matches!(path, "/embed" | "/embed/" | "/embed/index.html") {
            // Keep a deterministic same-origin placeholder for embedders. The
            // full host page is supplied by the application that owns the
            // portable runtime surface.
            self.queue_response(
                stream,
                200,
                "text/html; charset=utf-8",
                WEB_EMBED_HTML.as_bytes(),
            )?;
        } else if method == "GET" && path == "/surface-input.mjs" {
            self.queue_response(
                stream,
                200,
                "text/javascript; charset=utf-8",
                b"",
            )?;
        } else if method == "GET" && path == "/api/state" {
            let state = self
                .shared
                .lock()
                .map(|shared| shared.state_value())
                .unwrap_or_else(|_| json!({"schemaVersion": 1, "status": "unavailable"}));
            let bytes = serde_json::to_vec(&state).unwrap_or_else(|_| b"{}".to_vec());
            self.queue_response(stream, 200, "application/json", &bytes)?;
        } else if method == "POST" && path == "/api/media" {
            let queued = self.shared.lock().ok().is_some_and(|mut shared| {
                if shared.media_requests.len() >= 4 {
                    return false;
                }
                shared.media_requests.push_back(body.to_vec());
                true
            });
            let (status, response) = if queued {
                (202, br#"{"ok":true,"queued":true}"#.as_slice())
            } else {
                (409, br#"{"ok":false,"error":"media request queue is full"}"#.as_slice())
            };
            self.queue_response(stream, status, "application/json", response)?;
        } else if method == "POST" && path == "/api/location" {
            if let Err(error) = crate::dev_location::parse_location_update(body) {
                let response = serde_json::to_vec(&json!({"ok": false, "error": error.message}))
                    .unwrap_or_else(|_| br#"{"ok":false,"error":"invalid location"}"#.to_vec());
                self.queue_response(stream, 400, "application/json", &response)?;
            } else {
                let queued = self.shared.lock().ok().is_some_and(|mut shared| {
                    if shared.location_requests.len() >= 4 {
                        return false;
                    }
                    shared.location_requests.push_back(body.to_vec());
                    true
                });
                let (status, response) = if queued {
                    (202, br#"{"ok":true,"queued":true}"#.as_slice())
                } else {
                    (409, br#"{"ok":false,"error":"location request queue is full"}"#.as_slice())
                };
                self.queue_response(stream, status, "application/json", response)?;
            }
        } else if method == "POST" && path == "/api/network-status" {
            if let Err(error) = crate::dev_network_status::parse_network_status_update(body) {
                let response = serde_json::to_vec(&json!({"ok": false, "error": error.message}))
                    .unwrap_or_else(|_| {
                        br#"{"ok":false,"error":"invalid network status"}"#.to_vec()
                    });
                self.queue_response(stream, 400, "application/json", &response)?;
            } else {
                let queued = self.shared.lock().ok().is_some_and(|mut shared| {
                    if shared.network_status_requests.len() >= 4 {
                        return false;
                    }
                    shared.network_status_requests.push_back(body.to_vec());
                    true
                });
                let (status, response) = if queued {
                    (202, br#"{"ok":true,"queued":true}"#.as_slice())
                } else {
                    (
                        409,
                        br#"{"ok":false,"error":"network status request queue is full"}"#.as_slice(),
                    )
                };
                self.queue_response(stream, status, "application/json", response)?;
            }
        } else if method == "POST" && path == "/api/permission" {
            if let Err(error) = crate::dev_permission::parse_permission_update(body) {
                let response = serde_json::to_vec(&json!({"ok": false, "error": error.message}))
                    .unwrap_or_else(|_| br#"{"ok":false,"error":"invalid permission"}"#.to_vec());
                self.queue_response(stream, 400, "application/json", &response)?;
            } else {
                let queued = self.shared.lock().ok().is_some_and(|mut shared| {
                    if shared.permission_requests.len() >= 8 {
                        return false;
                    }
                    shared.permission_requests.push_back(body.to_vec());
                    true
                });
                let (status, response) = if queued {
                    (202, br#"{"ok":true,"queued":true}"#.as_slice())
                } else {
                    (
                        409,
                        br#"{"ok":false,"error":"permission request queue is full"}"#.as_slice(),
                    )
                };
                self.queue_response(stream, status, "application/json", response)?;
            }
        } else if method == "POST" && path == "/api/device" {
            if let Err(error) = crate::dev_device::parse_device_update(body) {
                let response = serde_json::to_vec(&json!({"ok": false, "error": error.message}))
                    .unwrap_or_else(|_| br#"{"ok":false,"error":"invalid device"}"#.to_vec());
                self.queue_response(stream, 400, "application/json", &response)?;
            } else {
                let queued = self.shared.lock().ok().is_some_and(|mut shared| {
                    if shared.device_requests.len() >= 4 {
                        return false;
                    }
                    shared.device_requests.push_back(body.to_vec());
                    true
                });
                let (status, response) = if queued {
                    (202, br#"{"ok":true,"queued":true}"#.as_slice())
                } else {
                    (
                        409,
                        br#"{"ok":false,"error":"device request queue is full"}"#.as_slice(),
                    )
                };
                self.queue_response(stream, status, "application/json", response)?;
            }
        } else if method == "POST" && path == "/api/clipboard" {
            if let Err(error) = crate::dev_clipboard::parse_clipboard_update(body) {
                let response = serde_json::to_vec(&json!({"ok": false, "error": error.message}))
                    .unwrap_or_else(|_| br#"{"ok":false,"error":"invalid clipboard"}"#.to_vec());
                self.queue_response(stream, 400, "application/json", &response)?;
            } else {
                let queued = self.shared.lock().ok().is_some_and(|mut shared| {
                    if shared.clipboard_requests.len() >= 4 {
                        return false;
                    }
                    shared.clipboard_requests.push_back(body.to_vec());
                    true
                });
                let (status, response) = if queued {
                    (202, br#"{"ok":true,"queued":true}"#.as_slice())
                } else {
                    (
                        409,
                        br#"{"ok":false,"error":"clipboard request queue is full"}"#.as_slice(),
                    )
                };
                self.queue_response(stream, status, "application/json", response)?;
            }
        } else if method == "POST" && path == "/api/choose-location" {
            if let Err(error) = crate::dev_choose_location::parse_choose_location_request(body) {
                let response = serde_json::to_vec(&json!({"ok": false, "error": error.message}))
                    .unwrap_or_else(|_| {
                        br#"{"ok":false,"error":"invalid choose location"}"#.to_vec()
                    });
                self.queue_response(stream, 400, "application/json", &response)?;
            } else {
                let queued = self.shared.lock().ok().is_some_and(|mut shared| {
                    if shared.choose_location_requests.len() >= 4 {
                        return false;
                    }
                    shared.choose_location_requests.push_back(body.to_vec());
                    true
                });
                let (status, response) = if queued {
                    (202, br#"{"ok":true,"queued":true}"#.as_slice())
                } else {
                    (
                        409,
                        br#"{"ok":false,"error":"choose location request queue is full"}"#.as_slice(),
                    )
                };
                self.queue_response(stream, status, "application/json", response)?;
            }
        } else if method == "POST" && path == "/api/scan" {
            let queued = self.shared.lock().ok().is_some_and(|mut shared| {
                if shared.scan_requests.len() >= 4 {
                    return false;
                }
                shared.scan_requests.push_back(body.to_vec());
                true
            });
            let (status, response) = if queued {
                (202, br#"{"ok":true,"queued":true}"#.as_slice())
            } else {
                (409, br#"{"ok":false,"error":"scan request queue is full"}"#.as_slice())
            };
            self.queue_response(stream, status, "application/json", response)?;
        } else if method == "GET" && path == "/api/presentation" {
            let value = self.handle().presentation();
            let bytes = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
            self.queue_response(stream, 200, "application/json", &bytes)?;
        } else if method == "GET" && path == "/api/preview" {
            let value = self
                .shared
                .lock()
                .map_err(|_| io::Error::other("Web surface unavailable"))?
                .preview
                .preview_value();
            self.queue_response(
                stream,
                200,
                "application/json",
                &serde_json::to_vec(&value).map_err(io::Error::other)?,
            )?;
        } else if method == "POST" && path == "/api/preview" {
            let bound = self
                .shared
                .lock()
                .map_err(|_| io::Error::other("Web surface unavailable"))?
                .preview
                .sse_binding_enabled;
            if bound {
                let result = self
                    .shared
                    .lock()
                    .map_err(|_| io::Error::other("Web surface unavailable"))?
                    .queue_bound_preview(body);
                let (status, value) = match result {
                    Ok(receipt) => (202, receipt),
                    Err(message) => (
                        409,
                        json!({"ok":false,"error":{"code":"ERR_CANCELLED","message":message}}),
                    ),
                };
                self.queue_response(
                    stream,
                    status,
                    "application/json",
                    &serde_json::to_vec(&value).map_err(io::Error::other)?,
                )?;
                return Ok(());
            }
            let parsed = serde_json::from_slice::<PreviewRequest>(body);
            let (status, value) = match parsed {
                Ok(request) => {
                    let receipt = json!({"queued":true,"requestId":request.request_id});
                    let result = self
                        .shared
                        .lock()
                        .map_err(|_| io::Error::other("Web surface unavailable"))?
                        .queue_preview(request);
                    match result {
                        Ok(()) => (202, receipt),
                        Err(message) => (
                            409,
                            json!({"ok":false,"error":{"code":"ERR_CANCELLED","message":message}}),
                        ),
                    }
                }
                Err(error) => (
                    400,
                    json!({"ok":false,"error":{"code":"ERR_PROTOCOL_VERSION","message":error.to_string()}}),
                ),
            };
            self.queue_response(
                stream,
                status,
                "application/json",
                &serde_json::to_vec(&value).map_err(io::Error::other)?,
            )?;
        } else if method == "POST" && path == "/api/presentation" {
            let parsed = serde_json::from_slice::<Value>(body);
            if let Ok(value) = &parsed {
                if let Err(message) = self.handle().validate_presentation_owner(value) {
                    self.queue_response(
                        stream,
                        409,
                        "application/json",
                        &serde_json::to_vec(
                            &json!({"ok":false,"error":{"code":"ERR_CANCELLED","message":message}}),
                        )
                        .map_err(io::Error::other)?,
                    )?;
                    return Ok(());
                }
            }
            let (status, response) = match parsed {
                Ok(value) if value.is_object() => {
                    let mut shared = self
                        .shared
                        .lock()
                        .map_err(|_| io::Error::other("presentation unavailable"))?;
                    let revision = shared
                        .presentation
                        .get("revision")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    if value.get("revision").and_then(Value::as_u64) != Some(revision) {
                        (
                            409,
                            json!({"ok":false,"error":{"code":"ERR_PRESENTATION_REVISION","message":"stale presentation revision"},"presentation":shared.presentation}),
                        )
                    } else if shared.presentation_requests.len() >= MAX_PRESENTATION_REQUESTS {
                        (
                            503,
                            json!({"ok":false,"error":{"code":"ERR_PRESENTATION_BUSY","message":"presentation queue full"}}),
                        )
                    } else {
                        let receipt = json!({"queued":true,"requestId":value.get("requestId"),"revision":revision});
                        shared.presentation_requests.push_back(value);
                        (202, receipt)
                    }
                }
                _ => (
                    400,
                    json!({"ok":false,"error":{"code":"ERR_PRESENTATION_CONFIG","message":"expected JSON object"}}),
                ),
            };
            let bytes = serde_json::to_vec(&response).unwrap_or_default();
            self.queue_response(stream, status, "application/json", &bytes)?;
        } else if method == "GET" && path == "/api/frame" {
            let bytes = self.shared.lock().ok().and_then(|shared| {
                if shared.dom.enabled {
                    return None;
                }
                shared
                    .frame
                    .as_ref()
                    .map(|frame| Arc::clone(&frame.response))
            });
            if let Some(bytes) = bytes {
                self.queue_shared_response_bytes(stream, bytes)?;
            } else {
                self.queue_response(stream, 404, "application/json", br#"{"error":"no frame"}"#)?;
            }
        } else if method == "GET" && path == "/api/snapshot" {
            if self.shared.lock().is_ok_and(|shared| shared.dom.enabled) {
                self.queue_response(stream, 409, "application/json", br#"{"ok":false,"error":{"code":"ERR_UNSUPPORTED_CAPABILITY","message":"DOM pixels belong to the browser; capture the browser preview. This endpoint does not rasterize a CPU substitute."}}"#)?;
                return Ok(());
            }
            if self.shared.lock().is_ok_and(|shared| {
                shared.render_frame.is_some() || !shared.renderer_assets.is_empty()
            }) {
                self.queue_response(stream, 409, "application/json", br#"{"ok":false,"error":{"code":"ERR_UNSUPPORTED_CAPABILITY","message":"CanvasKit pixels belong to the browser; capture the browser canvas or explicitly request browser snapshotEvidence for diagnostics. This endpoint does not rasterize a CPU substitute."}}"#)?;
                return Ok(());
            }
            let snapshot = self
                .shared
                .lock()
                .ok()
                .map(|shared| {
                    if let Some(frame) = &shared.frame {
                        let retained = shared
                            .retained_response_bytes
                            .iter()
                            .filter(|entry| entry.bytes.strong_count() > 0)
                            .map(|entry| entry.length)
                            .sum::<usize>();
                        bounded_snapshot_json(
                            &frame.snapshot,
                            retained.saturating_add(shared.live_frame_claim_bytes(None)),
                        )
                        .map(Some)
                    } else {
                        Ok(shared
                            .snapshot
                            .as_deref()
                            .and_then(|snapshot| serde_json::to_vec(snapshot).ok()))
                    }
                })
                .unwrap_or(Ok(None));
            match snapshot {
                Ok(Some(bytes)) => {
                    self.queue_response(stream, 200, "application/json", &bytes)?;
                }
                Err(()) => self.queue_response(stream,503,"application/json",br#"{"error":"legacy snapshot JSON exceeds frame cache budget; use /api/frame"}"#)?,
                Ok(None) => self.queue_response(
                    stream,
                    404,
                    "application/json",
                    br#"{"error":"no snapshot"}"#,
                )?,
            }
        } else if method == "GET" && path == "/api/events" {
            // EventSource reconnects include Last-Event-ID.  Supporting the
            // header here makes reload/diagnostic delivery reliable across a
            // browser refresh or a short-lived network interruption while
            // keeping a fresh connection from replaying an old event backlog.
            let header_cursor = header_value(headers, "last-event-id")
                .and_then(|value| value.trim().parse::<u64>().ok());
            let query_cursor =
                query_parameter(query, "since").and_then(|value| value.parse::<u64>().ok());
            self.start_sse_for_client(
                stream,
                header_cursor.or(query_cursor),
                query_parameter(query, "clientId"),
            )?;
            return Ok(());
        } else if method == "POST" && path == "/api/bridge" {
            if self.shared.lock().is_ok_and(|shared| shared.strict_raster) {
                self.queue_strict_raster_bridge(stream, body)?;
                return Ok(());
            }
            let queued = match QueuedBridgeRequest::parse(body) {
                Ok(request) => request,
                Err(message) => {
                    self.queue_response(stream,400,"application/json",&serde_json::to_vec(&json!({"ok":false,"error":{"code":"ERR_PROTOCOL_VERSION","message":message}})).map_err(io::Error::other)?)?;
                    return Ok(());
                }
            };
            if let Err(message) = self.handle().validate_preview_request(&queued) {
                self.queue_response(
                    stream,
                    409,
                    "application/json",
                    &serde_json::to_vec(
                        &json!({"ok":false,"error":{"code":"ERR_CANCELLED","message":message}}),
                    )
                    .map_err(io::Error::other)?,
                )?;
                return Ok(());
            }
            let current = self
                .shared
                .lock()
                .is_ok_and(|shared| shared.render_input_is_current(body));
            if !current {
                self.queue_response(stream, 409, "application/json",
                    br#"{"ok":false,"error":{"code":"ERR_CANCELLED","message":"input requires the current confirmed render presentation"}}"#)?;
                return Ok(());
            }
            let result = if let Some(handler) = self.local_bridge_handler.as_mut() {
                handler(body)
            } else if let Some(handler) = self.bridge_handler.as_mut() {
                handler(body)
            } else {
                let admitted = if let Ok(mut shared) = self.shared.lock() {
                    let retained: usize = shared
                        .bridge_requests
                        .iter()
                        .map(|entry| entry.request.body.len())
                        .sum();
                    if shared.bridge_requests.len() >= MAX_BRIDGE_REQUESTS
                        || retained.saturating_add(body.len()) > MAX_BRIDGE_QUEUE_BYTES
                    {
                        false
                    } else {
                        shared.bridge_requests.push_back(QueuedWebBridgeRequest {
                            request: queued,
                            strict: None,
                        });
                        shared.publish("bridge".into(), json!({"queued": true}));
                        true
                    }
                } else {
                    false
                };
                if !admitted {
                    self.queue_response(stream,503,"application/json",br#"{"ok":false,"error":{"code":"ERR_RENDER","message":"bridge queue budget exceeded"}}"#)?;
                    return Ok(());
                }
                Ok(br#"{"queued":true}"#.to_vec())
            };
            match result {
                Ok(bytes) => {
                    // A caller-provided handler is used by embedders that
                    // drive the simulator from their own loop. Mirror the
                    // queued bridge path by publishing its result to SSE as
                    // well, so a second surface (or an inspector tab) sees
                    // the same response even when the POST client is not the
                    // only observer. The handler contract returns JSON in
                    // normal use; retain a readable raw payload if an
                    // embedding adapter returns another byte representation.
                    if self.bridge_handler.is_some() || self.local_bridge_handler.is_some() {
                        let payload =
                            serde_json::from_slice::<Value>(&bytes).unwrap_or_else(|_| {
                                json!({
                                    "raw": String::from_utf8_lossy(&bytes).into_owned()
                                })
                            });
                        if let Ok(mut shared) = self.shared.lock() {
                            shared.publish("bridge".into(), payload);
                        }
                    }
                    self.queue_response(stream, 200, "application/json", &bytes)?
                }
                Err(error) => {
                    let payload = serde_json::to_vec(&json!({"ok": false, "error": error}))
                        .unwrap_or_else(|_| br#"{"ok":false}"#.to_vec());
                    if self.bridge_handler.is_some() || self.local_bridge_handler.is_some() {
                        if let Ok(mut shared) = self.shared.lock() {
                            shared.publish(
                                "bridge".into(),
                                serde_json::from_slice(&payload)
                                    .unwrap_or_else(|_| json!({"ok": false})),
                            );
                        }
                    }
                    self.queue_response(stream, 500, "application/json", &payload)?;
                }
            }
        } else {
            self.queue_response(stream, 404, "application/json", br#"{"error":"not found"}"#)?;
        }
        Ok(())
    }

    fn queue_response(
        &mut self,
        stream: &TcpStream,
        status: u16,
        content_type: &str,
        body: &[u8],
    ) -> io::Result<()> {
        let retained = self
            .shared
            .lock()
            .map(|mut shared| {
                shared
                    .retained_response_bytes
                    .retain(|entry| entry.bytes.strong_count() > 0);
                shared
                    .retained_response_bytes
                    .iter()
                    .map(|entry| entry.length)
                    .sum::<usize>()
                    + shared
                        .frame
                        .as_ref()
                        .map_or(0, |frame| frame.snapshot.pixels.capacity())
                    + shared.live_frame_claim_bytes(None)
            })
            .unwrap_or(MAX_RESPONSE_BYTES);
        let bytes = if body.len().saturating_add(retained).saturating_add(512) > MAX_RESPONSE_BYTES
        {
            // The small rejection response is bounded by the connection cap,
            // even when all available snapshot byte capacity is occupied.
            encode_response(
                503,
                "application/json",
                br#"{"error":"development response byte budget exceeded"}"#,
            )
        } else {
            encode_response(status, content_type, body)
        };
        if retained.saturating_add(bytes.len()) > MAX_RESPONSE_BYTES {
            // If even the small rejection cannot fit, close this connection
            // at the caller's request boundary without growing the queue.
            return Ok(());
        }
        self.queue_response_bytes(stream, bytes)
    }

    fn queue_options_response(&mut self, stream: &TcpStream) -> io::Result<()> {
        self.queue_response_bytes(
            stream,
            b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Last-Event-ID\r\nConnection: close\r\n\r\n".to_vec(),
        )
    }

    fn queue_response_bytes(&mut self, stream: &TcpStream, bytes: Vec<u8>) -> io::Result<()> {
        self.queue_shared_response_bytes(stream, Arc::new(bytes))
    }

    /// Keep encoded application bytes shared with the accepted/pending view.
    /// Only the small HTTP header is new; in-flight resources stay charged to
    /// the same weak ledger even after their presentation is retired.
    fn queue_shared_body(
        &mut self,
        stream: &TcpStream,
        status: u16,
        mime: &str,
        bytes: Arc<Vec<u8>>,
    ) -> io::Result<()> {
        let header = Arc::new(encode_response_header(status, mime, bytes.len()));
        {
            let mut shared = self
                .shared
                .lock()
                .map_err(|_| io::Error::other("Web surface unavailable"))?;
            let weak = Arc::downgrade(&bytes);
            let extra = if shared
                .retained_response_bytes
                .iter()
                .any(|entry| entry.bytes.ptr_eq(&weak))
            {
                0
            } else {
                bytes.capacity()
            };
            if shared
                .ensure_frame_capacity(extra, 0, header.capacity())
                .is_err()
            {
                drop(shared);
                return self.queue_response(
                    stream,
                    503,
                    "application/json",
                    br#"{"error":"development response byte budget exceeded"}"#,
                );
            }
            shared.track_response(&header);
            shared.track_response(&bytes);
        }
        let stream = stream.try_clone()?;
        stream.set_nonblocking(true)?;
        self.pending_responses.push(PendingResponse {
            stream,
            header: Some(header),
            header_offset: 0,
            body: ResponseBody::Shared(bytes),
            offset: 0,
            queued_at: Instant::now(),
        });
        Ok(())
    }

    fn queue_resource_body(
        &mut self,
        stream: &TcpStream,
        mime: &'static str,
        body: WebResourceBody,
        accepted_at: Instant,
    ) -> io::Result<()> {
        let header = Arc::new(resources::response_header(200, mime, body.bytes().len()));
        {
            let mut shared = self
                .shared
                .lock()
                .map_err(|_| io::Error::other("Web surface unavailable"))?;
            // Payload stays on its ORIGINAL artifact charge. Only this small
            // header joins the existing ordinary HTTP response accounting.
            if shared
                .ensure_frame_capacity(0, 0, header.capacity())
                .is_err()
            {
                drop(shared);
                drop(body);
                return self.queue_resource_error(
                    stream,
                    ResourceRequestError::Unavailable,
                    accepted_at,
                );
            }
            shared.track_response(&header);
        }
        let stream = stream.try_clone()?;
        stream.set_nonblocking(true)?;
        self.pending_responses.push(PendingResponse {
            stream,
            header: Some(header),
            header_offset: 0,
            body: body.into(),
            offset: 0,
            queued_at: accepted_at,
        });
        Ok(())
    }

    fn queue_resource_error(
        &mut self,
        stream: &TcpStream,
        error: ResourceRequestError,
        accepted_at: Instant,
    ) -> io::Result<()> {
        let body = error.body();
        let mut bytes = resources::response_header(error.status(), "application/json", body.len());
        bytes.extend_from_slice(body);
        {
            let mut shared = self
                .shared
                .lock()
                .map_err(|_| io::Error::other("Web surface unavailable"))?;
            if shared.ensure_frame_capacity(0, 0, bytes.len()).is_err() {
                // Even a bounded rejection cannot fit: close the connection.
                return Ok(());
            }
        }
        self.queue_shared_response_bytes_at(stream, Arc::new(bytes), accepted_at)
    }

    fn queue_shared_response_bytes(
        &mut self,
        stream: &TcpStream,
        bytes: Arc<Vec<u8>>,
    ) -> io::Result<()> {
        self.queue_shared_response_bytes_at(stream, bytes, Instant::now())
    }

    fn queue_shared_response_bytes_at(
        &mut self,
        stream: &TcpStream,
        bytes: Arc<Vec<u8>>,
        queued_at: Instant,
    ) -> io::Result<()> {
        let stream = stream.try_clone()?;
        stream.set_nonblocking(true)?;
        {
            let mut shared = self
                .shared
                .lock()
                .map_err(|_| io::Error::other("Web surface unavailable"))?;
            shared
                .retained_response_bytes
                .retain(|entry| entry.bytes.strong_count() > 0);
            let weak = Arc::downgrade(&bytes);
            if !shared
                .retained_response_bytes
                .iter()
                .any(|entry| entry.bytes.ptr_eq(&weak))
            {
                if shared
                    .ensure_frame_capacity(bytes.capacity(), 0, 0)
                    .is_err()
                {
                    // Revalidate after encoding: another publisher may have
                    // reserved capacity since the ordinary response preflight.
                    return Ok(());
                }
                shared
                    .retained_response_bytes
                    .try_reserve(1)
                    .map_err(|_| io::Error::other("Web response ledger allocation failed"))?;
                shared.retained_response_bytes.push(RetainedResponseBytes {
                    bytes: weak,
                    length: bytes.capacity(),
                });
            }
        }

        self.pending_responses.push(PendingResponse {
            stream,
            header: None,
            header_offset: 0,
            body: ResponseBody::Shared(bytes),
            offset: 0,
            queued_at,
        });
        Ok(())
    }

    fn flush_responses(&mut self) {
        // A per-client byte budget is a fairness quantum, not a reason to
        // revisit the entire runtime before writing the next chunk. Drain
        // multiple round-robin turns while sockets make progress, bounded by
        // a short wall-clock slice so timers, SSE and shutdown remain live.
        let deadline = Instant::now() + RESPONSE_DRAIN_TIME;
        let mut pending: VecDeque<_> = std::mem::take(&mut self.pending_responses).into();
        let mut remaining_in_round = pending.len();
        let mut round_progress = false;
        while !pending.is_empty() && Instant::now() < deadline {
            let mut response = pending.pop_front().expect("nonempty response queue");
            let mut retain = response.queued_at.elapsed() < HTTP_DEADLINE;
            let mut budget = RESPONSE_WRITE_BUDGET;
            while retain
                && (response
                    .header
                    .as_ref()
                    .is_some_and(|header| response.header_offset < header.len())
                    || response.offset < response.body.bytes().len())
                && budget > 0
                && Instant::now() < deadline
            {
                let writing_header = response
                    .header
                    .as_ref()
                    .is_some_and(|header| response.header_offset < header.len());
                let (bytes, offset) = if writing_header {
                    (
                        response.header.as_ref().expect("pending header").as_slice(),
                        response.header_offset,
                    )
                } else {
                    (response.body.bytes(), response.offset)
                };
                let end = bytes.len().min(offset + budget);
                match response.stream.write(&bytes[offset..end]) {
                    Ok(0) => {
                        retain = false;
                    }
                    Ok(written) => {
                        if writing_header {
                            response.header_offset += written;
                        } else {
                            response.offset += written;
                        }
                        budget -= written;
                        round_progress = true;
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::WouldBlock | ErrorKind::Interrupted
                        ) =>
                    {
                        break
                    }
                    Err(_) => {
                        retain = false;
                    }
                }
            }
            if retain
                && (response.offset < response.body.bytes().len()
                    || response
                        .header
                        .as_ref()
                        .is_some_and(|header| response.header_offset < header.len()))
            {
                pending.push_back(response);
            }
            remaining_in_round -= 1;
            if remaining_in_round == 0 {
                if !round_progress {
                    break;
                }
                remaining_in_round = pending.len();
                round_progress = false;
            }
        }
        // Preserve round-robin order across time slices, including a slice
        // that ends midway through a round. Slow readers are tried once per
        // round and cannot occupy the loop by repeatedly returning WouldBlock.
        self.pending_responses = pending.into();
    }

    #[cfg(test)]
    fn start_sse(
        &mut self,
        stream: &mut TcpStream,
        requested_cursor: Option<u64>,
    ) -> io::Result<()> {
        self.start_sse_for_client(stream, requested_cursor, None)
    }

}

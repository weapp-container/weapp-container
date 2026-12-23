impl WebSurface {
    pub fn configure_canvaskit_assets(&mut self, root: &Path) -> io::Result<()> {
        let root = root.canonicalize()?;
        let pins: Value = serde_json::from_str(RENDERER_PINS).map_err(io::Error::other)?;
        let pins = renderer_asset_pins(&pins)?;
        let mut assets = BTreeMap::new();
        let mut descriptors = BTreeMap::new();
        let mut total = 0_usize;
        for (key, pin) in pins {
            let relative = renderer_pin_relative_path(pin)
                .ok_or_else(|| io::Error::other("invalid pinned renderer path"))?;
            let path = root.join(relative);
            let metadata = path.symlink_metadata()?;
            let size = pin["size"]
                .as_u64()
                .ok_or_else(|| io::Error::other("invalid pinned renderer size"))?;
            if !metadata.is_file()
                || metadata.len() != size
                || !path.canonicalize()?.starts_with(&root)
            {
                return Err(io::Error::other(format!(
                    "ERR_RENDER: invalid pinned renderer input {key}"
                )));
            }
            total = total.saturating_add(size as usize);
            if total > MAX_RENDERER_ASSET_BYTES {
                return Err(io::Error::other(
                    "ERR_RENDER: renderer asset budget exceeded",
                ));
            }
            let bytes = std::fs::read(&path)?;
            let hash = container_ir::hex_digest(&bytes);
            if Some(hash.as_str()) != pin["sha256"].as_str() {
                return Err(io::Error::other(format!(
                    "ERR_RENDER: pinned renderer integrity mismatch: {key}"
                )));
            }
            let url = format!("/renderer-assets/{relative}");
            let content_type = match key.as_str() {
                "javascript" => "text/javascript; charset=utf-8",
                "wasm" => "application/wasm",
                "font" => "font/ttf",
                "package" => "application/json",
                _ => "text/plain; charset=utf-8",
            };
            assets.insert(
                url.clone(),
                Arc::new(encode_response(200, content_type, &bytes)),
            );
            descriptors.insert(key.as_str(), renderer_pin_descriptor(pin, url));
        }
        let expected = json!({"schemaVersion":1,"renderer":"canvaskit","fallback":"error",
            "canvaskit":{"version":"0.42.0","variant":"full","javascript":descriptors["javascript"],
                "wasm":descriptors["wasm"],"license":descriptors["license"],"package":descriptors["package"]},
            "font":{"binary":descriptors["font"],"license":descriptors["fontLicense"]}});
        let config_path = root.join("runtime-config.json");
        if !config_path.symlink_metadata()?.is_file() || config_path.metadata()?.len() > 16 * 1024 {
            return Err(io::Error::other(
                "ERR_RENDER: invalid renderer configuration file",
            ));
        }
        let config: Value =
            serde_json::from_slice(&std::fs::read(config_path)?).map_err(io::Error::other)?;
        if config != expected {
            return Err(io::Error::other(
                "ERR_RENDER: renderer configuration differs from pinned dependencies",
            ));
        }
        assets.insert(
            "/api/renderer-config".into(),
            Arc::new(encode_response(
                200,
                "application/json",
                &serde_json::to_vec(&expected).map_err(io::Error::other)?,
            )),
        );
        self.shared
            .lock()
            .map_err(|_| io::Error::other("Web surface unavailable"))?
            .renderer_assets = assets;
        Ok(())
    }

    /// Bind a local development server. Pass port `0` to let the OS choose a
    /// free port (especially useful for integration tests).
    pub fn bind(host: IpAddr, port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::new(host, port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        Ok(Self {
            listener,
            addr,
            instance_identity: Arc::new(()),
            shared: Arc::new(Mutex::new(Shared::default())),
            clients: Vec::new(),
            pending_requests: Vec::new(),
            pending_resource_requests: VecDeque::new(),
            pending_control_requests: VecDeque::new(),
            pending_responses: Vec::new(),
            resource_only: false,
            control_auth: None,
            browser_dev_app: None,
            accepting: true,
            has_accepted: false,
            bridge_handler: None,
            local_bridge_handler: None,
            #[cfg(not(windows))]
            readiness: mio::Poll::new()?,
            #[cfg(not(windows))]
            ready_events: mio::Events::with_capacity(MAX_HTTP_CONNECTIONS + 1),
        })
    }

    /// Bind an opt-in immutable resource transport. No simulator UI, bridge,
    /// SSE, control mutation, browser bootstrap or runtime is enabled. Only
    /// canonical runtime/pack/site GETs are queued for the existing owner's
    /// synchronous resolution through [`Self::resolve_resource_requests`].
    /// Drive each event-loop turn as `poll -> resolve_resource_requests -> wait`;
    /// unresolved owner work makes `wait` return immediately.
    pub fn bind_resource_only(host: IpAddr, port: u16) -> io::Result<Self> {
        let mut surface = Self::bind(host, port)?;
        surface.resource_only = true;
        Ok(surface)
    }

    pub fn localhost(port: u16) -> io::Result<Self> {
        Self::bind(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), port)
    }

    /// Resolve queued resource identities on the supervisor's owner lane.
    /// The callback must only match retained identities and borrow captured
    /// memory from the original stores; it must not stage, pack or read files.
    /// No token/body can outlive this surface through a shared handle queue.
    /// Return the number of non-expired requests submitted to the resolver.
    pub fn resolve_resource_requests(
        &mut self,
        mut resolve: impl FnMut(&WebResourceTarget) -> WebResourceResolution,
    ) -> io::Result<usize> {
        let mut resolved = 0;
        while let Some(request) = self.pending_resource_requests.pop_front() {
            if request.accepted_at.elapsed() >= HTTP_DEADLINE {
                continue;
            }
            let resolution = resolve(&request.target);
            resolved += 1;
            // Owner lookup is synchronous, but even an unexpectedly slow
            // callback cannot refresh the request's original deadline.
            if request.accepted_at.elapsed() >= HTTP_DEADLINE {
                drop(resolution);
                continue;
            }
            let result = match resolution {
                WebResourceResolution::Found(body) if request.target.accepts(&body) => self
                    .queue_resource_body(
                        &request.stream,
                        request.target.content_type(),
                        body,
                        request.accepted_at,
                    ),
                WebResourceResolution::Found(body) => {
                    drop(body);
                    self.queue_resource_error(
                        &request.stream,
                        ResourceRequestError::Unavailable,
                        request.accepted_at,
                    )
                }
                WebResourceResolution::Unavailable => self.queue_resource_error(
                    &request.stream,
                    ResourceRequestError::Unavailable,
                    request.accepted_at,
                ),
                WebResourceResolution::NotFound => self.queue_resource_error(
                    &request.stream,
                    ResourceRequestError::NotFound,
                    request.accepted_at,
                ),
                WebResourceResolution::Denied => self.queue_resource_error(
                    &request.stream,
                    ResourceRequestError::Denied,
                    request.accepted_at,
                ),
            };
            match result {
                Err(error) if is_client_disconnect(&error) => {}
                Err(error) => return Err(error),
                Ok(()) => {}
            }
        }
        Ok(resolved)
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// A non-owning identity for this surface's lifetime, unaffected by moves.
    /// Rebinding the same address creates a distinct identity; keeping this
    /// Weak cannot keep the listener, shared queues or resource borrowers alive.
    pub(crate) fn instance_identity(&self) -> Weak<()> {
        Arc::downgrade(&self.instance_identity)
    }

    pub fn url(&self) -> String {
        // `IpAddr::to_string()` omits the brackets required by an IPv6 URL.
        // Keep the printed endpoint usable when callers bind `--host ::1` or
        // another IPv6 address; the default IPv4 URL remains unchanged.
        format!("http://{}/", self.addr)
    }

    pub fn handle(&self) -> WebSurfaceHandle {
        WebSurfaceHandle {
            shared: self.shared.clone(),
        }
    }

    pub fn set_bridge_handler(&mut self, handler: BridgeHandler) {
        self.bridge_handler = Some(handler);
    }

    /// Install a bridge callback that is invoked on the same thread as
    /// [`Self::poll`]. This is intended for thread-affine runtimes and keeps
    /// the callback within the host event loop's ownership boundary.
    pub fn set_local_bridge_handler(&mut self, handler: LocalBridgeHandler) {
        self.local_bridge_handler = Some(handler);
    }

    /// Decide admission at the accepted-stream boundary. Expiration and
    /// response progress belong to the surrounding poll, not this decision.
    fn admit_http_stream(&mut self, stream: TcpStream) -> io::Result<bool> {
        self.has_accepted = true;
        if self.pending_requests.len()
            + self.pending_resource_requests.len()
            + self.pending_control_requests.len()
            + self.pending_responses.len()
            + self.clients.len()
            >= MAX_HTTP_CONNECTIONS
        {
            return Ok(false);
        }
        stream.set_nonblocking(true)?;
        // Whole-frame bodies can end with a short TCP segment, and SSE sends
        // small notices. Cloned response/SSE sockets inherit this setting.
        stream.set_nodelay(true)?;
        self.pending_requests.push(PendingRequest {
            stream,
            buffer: Vec::with_capacity(if self.control_auth.is_some() {
                control::MAX_CONTROL_WIRE_BYTES
            } else {
                4096
            }),
            accepted_at: Instant::now(),
        });
        Ok(true)
    }

    /// Process all currently readable connections and flush SSE events.
    /// Call this from the supervisor loop; it never blocks on network I/O.
    pub fn poll(&mut self) -> io::Result<usize> {
        let mut processed = 0;
        self.pending_resource_requests
            .retain(|request| request.accepted_at.elapsed() < HTTP_DEADLINE);
        self.pending_control_requests
            .retain(|request| request.accepted_at.elapsed() < HTTP_DEADLINE);
        // Bound admission work even if another process continuously connects.
        for _ in 0..MAX_HTTP_CONNECTIONS {
            if !self.accepting {
                break;
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if self.admit_http_stream(stream)? {
                        processed += 1;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::Interrupted
                            | ErrorKind::ConnectionAborted
                            | ErrorKind::ConnectionReset
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            }
        }
        self.process_pending_requests()?;
        self.flush_responses();
        self.flush_events();
        Ok(processed)
    }

    /// Sleep until socket readiness or the next runtime deadline. Each socket
    /// gets a bounded write turn in `poll`; a writable large response wakes the
    /// next turn immediately instead of paying a fixed frame interval per chunk.
    pub fn wait(&mut self, timeout: Duration) -> io::Result<()> {
        // These sockets await synchronous owner work, not a writable event.
        // Let the caller resolve/expire them before waiting for network I/O.
        if !self.pending_resource_requests.is_empty()
            || !self.pending_control_requests.is_empty()
            || self.shared.lock().is_ok_and(|shared| {
                shared.preview.sse_binding_enabled && !shared.preview.requests.is_empty()
            })
        {
            return Ok(());
        }
        self.wait_for_socket_readiness(timeout)
    }

    #[cfg(not(windows))]
    fn wait_for_socket_readiness(&mut self, timeout: Duration) -> io::Result<()> {
        use mio::{Interest, Token};
        let mut listener = mio::net::TcpListener::from_std(self.listener.try_clone()?);
        if self.accepting {
            self.readiness
                .registry()
                .register(&mut listener, Token(0), Interest::READABLE)?;
        }
        let mut sources = Vec::new();
        let streams = self
            .pending_requests
            .iter()
            .map(|request| (&request.stream, Interest::READABLE))
            .chain(
                self.pending_responses
                    .iter()
                    .map(|response| (&response.stream, Interest::WRITABLE)),
            )
            .chain(self.clients.iter().map(|client| {
                (
                    &client.stream,
                    if client.pending.is_empty() {
                        Interest::READABLE
                    } else {
                        Interest::READABLE | Interest::WRITABLE
                    },
                )
            }));
        for (index, (stream, interest)) in streams.enumerate() {
            let mut source = mio::net::TcpStream::from_std(stream.try_clone()?);
            self.readiness
                .registry()
                .register(&mut source, Token(index + 1), interest)?;
            sources.push(source);
        }
        let result = self.readiness.poll(&mut self.ready_events, Some(timeout));
        // Explicit deregistration is necessary on readiness systems that
        // associate registrations with an open file description (dup sockets).
        if self.accepting {
            let _ = self.readiness.registry().deregister(&mut listener);
        }
        for source in &mut sources {
            let _ = self.readiness.registry().deregister(source);
        }
        match result {
            Err(error) if error.kind() == ErrorKind::Interrupted => Ok(()),
            result => result,
        }
    }

    fn process_pending_requests(&mut self) -> io::Result<()> {
        // An accepted nonblocking socket may not have received the request
        // bytes yet. Keep it across polls instead of dropping it on the first
        // WouldBlock; dropping here races with clients under load and causes
        // intermittent ECONNRESET responses (especially for SSE).
        let pending = std::mem::take(&mut self.pending_requests);
        for request in pending {
            match self.process_request(request) {
                Ok(Some(request)) => self.pending_requests.push(request),
                Ok(None) => {}
                // A browser may cancel a snapshot fetch or close its tab
                // after receiving only part of a response. All HTTP routes
                // share this connection boundary: losing that socket must
                // not stop the development supervisor or another client.
                Err(error) if is_client_disconnect(&error) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn process_request(
        &mut self,
        mut request: PendingRequest,
    ) -> io::Result<Option<PendingRequest>> {
        if request.accepted_at.elapsed() >= HTTP_DEADLINE {
            return Ok(None);
        }
        let mut complete = None;
        let mut closed = false;
        let mut too_large = false;
        let mut chunk = [0_u8; 8192];
        let request_limit = if self.resource_only {
            if self.control_auth.is_some() {
                control::MAX_CONTROL_WIRE_BYTES
            } else {
                resources::MAX_RESOURCE_HEADER_BYTES
            }
        } else {
            MAX_REQUEST_BYTES
        };
        loop {
            match request.stream.read(&mut chunk) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(read) => {
                    if request.buffer.len().saturating_add(read) > request_limit {
                        too_large = true;
                        break;
                    }
                    request.buffer.extend_from_slice(&chunk[..read]);
                    // Reserve the control namespace before all legacy framing,
                    // OPTIONS and wildcard-CORS handling, even when disabled.
                    if control::is_control_namespace(&request.buffer)
                        && !(self.browser_dev_app.is_some()
                            && dev_app::is_dev_namespace(&request.buffer))
                    {
                        return self.process_control_request(request);
                    }
                    if self.resource_only
                        && request.buffer.len() >= resources::MAX_RESOURCE_HEADER_BYTES
                        && find_bytes(&request.buffer, b"\r\n\r\n").is_none()
                    {
                        too_large = true;
                        break;
                    }
                    if let Some(header_end) = find_bytes(&request.buffer, b"\r\n\r\n") {
                        let header_len = header_end + 4;
                        if self.resource_only {
                            // Strict GET framing is checked against the raw
                            // header and every already-received trailing byte.
                            // Never consult the legacy Content-Length parser.
                            complete = Some((header_end, 0));
                            break;
                        }
                        let content_length = parse_content_length(&request.buffer[..header_end]);
                        if content_length > MAX_REQUEST_BYTES
                            || header_len.saturating_add(content_length) > MAX_REQUEST_BYTES
                        {
                            too_large = true;
                            break;
                        }
                        if request.buffer.len() >= header_len + content_length {
                            complete = Some((header_end, content_length));
                            break;
                        }
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }

        if too_large {
            if self.resource_only {
                self.queue_resource_error(
                    &request.stream,
                    ResourceRequestError::TooLarge,
                    request.accepted_at,
                )?;
            } else {
                self.queue_response(
                    &request.stream,
                    413,
                    "application/json",
                    br#"{"error":"request too large"}"#,
                )?;
            }
        } else if let Some((header_end, content_length)) = complete {
            if self.resource_only {
                let headers = &request.buffer[..header_end];
                let trailing = request.buffer.len() - header_end - 4;
                let target = if let Some(app) = &self.browser_dev_app {
                    match resources::parse_get_request(headers, trailing) {
                        Ok(get)
                            if self
                                .control_auth
                                .as_ref()
                                .is_some_and(|auth| auth.matches_dev_app_host(get.host)) =>
                        {
                            if let Some(bytes) = app.response(get.target) {
                                self.queue_shared_response_bytes_at(
                                    &request.stream,
                                    bytes,
                                    request.accepted_at,
                                )?;
                                return Ok(None);
                            }
                            resources::parse_target(get.target)
                        }
                        Ok(_) => Err(ResourceRequestError::Denied),
                        Err(error) => Err(error),
                    }
                } else {
                    resources::parse_request(headers, trailing)
                };
                match target {
                    Ok(target) => {
                        self.pending_resource_requests
                            .push_back(PendingResourceRequest {
                                stream: request.stream,
                                target,
                                accepted_at: request.accepted_at,
                            });
                    }
                    Err(error) => {
                        self.queue_resource_error(&request.stream, error, request.accepted_at)?
                    }
                }
                return Ok(None);
            }
            let header = request.buffer[..header_end].to_vec();
            let body_start = header_end + 4;
            let body = request.buffer[body_start..body_start + content_length].to_vec();
            self.route_request(&mut request.stream, &header, &body)?;
        } else if !closed {
            return Ok(Some(request));
        }
        Ok(None)
    }
}

fn renderer_asset_pins(pins: &Value) -> io::Result<&serde_json::Map<String, Value>> {
    let object = pins
        .as_object()
        .ok_or_else(|| io::Error::other("invalid renderer pins"))?;
    let assets = object
        .get("assets")
        .and_then(Value::as_object)
        .unwrap_or(object);
    if assets.is_empty() {
        return Err(io::Error::other(
            "ERR_RENDER: no audited renderer assets are bundled",
        ));
    }
    Ok(assets)
}

fn renderer_pin_relative_path(pin: &Value) -> Option<&str> {
    pin.get("url")
        .and_then(Value::as_str)
        .or_else(|| pin.get("path").and_then(Value::as_str))
        .filter(|path| {
            !path.is_empty()
                && !path.starts_with('/')
                && !path.split('/').any(|part| part.is_empty() || part == "..")
        })
}

fn renderer_pin_descriptor(pin: &Value, served_url: String) -> Value {
    if pin.get("url").and_then(Value::as_str).is_none() {
        json!({
            "url": served_url,
            "sha256": pin.get("sha256").cloned().unwrap_or(Value::Null),
            "size": pin.get("size").cloned().unwrap_or(Value::Null),
        })
    } else {
        let mut descriptor = pin.clone();
        descriptor["url"] = json!(served_url);
        descriptor
    }
}

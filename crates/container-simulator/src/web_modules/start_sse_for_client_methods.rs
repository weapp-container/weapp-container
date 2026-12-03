impl WebSurface {
    fn start_sse_for_client(
        &mut self,
        stream: &mut TcpStream,
        requested_cursor: Option<u64>,
        client_id: Option<&str>,
    ) -> io::Result<()> {
        self.clients.retain(SseClient::is_connected);
        if self.clients.len() >= MAX_SSE_CLIENTS {
            return self.queue_response(
                stream,
                503,
                "application/json",
                br#"{"error":"too many event stream clients"}"#,
            );
        }
        let latest = self
            .shared
            .lock()
            .map(|shared| shared.next_event_id.saturating_sub(1))
            .unwrap_or(0);
        // With no replay request, begin at the current tail.  A reconnecting
        // client can opt into retained events with Last-Event-ID or `since`.
        let cursor = requested_cursor.unwrap_or(latest);
        let client_stream = stream.try_clone()?;
        client_stream.set_nonblocking(true)?;
        self.clients.try_reserve(1).map_err(io::Error::other)?;
        let (bound, strict) = {
            let shared = self
                .shared
                .lock()
                .map_err(|_| io::Error::other("Web surface unavailable"))?;
            (shared.preview.sse_binding_enabled, shared.strict_raster)
        };
        let binding = if bound {
            let Some(client_id) = client_id else {
                if strict {
                    return self.queue_response(stream,400,"application/json",
                    br#"{"ok":false,"error":{"code":"ERR_PROTOCOL_VERSION","message":"strict Raster SSE requires clientId"}}"#);
                }
                return self.queue_response(
                    stream,
                    400,
                    "application/json",
                    br#"{"error":"bound SSE requires clientId"}"#,
                );
            };
            match self.reserve_sse_connection(client_id) {
                Ok(binding) => Some(binding),
                Err(message) if strict => {
                    let code = strict_raster::error_code(&message);
                    let status = if code == "ERR_PROTOCOL_VERSION" {
                        400
                    } else {
                        503
                    };
                    return self.queue_response(
                        stream,
                        status,
                        "application/json",
                        &serde_json::to_vec(
                            &json!({"ok":false,"error":{"code":code,"message":message}}),
                        )
                        .map_err(io::Error::other)?,
                    );
                }
                Err(message) => {
                    return self.queue_response(
                        stream,
                        503,
                        "application/json",
                        &serde_json::to_vec(&json!({"error":message})).map_err(io::Error::other)?,
                    )
                }
            }
        } else {
            None
        };
        let mut pending = VecDeque::from([SsePending {
            id: cursor,
            bytes: Arc::from(&b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nAccess-Control-Allow-Origin: *\r\n\r\n"[..]),
            offset:0,
        }]);
        if let Some(binding) = &binding {
            pending.push_back(SsePending {
                id: cursor,
                bytes: Arc::from(binding.init_wire()),
                offset: 0,
            });
        }
        self.clients.push(SseClient {
            stream: client_stream,
            cursor,
            // The SSE handshake follows the same partial-write rules as
            // event bodies. No accepted socket is switched to blocking mode.
            pending,
            binding,
        });
        Ok(())
    }

    fn flush_events(&mut self) {
        let events = self.shared.lock().ok().map(|shared| shared.events.clone());
        let Some(events) = events else {
            self.clients.clear();
            return;
        };
        self.clients.retain_mut(|client| {
            if !client.is_connected() {
                return false;
            }
            // Share the byte-bounded replay buffer between clients, rather
            // than serializing a second copy per connection. A slow client
            // retains at most one bounded batch; snapshot bytes never enter
            // this queue, and the connection count is limited at admission.
            client.queue_events(&events);

            let mut budget = RESPONSE_WRITE_BUDGET;
            while let Some(pending) = client.pending.front_mut() {
                if budget == 0 {
                    break;
                }
                let end = pending.bytes.len().min(pending.offset + budget);
                match client.stream.write(&pending.bytes[pending.offset..end]) {
                    Ok(0) => return false,
                    Ok(written) => {
                        pending.offset += written;
                        budget -= written;
                        if pending.offset == pending.bytes.len() {
                            let id = pending.id;
                            client.pending.pop_front();
                            client.cursor = id;
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => return false,
                }
            }
            true
        });
    }

}

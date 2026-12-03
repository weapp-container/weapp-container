use super::*;

impl SandboxProvider {
    pub(super) fn network_response(&self, name: &str, url: &str, method: &str) -> Value {
        let seeded = self.responses.get(url);
        // A seeded object with response metadata is treated as a complete
        // deterministic response. A plain value remains the response body,
        // preserving the original `with_response(url, value)` contract.
        let metadata = seeded.and_then(Value::as_object).filter(|object| {
            object.contains_key("statusCode")
                || object.contains_key("status_code")
                || object.contains_key("header")
                || object.contains_key("cookies")
                || object.contains_key("data")
                || object.contains_key("errMsg")
        });
        let status_code = metadata
            .and_then(|object| {
                object
                    .get("statusCode")
                    .or_else(|| object.get("status_code"))
            })
            .and_then(Value::as_u64)
            .unwrap_or(200);
        let header = metadata
            .and_then(|object| object.get("header"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let cookies = metadata
            .and_then(|object| object.get("cookies"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        let data = metadata
            .and_then(|object| object.get("data"))
            .cloned()
            .or_else(|| seeded.cloned())
            .unwrap_or_else(|| {
                json!({
                    "url": url,
                    "method": method,
                })
            });
        let public_name = name.strip_prefix("wx.").unwrap_or(name);
        let err_msg = metadata
            .and_then(|object| object.get("errMsg"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{public_name}:ok"));
        json!({
            "statusCode": status_code,
            "header": header,
            "cookies": cookies,
            "data": data,
            "errMsg": err_msg,
        })
    }

    /// Match the simulator's request method normalization.  The public
    /// runtime treats an omitted or empty method as GET and compares methods
    /// case-insensitively after trimming surrounding whitespace.  Keeping the
    /// normalized value in the deterministic response also gives fixtures a
    /// stable way to observe the same request semantics across engines.
    pub(super) fn request_method(payload: &Map<String, Value>) -> Result<String, ProviderError> {
        let Some(value) = payload.get("method") else {
            return Ok("GET".to_owned());
        };
        let Some(value) = value.as_str() else {
            return Err(ProviderError::invalid("wx.request method must be a string"));
        };
        let method = value.trim();
        if method.is_empty() {
            return Ok("GET".to_owned());
        }
        Ok(method.to_ascii_uppercase())
    }

    pub(super) fn upload_data_string(value: Option<&Value>) -> String {
        match value {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(value)) => value.clone(),
            Some(Value::Bool(value)) => value.to_string(),
            Some(Value::Number(value)) => value.to_string(),
            // The simulator uses JavaScript String(value): arrays join with
            // commas and plain objects become "[object Object]".
            Some(Value::Array(values)) => values
                .iter()
                .map(|value| Self::upload_data_string(Some(value)))
                .collect::<Vec<_>>()
                .join(","),
            Some(Value::Object(_)) => "[object Object]".to_owned(),
        }
    }

    pub(super) fn upload_response(&self, url: &str) -> Value {
        let response = self.network_response("wx.uploadFile", url, "POST");
        let object = response.as_object();
        json!({
            "data": Self::upload_data_string(object.and_then(|value| value.get("data"))),
            "errMsg": object
                .and_then(|value| value.get("errMsg"))
                .and_then(Value::as_str)
                .unwrap_or("uploadFile:ok"),
            "statusCode": object
                .and_then(|value| value.get("statusCode"))
                .and_then(Value::as_u64)
                .unwrap_or(200),
        })
    }

    pub(super) fn download_response(response: &Value, temp_file_path: String) -> Value {
        let object = response.as_object();
        json!({
            "errMsg": object
                .and_then(|value| value.get("errMsg"))
                .and_then(Value::as_str)
                .unwrap_or("downloadFile:ok"),
            "statusCode": object
                .and_then(|value| value.get("statusCode"))
                .and_then(Value::as_u64)
                .unwrap_or(200),
            "tempFilePath": temp_file_path,
        })
    }

    pub(super) fn network_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_network_context(name, payload, context)?;
        let url = payload
            .get("url")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
            .ok_or_else(|| ProviderError::invalid(format!("{name} requires url")))?;
        if url.starts_with("timeout:") {
            return Err(ProviderError::timeout(format!("{name}:fail timeout")));
        }
        if url.starts_with("deny:") {
            return Err(ProviderError::permission("network"));
        }
        let method = Self::request_method(payload)?;
        match name {
            "wx.request" => Ok(self.network_response(name, url, &method)),
            "wx.uploadFile" => {
                let file_path = payload
                    .get("filePath")
                    .and_then(Value::as_str)
                    .filter(|path| !path.is_empty())
                    .map(normalize_path)
                    .ok_or_else(|| ProviderError::invalid("wx.uploadFile requires filePath"))?;
                let field_name = payload
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .ok_or_else(|| ProviderError::invalid("wx.uploadFile requires name"))?;
                let bytes = self.files.get(&file_path).ok_or_else(|| {
                    ProviderError::invalid(format!("wx.uploadFile file not found: {file_path}"))
                })?;
                // Keep the local variables above as validation inputs only;
                // wx.uploadFile's success result intentionally exposes no
                // request metadata such as the form name, path, or byte
                // count.  Those fields belong in host diagnostics, not the
                // public callback result.
                let _ = (field_name, bytes);
                Ok(self.upload_response(url))
            }
            "wx.downloadFile" => {
                let response = self.network_response(name, url, &method);
                let bytes = response_body_bytes(response.get("data"));
                let temp_file_path = if let Some(file_path) = payload
                    .get("filePath")
                    .and_then(Value::as_str)
                    .filter(|path| !path.is_empty())
                {
                    normalize_path(file_path)
                } else {
                    format!("temp/{}", container_ir::hex_digest(&bytes))
                };
                self.files.insert(temp_file_path.clone(), bytes);
                Ok(Self::download_response(&response, temp_file_path))
            }
            _ => Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: format!("provider {name} is not implemented"),
                retryable: false,
            }),
        }
    }

    /// Execute one WebSocket task operation.  The deterministic provider
    /// opens a virtual socket immediately and records outbound payloads; no
    /// network is contacted.  This gives both engines stable connection,
    /// send and close semantics while native hosts can replace only transport
    /// and inbound message delivery.
    pub(super) fn socket_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context(name, payload, context)?;
        if !self.network_permitted() {
            return Err(ProviderError::permission("network"));
        }
        if name == "wx.connectSocket" {
            let url = payload
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .ok_or_else(|| ProviderError::invalid("wx.connectSocket requires url"))?;
            if !(url.starts_with("ws://") || url.starts_with("wss://")) {
                return Err(ProviderError::invalid(
                    "wx.connectSocket url must use ws:// or wss://",
                ));
            }
            let protocols = match payload.get("protocols") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(values)) => values
                    .iter()
                    .map(|value| {
                        value.as_str().map(str::to_owned).ok_or_else(|| {
                            ProviderError::invalid(
                                "wx.connectSocket protocols must contain strings",
                            )
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                Some(_) => {
                    return Err(ProviderError::invalid(
                        "wx.connectSocket protocols must be an array",
                    ))
                }
            };
            self.next_socket_id = self.next_socket_id.saturating_add(1);
            let socket_id = format!("socket-{}", self.next_socket_id);
            self.sockets.insert(
                socket_id.clone(),
                SocketState::new(socket_id.clone(), url.to_owned(), protocols),
            );
            return Ok(json!({
                "socketId": socket_id,
                "readyState": "OPEN",
                "errMsg": "connectSocket:ok",
            }));
        }

        let socket_id = payload
            .get("socketId")
            .or_else(|| payload.get("socket_id"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| ProviderError::invalid(format!("{name} requires socketId")))?;
        let state = self.sockets.get_mut(socket_id).ok_or_else(|| {
            ProviderError::invalid(format!("{name}: socket {socket_id} does not exist"))
        })?;
        if state.ready_state != "OPEN" {
            return Err(ProviderError::invalid(format!(
                "{name}: socket {socket_id} is not open"
            )));
        }
        match name {
            "wx.socketTask.send" => {
                let data = payload
                    .get("data")
                    .cloned()
                    .ok_or_else(|| ProviderError::invalid("wx.socketTask.send requires data"))?;
                if data.is_null() {
                    return Err(ProviderError::invalid(
                        "wx.socketTask.send data cannot be null",
                    ));
                }
                state.sent.push(data);
                Ok(json!({
                    "socketId": socket_id,
                    "errMsg": "sendSocketMessage:ok",
                }))
            }
            "wx.socketTask.close" => {
                let code = payload.get("code").and_then(Value::as_u64).unwrap_or(1000);
                if !(1000..=4999).contains(&code) {
                    return Err(ProviderError::invalid(
                        "wx.socketTask.close code must be between 1000 and 4999",
                    ));
                }
                let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("");
                state.ready_state = "CLOSED".to_owned();
                state.close_code = Some(code as u16);
                state.close_reason = reason.to_owned();
                Ok(json!({
                    "socketId": socket_id,
                    "code": code,
                    "reason": reason,
                    "readyState": "CLOSED",
                    "errMsg": "closeSocket:ok",
                }))
            }
            _ => Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: format!("provider {name} is not implemented"),
                retryable: false,
            }),
        }
    }
}

use super::*;

impl SandboxProvider {
    pub(super) fn system_info(&self, context: &ProviderContext) -> Value {
        let window_width = context.host.window_width;
        let window_height = context.host.window_height;
        let mut result = serde_json::to_value(&self.system_info)
            .expect("SystemInfoSnapshot is always serializable");
        let object = result
            .as_object_mut()
            .expect("SystemInfoSnapshot serializes as an object");
        // Preserve the historical integer JSON representation for the default
        // ratio while allowing native providers to report fractional device
        // pixel ratios.
        let pixel_ratio = if self.system_info.pixel_ratio.fract() == 0.0 {
            json!(self.system_info.pixel_ratio as u64)
        } else {
            json!(self.system_info.pixel_ratio)
        };
        object.insert("pixelRatio".into(), pixel_ratio);
        object.insert("platform".into(), json!(context.host.platform));
        object.insert("system".into(), json!(context.host.version));
        object.insert("version".into(), json!(context.host.version));
        object.insert("host".into(), json!(context.host.kind));
        object.insert("userAgent".into(), json!(context.host.user_agent));
        object.insert("screenWidth".into(), json!(window_width));
        object.insert("screenHeight".into(), json!(window_height));
        object.insert("windowWidth".into(), json!(window_width));
        object.insert("windowHeight".into(), json!(window_height));
        object.insert(
            "safeArea".into(),
            json!({"left": 0, "right": window_width, "top": 0, "bottom": window_height, "width": window_width, "height": window_height}),
        );
        if let Some(display) = &context.host.display_metrics {
            // A complete host observation takes precedence over sandbox
            // defaults and custom provider display fields as one snapshot.
            object.insert("pixelRatio".into(), json!(display.pixel_ratio));
            object.insert("screenWidth".into(), json!(display.screen_width));
            object.insert("screenHeight".into(), json!(display.screen_height));
            object.insert("statusBarHeight".into(), json!(display.status_bar_height));
            if let Some(safe_area) = &display.safe_area {
                object.insert("safeArea".into(), json!(safe_area));
            } else {
                // A host without a verified coordinate mapping must not
                // accidentally publish the sandbox's fabricated rectangle.
                object.remove("safeArea");
            }
            object.insert(
                "deviceOrientation".into(),
                json!(display.device_orientation),
            );
        }
        result
    }

    pub(super) fn app_base_info(&self, context: &ProviderContext) -> Value {
        let system = self.system_info(context);
        let font_size_setting = system
            .get("fontSizeSetting")
            .and_then(Value::as_f64)
            .unwrap_or(16.0);
        json!({
            "SDKVersion": system["SDKVersion"],
            "enableDebug": false,
            "host": system["host"],
            "language": system["language"],
            "version": system["version"],
            "theme": system["theme"],
            "fontSizeScaleFactor": font_size_setting / 16.0,
        })
    }

    pub(super) fn device_info(&self, context: &ProviderContext) -> Result<Value, ProviderError> {
        self.device_info.validate()?;
        let system = self.system_info(context);
        let mut result = serde_json::to_value(&self.device_info)
            .expect("DeviceInfoSnapshot is always serializable");
        let object = result
            .as_object_mut()
            .expect("DeviceInfoSnapshot serializes as an object");
        // Host metadata owns values that can change with the active runtime
        // surface.  DeviceInfoSnapshot owns the physical identity and
        // resource hints, which lets native providers inject real values
        // without deriving them from a desktop/browser process.
        object.insert("system".into(), system["system"].clone());
        object.insert("platform".into(), system["platform"].clone());
        Ok(result)
    }

    pub(super) fn system_setting(&self, context: &ProviderContext) -> Value {
        let mut result = serde_json::to_value(&self.system_setting)
            .expect("SystemSettingSnapshot is always serializable");
        if let Some(display) = &context.host.display_metrics {
            result["deviceOrientation"] = json!(display.device_orientation);
        }
        result
    }

    pub(super) fn window_info(&self, context: &ProviderContext) -> Value {
        let system = self.system_info(context);
        let mut result = json!({
            "pixelRatio": system["pixelRatio"],
            "screenWidth": system["screenWidth"],
            "screenHeight": system["screenHeight"],
            "windowWidth": system["windowWidth"],
            "windowHeight": system["windowHeight"],
            "statusBarHeight": system["statusBarHeight"],
            "screenTop": context.host.display_metrics.as_ref().map(|display| json!(display.screen_top)).unwrap_or(json!(0)),
        });
        if let Some(safe_area) = system.get("safeArea") {
            result["safeArea"] = safe_area.clone();
        }
        if let Some(layout) = context
            .host
            .display_metrics
            .as_ref()
            .and_then(|display| display.host_layout.as_ref())
        {
            result["hostLayout"] = json!(layout);
        }
        result
    }

    pub(super) fn menu_button_rect(&self, context: &ProviderContext) -> Value {
        let rect = context.host.menu_button_rect.clone().unwrap_or_default();
        json!({
            "left": rect.left,
            "right": rect.right,
            "top": rect.top,
            "bottom": rect.bottom,
            "width": rect.width,
            "height": rect.height,
        })
    }

    pub(super) fn account_info(&self) -> Result<Value, ProviderError> {
        self.account_info.validate()?;
        Ok(json!({
            "miniProgram": {
                "appId": self.account_info.app_id,
                "envVersion": self.account_info.env_version,
                "version": self.account_info.version,
            },
            // The public result always carries the plugin slot.  The
            // deterministic provider is running in a mini-program context,
            // so there is no plugin identity to inject; keep the documented
            // empty object instead of omitting the field.
            "plugin": {},
        }))
    }

    pub(super) fn ext_config(&self, asynchronous: bool) -> Value {
        let mut result = json!({"extConfig": self.ext_config.clone()});
        if asynchronous {
            result["errMsg"] = Value::String("getExtConfig:ok".into());
        }
        result
    }

    pub(super) fn file_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context(name, payload, context)?;
        if name == "wx.saveFile" {
            let temp_file_path = payload
                .get("tempFilePath")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(normalize_path)
                .ok_or_else(|| ProviderError::invalid("wx.saveFile requires tempFilePath"))?;
            let bytes = self.files.get(&temp_file_path).cloned().ok_or_else(|| {
                ProviderError::invalid(format!(
                    "wx.saveFile tempFilePath not found: {temp_file_path}"
                ))
            })?;
            // A caller-provided destination is preserved after path
            // normalization. Without one, the sandbox uses the SHA-256
            // content address, which is deterministic across engines and
            // providers while remaining inside the saved-file namespace.
            let saved_file_path = match payload.get("filePath") {
                Some(Value::String(path)) if !path.trim().is_empty() => normalize_path(path),
                // The official and headless runtimes treat an omitted or
                // empty destination as an allocator request. Keep the
                // allocator deterministic by using the content address.
                None | Some(Value::Null) | Some(Value::String(_)) => {
                    format!("saved/{}", container_ir::hex_digest(&bytes))
                }
                Some(_) => {
                    return Err(ProviderError::invalid(
                        "wx.saveFile filePath must be a string",
                    ))
                }
            };
            self.files.insert(saved_file_path.clone(), bytes);
            let create_time_ms = self
                .saved_files
                .get(&saved_file_path)
                .map(|metadata| metadata.create_time_ms)
                .unwrap_or(context.now_ns / 1_000_000);
            self.saved_files.insert(
                saved_file_path.clone(),
                SavedFileMetadata { create_time_ms },
            );
            return Ok(json!({
                "errMsg": "saveFile:ok",
                "savedFilePath": saved_file_path,
            }));
        }

        if name == "wx.getSavedFileList" {
            let file_list = self
                .saved_files
                .iter()
                .filter_map(|(file_path, metadata)| {
                    self.files.get(file_path).map(|bytes| {
                        json!({
                            "createTime": metadata.create_time_ms,
                            "filePath": file_path,
                            "size": bytes.len(),
                        })
                    })
                })
                .collect::<Vec<_>>();
            return Ok(json!({"errMsg": "getSavedFileList:ok", "fileList": file_list}));
        }

        let path = payload
            .get("filePath")
            .or_else(|| payload.get("path"))
            .or_else(|| payload.get("dirPath"))
            .and_then(Value::as_str)
            .map(normalize_path)
            .ok_or_else(|| {
                if matches!(name, "wx.fs.readdir" | "wx.fs.readdirSync") {
                    ProviderError::invalid(format!("{name} requires dirPath"))
                } else {
                    ProviderError::invalid(format!("{name} requires filePath"))
                }
            })?;
        match name {
            "wx.fs.readdir" | "wx.fs.readdirSync" => {
                let prefix = if path.is_empty() {
                    String::new()
                } else {
                    format!("{path}/")
                };
                let mut entries = BTreeSet::new();
                for file_path in self.files.keys() {
                    let Some(relative) = file_path.strip_prefix(&prefix) else {
                        continue;
                    };
                    if relative.is_empty() {
                        continue;
                    }
                    let entry = relative.split('/').next().unwrap_or(relative);
                    entries.insert(entry.to_owned());
                }
                Ok(json!({
                    "files": entries.into_iter().collect::<Vec<_>>(),
                    "errMsg": format!("{}:ok", name.strip_prefix("wx.fs.").unwrap_or(name)),
                }))
            }
            "wx.fs.writeFile" | "wx.fs.writeFileSync" => {
                let data = payload.get("data").and_then(Value::as_str).ok_or_else(|| {
                    ProviderError::invalid(format!("{name} requires string data"))
                })?;
                let bytes = if payload
                    .get("encoding")
                    .and_then(Value::as_str)
                    .is_some_and(|encoding| encoding.eq_ignore_ascii_case("base64"))
                {
                    base64_decode(data).ok_or_else(|| {
                        ProviderError::invalid(format!("{name} data is not valid base64"))
                    })?
                } else {
                    data.as_bytes().to_vec()
                };
                self.files.insert(path.clone(), bytes);
                // A write to an existing saved path preserves its creation
                // time while getSavedFileList/getSavedFileInfo observe the
                // updated byte size through the current file store.
                Ok(json!({"errMsg": format!("{}:ok", name.strip_prefix("wx.fs.").unwrap_or(name))}))
            }
            "wx.fs.readFile" | "wx.fs.readFileSync" => {
                let bytes = self
                    .files
                    .get(&path)
                    .ok_or_else(|| ProviderError::invalid(format!("file not found: {path}")))?;
                let encoding = payload.get("encoding").and_then(Value::as_str);
                if encoding == Some("base64") {
                    Ok(
                        json!({"data": base64_encode(bytes), "errMsg": format!("{}:ok", name.strip_prefix("wx.fs.").unwrap_or(name))}),
                    )
                } else {
                    let data = String::from_utf8(bytes.clone())
                        .map_err(|_| ProviderError::invalid("file is not valid UTF-8"))?;
                    Ok(
                        json!({"data": data, "errMsg": format!("{}:ok", name.strip_prefix("wx.fs.").unwrap_or(name))}),
                    )
                }
            }
            "wx.fs.access" | "wx.fs.accessSync" => {
                // `access` is an existence check in the WeChat filesystem
                // manager. Returning a fabricated success hides missing
                // temp/package files and diverges from the public runtime's
                // `access:fail no such file or directory, access` contract.
                // The sandbox has no host directories, so the in-memory byte
                // store is the authoritative file namespace.
                if !self.files.contains_key(&path) {
                    return Err(ProviderError::invalid(format!(
                        "access:fail no such file or directory, access '{path}'"
                    )));
                }
                Ok(json!({"errMsg": format!("{}:ok", name.strip_prefix("wx.fs.").unwrap_or(name))}))
            }
            "wx.fs.removeSavedFile" | "wx.removeSavedFile" => {
                if !self.saved_files.contains_key(&path) {
                    return Err(ProviderError::invalid(format!(
                        "{name}:fail no such file or directory, unlink '{path}'"
                    )));
                }
                self.files.remove(&path);
                self.saved_files.remove(&path);
                Ok(json!({"errMsg": format!("{name}:ok")}))
            }
            "wx.fs.unlink" | "wx.fs.unlinkSync" => {
                let existed = self.files.remove(&path).is_some();
                self.saved_files.remove(&path);
                Ok(
                    json!({"removed": existed, "errMsg": format!("{}:ok", name.strip_prefix("wx.fs.").unwrap_or(name))}),
                )
            }
            "wx.getFileInfo" => {
                let file_path = payload
                    .get("filePath")
                    .and_then(Value::as_str)
                    .map(normalize_path)
                    .ok_or_else(|| ProviderError::invalid("wx.getFileInfo requires filePath"))?;
                let bytes = self.files.get(&file_path).ok_or_else(|| {
                    ProviderError::invalid(format!(
                        "getFileInfo:fail no such file or directory, stat '{file_path}'"
                    ))
                })?;
                // mpcore follows the public runtime's default: md5 unless the
                // caller explicitly selects sha1.  Unknown values therefore
                // retain the md5 path for compatibility with the simulator.
                let digest_algorithm = payload
                    .get("digestAlgorithm")
                    .and_then(Value::as_str)
                    .unwrap_or("md5");
                let digest = if digest_algorithm == "sha1" {
                    hex_digest_sha1(bytes)
                } else {
                    hex_digest_md5(bytes)
                };
                Ok(json!({
                    "digest": digest,
                    "errMsg": "getFileInfo:ok",
                    "size": bytes.len(),
                }))
            }
            "wx.getSavedFileInfo" => {
                let file_path = payload
                    .get("filePath")
                    .and_then(Value::as_str)
                    .map(normalize_path)
                    .ok_or_else(|| {
                        ProviderError::invalid("wx.getSavedFileInfo requires filePath")
                    })?;
                let metadata = self.saved_files.get(&file_path).ok_or_else(|| {
                    ProviderError::invalid(format!(
                        "getSavedFileInfo:fail no such file or directory, stat '{file_path}'"
                    ))
                })?;
                let size = self.files.get(&file_path).map_or(0, Vec::len);
                Ok(json!({
                    "createTime": metadata.create_time_ms,
                    "errMsg": "getSavedFileInfo:ok",
                    "size": size,
                }))
            }
            _ => Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: format!("unsupported filesystem provider operation {name}"),
                retryable: false,
            }),
        }
    }
}

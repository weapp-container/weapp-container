use super::*;

impl HostApiProvider for SandboxProvider {
    fn stable_sync_capabilities(&self) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "sandbox"
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        let mut capabilities: BTreeMap<String, CapabilitySupport> = [
            "wx.getSystemInfoSync",
            "wx.getSystemInfo",
            "wx.getSystemInfoAsync",
            "wx.getAppBaseInfo",
            "wx.getDeviceInfo",
            "wx.getWindowInfo",
            "wx.getSystemSetting",
            "wx.getMenuButtonBoundingClientRect",
            "wx.getAccountInfoSync",
            "wx.getPerformance",
            "wx.getExtConfigSync",
            "wx.getExtConfig",
            "wx.getAppAuthorizeSetting",
            "wx.getLaunchOptionsSync",
            "wx.getEnterOptionsSync",
            "wx.getBatteryInfo",
            "wx.getBatteryInfoSync",
            "wx.getScreenBrightness",
            "wx.setScreenBrightness",
            "wx.authorize",
            "wx.openSetting",
            "wx.getSetting",
            "wx.request",
            "wx.uploadFile",
            "wx.downloadFile",
            "wx.connectSocket",
            "wx.socketTask.send",
            "wx.socketTask.close",
            "wx.getFileSystemManager",
            "wx.saveFile",
            "wx.fs.readFile",
            "wx.fs.writeFile",
            "wx.fs.access",
            "wx.fs.unlink",
            "wx.fs.readdir",
            "wx.fs.readFileSync",
            "wx.fs.writeFileSync",
            "wx.fs.accessSync",
            "wx.fs.unlinkSync",
            "wx.fs.readdirSync",
            "wx.removeSavedFile",
            "wx.getFileInfo",
            "wx.getSavedFileInfo",
            "wx.getSavedFileList",
            "wx.canvas.draw",
            "wx.createOffscreenCanvas",
            "wx.setClipboardData",
            "wx.getClipboardData",
            "wx.setKeepScreenOn",
            "wx.getNetworkType",
            "wx.onNetworkStatusChange",
            "wx.vibrateShort",
            "wx.vibrateLong",
            "wx.login",
            "wx.checkSession",
            "wx.getUserProfile",
            "wx.shareAppMessage",
            "wx.shareTimeline",
            "wx.chooseMedia",
            "wx.chooseImage",
            "wx.createInnerAudioContext",
            "wx.createAudioContext",
            "wx.audioContext",
            "wx.innerAudioContext",
            "wx.createVideoContext",
            "wx.videoContext",
            "wx.createCameraContext",
            "wx.cameraContext",
            "wx.getLocation",
            "wx.chooseLocation",
            "wx.openLocation",
            "wx.startLocationUpdate",
            "wx.stopLocationUpdate",
            "wx.onLocationChange",
            "wx.offLocationChange",
            "wx.scanCode",
            "wx.showToast",
            "wx.hideToast",
            "wx.showShareMenu",
            "wx.hideShareMenu",
            "wx.hideHomeButton",
            "wx.getUserInfo",
            "wx.showLoading",
            "wx.hideLoading",
            "wx.showModal",
            "wx.showActionSheet",
            "wx.pageScrollTo",
            "wx.setNavigationBarColor",
            "wx.setNavigationBarTitle",
            "wx.redirectToMiniProgram",
        ]
        .into_iter()
        .map(|name| (name.into(), CapabilitySupport::Partial))
        .collect();
        // Account metadata is a pure, synchronous provider snapshot.  The
        // sandbox validates the complete public shape before returning it and
        // both JS engines clone the value on every call, so it is a full
        // portable capability even though native host identity injection is
        // still reported separately by the host matrix.
        capabilities.insert("wx.getAccountInfoSync".into(), CapabilitySupport::Full);
        capabilities
    }

    fn sync_file_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.files.clone()
    }

    fn supports_sync_filesystem(&self) -> bool {
        true
    }

    fn provider_file(&self, path: &str) -> Option<Vec<u8>> {
        self.files.get(&normalize_path(path)).cloned()
    }

    fn store_provider_file(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), ProviderError> {
        let path = normalize_path(path);
        if path.is_empty() {
            return Err(ProviderError::invalid("file path is empty"));
        }
        self.files.insert(path, bytes);
        Ok(())
    }

    fn cancel(&mut self, token: &str) -> bool {
        if token.trim().is_empty() {
            return false;
        }
        let known = self.cancelled_tokens.contains_key(token);
        self.cancelled_tokens.insert(token.to_owned(), true);
        known
    }

    fn update_network_type(&mut self, network_type: NetworkType) -> Result<(), ProviderError> {
        self.device.network_type = network_type;
        Ok(())
    }

    fn current_network_type(&self) -> NetworkType {
        self.device.network_type
    }

    fn device_snapshot(&self) -> Value {
        let vibrations = self
            .device
            .vibrations
            .iter()
            .rev()
            .take(8)
            .rev()
            .map(|record| {
                json!({
                    "kind": record.kind,
                    "durationMs": record.duration_ms,
                })
            })
            .collect::<Vec<_>>();
        json!({
            "brightness": self.screen_brightness,
            "keepScreenOn": self.device.keep_screen_on,
            "batteryLevel": self.battery_level,
            "batteryCharging": self.battery_charging,
            "vibrations": vibrations,
        })
    }

    fn set_screen_brightness(&mut self, value: f64) -> Result<(), ProviderError> {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err(ProviderError::invalid(
                "screen brightness must be a finite number between 0 and 1",
            ));
        }
        self.screen_brightness = value;
        Ok(())
    }

    fn set_battery(&mut self, level: u8, charging: bool) -> Result<(), ProviderError> {
        if level > 100 {
            return Err(ProviderError::invalid(
                "battery level must be between 0 and 100",
            ));
        }
        self.battery_level = level;
        self.battery_charging = charging;
        Ok(())
    }

    fn permission_snapshot(&self) -> Value {
        json!({
            "location": self.permission_allowed("location"),
            "camera": self.permission_allowed("camera"),
            "clipboard": self.permission_allowed("clipboard"),
            "device": self.permission_allowed("device"),
            "profile": self.permission_allowed("profile"),
        })
    }

    fn set_permission(&mut self, permission: &str, granted: bool) -> Result<(), ProviderError> {
        self.set_named_permission(permission, granted)
    }

    fn location_updates_active(&self) -> bool {
        self.device.location_updates
    }

    fn clipboard_text(&self) -> String {
        self.clipboard.clone()
    }

    fn replace_clipboard(&mut self, text: String) -> Result<(), ProviderError> {
        if text.len() > 8192 {
            return Err(ProviderError::invalid(
                "clipboard data must be at most 8192 bytes",
            ));
        }
        self.clipboard = text;
        Ok(())
    }

    fn call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        // Every provider operation crosses the same cancellation/deadline
        // boundary before dispatch.  Individual operations keep their
        // specialised checks (network permission, payload validation, and
        // so on), but must not be able to return a successful value after a
        // bridge request has expired or been cancelled.  This also covers
        // otherwise synchronous-looking APIs such as system info,
        // clipboard, observers, and auth calls.
        self.check_operation_context(name, payload, context)?;
        match name {
            "wx.getSystemInfoSync" => Ok(self.system_info(context)),
            "wx.getSystemInfo" | "wx.getSystemInfoAsync" => {
                let mut result = self.system_info(context);
                if let Some(object) = result.as_object_mut() {
                    object.insert(
                        "errMsg".into(),
                        json!(format!("{}:ok", name.trim_start_matches("wx."))),
                    );
                }
                Ok(result)
            }
            "wx.getAppBaseInfo" => Ok(self.app_base_info(context)),
            "wx.getDeviceInfo" => self.device_info(context),
            "wx.getWindowInfo" => Ok(self.window_info(context)),
            "wx.getSystemSetting" => Ok(self.system_setting(context)),
            "wx.getMenuButtonBoundingClientRect" => Ok(self.menu_button_rect(context)),
            "wx.getAccountInfoSync" => self.account_info(),
            "wx.getExtConfigSync" => Ok(self.ext_config(false)),
            "wx.getExtConfig" => Ok(self.ext_config(true)),
            "wx.getLaunchOptionsSync" => Ok(json!({"path": "", "query": {}, "scene": 1001})),
            "wx.getEnterOptionsSync" => Ok(json!({"path": "", "query": {}, "scene": 1001})),
            "wx.getBatteryInfo" | "wx.getBatteryInfoSync" => Ok(json!({
                "level": self.battery_level,
                "isCharging": self.battery_charging,
                "errMsg": if name.ends_with("Sync") {
                    "getBatteryInfoSync:ok"
                } else {
                    "getBatteryInfo:ok"
                },
            })),
            "wx.getScreenBrightness" => Ok(json!({
                "value": self.screen_brightness,
                "errMsg": "getScreenBrightness:ok",
            })),
            "wx.setScreenBrightness" => {
                if !self.permissions.get("device").copied().unwrap_or(true) {
                    return Err(ProviderError::permission("device"));
                }
                let value = payload
                    .get("value")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| {
                        ProviderError::invalid(
                            "wx.setScreenBrightness requires numeric value between 0 and 1",
                        )
                    })?;
                if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                    return Err(ProviderError::invalid(
                        "wx.setScreenBrightness value must be a finite number between 0 and 1",
                    ));
                }
                self.screen_brightness = value;
                Ok(json!({"errMsg": "setScreenBrightness:ok"}))
            }
            "wx.authorize" => {
                let scope = payload
                    .get("scope")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|scope| !scope.is_empty())
                    .ok_or_else(|| ProviderError::invalid("wx.authorize requires scope"))?;
                if Self::scope_permission(scope).is_none() {
                    return Err(ProviderError::invalid(format!(
                        "wx.authorize unsupported scope {scope}"
                    )));
                }
                if !self.scope_permitted(scope) {
                    return Err(ProviderError::permission(scope));
                }
                Ok(json!({"errMsg": "authorize:ok", "scope": scope}))
            }
            "wx.openSetting" | "wx.getSetting" => {
                let with_subscriptions = match payload.get("withSubscriptions") {
                    None => false,
                    Some(Value::Bool(value)) => *value,
                    Some(_) => {
                        return Err(ProviderError::invalid(format!(
                            "{name} withSubscriptions must be a boolean"
                        )))
                    }
                };
                let public_name = name.strip_prefix("wx.").unwrap_or(name);
                let mut result = json!({
                    "authSetting": self.permission_settings(),
                    "errMsg": format!("{public_name}:ok"),
                });
                if with_subscriptions {
                    result["subscriptionsSetting"] = self.subscription_settings()?;
                }
                Ok(result)
            }
            "wx.getAppAuthorizeSetting" => Ok(self.app_authorize_settings()),
            "wx.request" | "wx.uploadFile" | "wx.downloadFile" => {
                self.network_call(name, payload, context)
            }
            "wx.connectSocket" | "wx.socketTask.send" | "wx.socketTask.close" => {
                self.socket_call(name, payload, context)
            }
            "wx.getFileSystemManager" => Ok(
                json!({"provider": self.name(), "operations": ["readFile", "writeFile", "access", "unlink", "removeSavedFile", "saveFile"]}),
            ),
            "wx.saveFile" => self.file_call(name, payload, context),
            "wx.getFileInfo" | "wx.getSavedFileInfo" | "wx.getSavedFileList" => {
                self.file_call(name, payload, context)
            }
            name if name.starts_with("wx.fs.") || name == "wx.removeSavedFile" => {
                self.file_call(name, payload, context)
            }
            "wx.canvas.draw" => validate_canvas_draw_payload(payload, context),
            "wx.createIntersectionObserver" | "wx.createMediaQueryObserver" => {
                // The Session owns subscriptions, committed render geometry,
                // window transitions and page/component disposal. A standalone
                // provider cannot service this persistent view contract and
                // must not acknowledge a measurement with fabricated values.
                Err(ProviderError {
                    code: ProviderErrorCode::Unsupported,
                    message: format!(
                        "{name} requires Session-managed observation of a committed view"
                    ),
                    retryable: false,
                })
            }
            name @ ("wx.showToast"
            | "wx.hideToast"
            | "wx.showLoading"
            | "wx.hideLoading"
            | "wx.showModal"
            | "wx.showActionSheet"
            | "wx.pageScrollTo"
            | "wx.setNavigationBarColor"
            | "wx.setNavigationBarTitle"
            | "wx.showShareMenu"
            | "wx.hideShareMenu"
            | "wx.hideHomeButton") => self.ui_call(name, payload, context),
            "wx.setClipboardData" => {
                if !self.permissions.get("clipboard").copied().unwrap_or(true) {
                    return Err(ProviderError::permission("clipboard"));
                }
                self.clipboard = payload
                    .get("data")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ProviderError::invalid("wx.setClipboardData requires data"))?
                    .to_string();
                Ok(json!({"errMsg": "setClipboardData:ok"}))
            }
            "wx.getClipboardData" => {
                if !self.permissions.get("clipboard").copied().unwrap_or(true) {
                    return Err(ProviderError::permission("clipboard"));
                }
                Ok(json!({"data": self.clipboard, "errMsg": "getClipboardData:ok"}))
            }
            "wx.setKeepScreenOn" => {
                if !self.permissions.get("device").copied().unwrap_or(true) {
                    return Err(ProviderError::permission("device"));
                }
                let keep_screen_on = payload
                    .get("keepScreenOn")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| {
                        ProviderError::invalid("wx.setKeepScreenOn requires boolean keepScreenOn")
                    })?;
                self.device.keep_screen_on = keep_screen_on;
                Ok(json!({"errMsg": "setKeepScreenOn:ok"}))
            }
            "wx.vibrateShort" | "wx.vibrateLong" => {
                if !self.permissions.get("device").copied().unwrap_or(true) {
                    return Err(ProviderError::permission("device"));
                }
                let (kind, duration_ms) = if name == "wx.vibrateShort" {
                    let kind = payload
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("medium");
                    let duration_ms = match kind {
                        "heavy" => 30,
                        "medium" => 20,
                        "light" => 15,
                        _ => {
                            return Err(ProviderError::invalid(
                                "wx.vibrateShort type must be heavy, medium, or light",
                            ))
                        }
                    };
                    (kind.to_owned(), duration_ms)
                } else {
                    if let Some(kind) = payload.get("type") {
                        if kind.as_str().is_none_or(|value| value != "long") {
                            return Err(ProviderError::invalid(
                                "wx.vibrateLong type must be long when provided",
                            ));
                        }
                    }
                    ("long".to_owned(), 400)
                };
                self.device
                    .vibrations
                    .push(VibrationRecord { kind, duration_ms });
                Ok(json!({"errMsg": format!("{name}:ok")}))
            }
            "wx.getNetworkType" => {
                let network_type = self.device.network_type.as_str();
                Ok(json!({
                    "networkType": network_type,
                    "isConnected": network_type != "none",
                    "errMsg": "getNetworkType:ok"
                }))
            }
            "wx.login" => {
                if !self.permitted("account") {
                    return Err(ProviderError::permission("account"));
                }
                // A successful login establishes the account session used by
                // `wx.checkSession`. The code is deterministic in the
                // sandbox and can be replaced by a host-issued code through
                // `with_login_code` without changing the bridge contract.
                self.account_session_valid = true;
                Ok(json!({"code": self.login_code, "errMsg": "login:ok"}))
            }
            "wx.checkSession" => {
                if !self.permitted("account") {
                    return Err(ProviderError::permission("account"));
                }
                if !self.account_session_valid {
                    return Err(ProviderError::invalid("checkSession:fail session expired"));
                }
                Ok(json!({"errMsg": "checkSession:ok"}))
            }
            "wx.getUserProfile" => {
                if !self.permitted("profile") {
                    return Err(ProviderError::permission("profile"));
                }
                let _desc = payload
                    .get("desc")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|desc| !desc.is_empty())
                    .ok_or_else(|| {
                        ProviderError::invalid("getUserProfile requires a non-empty desc")
                    })?;
                let raw_data = serde_json::to_string(&self.user_profile).map_err(|error| {
                    ProviderError::invalid(format!(
                        "getUserProfile profile serialization failed: {error}"
                    ))
                })?;
                Ok(json!({
                    "userInfo": self.user_profile.clone(),
                    "errMsg": "getUserProfile:ok",
                    "rawData": raw_data,
                    "signature": format!("weapp-sandbox-signature-{}", raw_data.len()),
                    "encryptedData": "",
                    "iv": "",
                }))
            }
            "wx.getUserInfo" => {
                // An explicit denial is a permission error. The sandbox default
                // returns empty public fields and never a WeChat session,
                // signature, or encrypted payload.
                if self.permissions.get("profile") == Some(&false) {
                    return Err(ProviderError::permission("profile"));
                }
                let user_info = if self.permissions.get("profile") == Some(&true)
                    && self.user_profile != UserProfileSnapshot::default()
                {
                    self.user_profile.clone()
                } else {
                    UserProfileSnapshot {
                        nick_name: String::new(),
                        avatar_url: String::new(),
                        gender: 0,
                        country: String::new(),
                        province: String::new(),
                        city: String::new(),
                        language: String::new(),
                    }
                };
                Ok(json!({"userInfo": user_info, "errMsg": "getUserInfo:ok"}))
            }
            "wx.redirectToMiniProgram" => {
                // Hosts may deny cross-mini-program navigation explicitly;
                // the deterministic sandbox accepts it by default so
                // development fixtures can observe the complete validation
                // and callback contract without opening another app.
                if !self.permissions.get("miniProgram").copied().unwrap_or(true) {
                    return Err(ProviderError::permission("miniProgram"));
                }
                let request = MiniProgramRedirectRequest::from_payload(payload)?;
                self.last_mini_program_redirect = Some(request);
                Ok(json!({"errMsg": "redirectToMiniProgram:ok"}))
            }
            "wx.shareAppMessage" | "wx.shareTimeline" => share_call(self, name, payload, context),
            "wx.chooseMedia" | "wx.chooseImage" => self.media_picker_call(name, payload, context),
            "wx.innerAudioContext" | "wx.audioContext" => self.inner_audio_call(payload, context),
            "wx.createCameraContext" | "wx.cameraContext" => {
                self.camera_context_call(payload, context)
            }
            "wx.videoContext" => self.video_context_call(payload, context),
            "wx.getLocation" => self.location_call(payload, context),
            "wx.chooseLocation" => self.choose_location_call(payload, context),
            "wx.openLocation" => self.open_location_call(payload, context),
            "wx.startLocationUpdate" | "wx.stopLocationUpdate" => {
                self.location_updates_call(name, payload, context)
            }
            "wx.scanCode" => self.scan_code_call(payload, context),
            _ => Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: format!("provider {name} is not implemented"),
                retryable: false,
            }),
        }
    }
}

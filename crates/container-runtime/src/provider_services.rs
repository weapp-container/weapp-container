use super::*;

impl SandboxProvider {
    pub(super) fn permitted(&self, permission: &str) -> bool {
        self.permissions.get(permission).copied().unwrap_or(false)
    }

    pub(super) fn scope_permission(scope: &str) -> Option<&'static str> {
        match scope {
            "scope.userLocation" | "scope.userLocationBackground" => Some("location"),
            "scope.camera" | "scope.record" | "scope.writePhotosAlbum" => Some("photos/camera"),
            "scope.userInfo" => Some("profile"),
            _ => None,
        }
    }

    pub(super) fn scope_permitted(&self, scope: &str) -> bool {
        self.permitted(scope)
            || Self::scope_permission(scope).is_some_and(|permission| self.permitted(permission))
    }

    pub(super) fn permission_settings(&self) -> Map<String, Value> {
        [
            "scope.userLocation",
            "scope.userLocationBackground",
            "scope.camera",
            "scope.record",
            "scope.writePhotosAlbum",
            "scope.userInfo",
        ]
        .into_iter()
        .map(|scope| (scope.to_owned(), Value::Bool(self.scope_permitted(scope))))
        .collect()
    }

    pub(super) fn subscription_settings(&self) -> Result<Value, ProviderError> {
        self.subscription_setting.validate()?;
        serde_json::to_value(&self.subscription_setting).map_err(|error| {
            ProviderError::invalid(format!(
                "wx.getSetting subscription snapshot serialization failed: {error}"
            ))
        })
    }

    pub(super) fn app_authorize_status(&self, permission: &str) -> Value {
        match self.permissions.get(permission).copied() {
            Some(true) => Value::String("authorized".into()),
            Some(false) => Value::String("denied".into()),
            None => Value::String("not determined".into()),
        }
    }

    pub(super) fn app_authorize_settings(&self) -> Value {
        json!({
            "cameraAuthorized": self.app_authorize_status("photos/camera"),
            "locationAuthorized": self.app_authorize_status("location"),
            "microphoneAuthorized": self.app_authorize_status("microphone"),
            "notificationAuthorized": self.app_authorize_status("notification"),
            "notificationAlertAuthorized": self.app_authorize_status("notification"),
            "notificationBadgeAuthorized": self.app_authorize_status("notification"),
            "notificationSoundAuthorized": self.app_authorize_status("notification"),
            "albumAuthorized": self.app_authorize_status("photos/camera"),
        })
    }

    pub(super) fn network_permitted(&self) -> bool {
        self.permissions.get("network").copied().unwrap_or(true)
    }

    pub(super) fn check_network_context(
        &self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<(), ProviderError> {
        self.check_operation_context(name, payload, context)?;
        if !self.network_permitted() {
            return Err(ProviderError::permission("network"));
        }
        Ok(())
    }

    /// Check cancellation and deadline state at the provider boundary.  This
    /// is shared by operations that do not use the network (for example
    /// location), so a host cannot accidentally turn a cancelled/deadline
    /// expired request into a successful sandbox value.
    pub(super) fn check_operation_context(
        &self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<(), ProviderError> {
        if context.cancelled
            || context
                .cancel_token
                .as_deref()
                .is_some_and(|token| self.cancelled_tokens.get(token).copied().unwrap_or(false))
        {
            return Err(ProviderError::cancelled(format!(
                "{name}:fail request cancelled"
            )));
        }
        if context
            .deadline_ns
            .is_some_and(|deadline| deadline <= context.now_ns)
        {
            return Err(ProviderError::timeout(format!(
                "{name}:fail deadline exceeded"
            )));
        }
        if payload
            .get("cancelToken")
            .or_else(|| payload.get("cancel_token"))
            .and_then(Value::as_str)
            .is_some_and(|token| self.cancelled_tokens.get(token).copied().unwrap_or(false))
        {
            return Err(ProviderError::cancelled(format!(
                "{name}:fail request cancelled"
            )));
        }
        Ok(())
    }

    pub(super) fn location_call(
        &self,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context("wx.getLocation", payload, context)?;

        let _location_type = match payload.get("type") {
            None => "wgs84",
            Some(Value::String(value)) if matches!(value.as_str(), "wgs84" | "gcj02") => value,
            Some(Value::String(value)) => {
                return Err(ProviderError::invalid(format!(
                    "wx.getLocation type must be wgs84 or gcj02, got {value}"
                )))
            }
            Some(_) => {
                return Err(ProviderError::invalid(
                    "wx.getLocation type must be a string",
                ))
            }
        };
        let _altitude = match payload.get("altitude") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => {
                return Err(ProviderError::invalid(
                    "wx.getLocation altitude must be a boolean",
                ))
            }
        };

        if !self.permitted("location") {
            return Err(ProviderError::permission("location"));
        }

        // The sandbox intentionally returns a zero coordinate.  It still
        // emits the documented result shape so callers can exercise the same
        // parsing and permission/error paths as a native provider without
        // exposing a fabricated host position.
        Ok(json!({
            "latitude": 0.0,
            "longitude": 0.0,
            "speed": 0.0,
            "accuracy": 0.0,
            "verticalAccuracy": 0.0,
            "horizontalAccuracy": 0.0,
            "altitude": 0.0,
            "errMsg": "getLocation:ok",
        }))
    }

    pub(super) fn location_updates_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context(name, payload, context)?;
        if !self.permitted("location") {
            return Err(ProviderError::permission("location"));
        }
        if name == "wx.startLocationUpdate" {
            if let Some(value) = payload.get("type") {
                let value = value.as_str().ok_or_else(|| {
                    ProviderError::invalid("wx.startLocationUpdate type must be a string")
                })?;
                if !matches!(value, "wgs84" | "gcj02") {
                    return Err(ProviderError::invalid(
                        "wx.startLocationUpdate type must be wgs84 or gcj02",
                    ));
                }
            }
            self.device.location_updates = true;
            return Ok(json!({"errMsg": "startLocationUpdate:ok"}));
        }
        self.device.location_updates = false;
        Ok(json!({"errMsg": "stopLocationUpdate:ok"}))
    }

    pub(super) fn choose_location_call(
        &self,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context("wx.chooseLocation", payload, context)?;
        validate_optional_coordinate(payload, "wx.chooseLocation", "latitude", -90.0, 90.0)?;
        validate_optional_coordinate(payload, "wx.chooseLocation", "longitude", -180.0, 180.0)?;
        if !self.permitted("location") {
            return Err(ProviderError::permission("location"));
        }
        // The sandbox has no map picker. Return the documented place shape
        // with an empty name and the zero coordinate.
        Ok(json!({
            "name": "",
            "address": "",
            "latitude": 0.0,
            "longitude": 0.0,
            "errMsg": "chooseLocation:ok",
        }))
    }

    pub(super) fn open_location_call(
        &self,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context("wx.openLocation", payload, context)?;
        validate_required_coordinate(payload, "wx.openLocation", "latitude", -90.0, 90.0)?;
        validate_required_coordinate(payload, "wx.openLocation", "longitude", -180.0, 180.0)?;
        match payload.get("scale") {
            None => {}
            Some(value) => {
                let scale = value
                    .as_f64()
                    .filter(|scale| scale.is_finite())
                    .ok_or_else(|| {
                        ProviderError::invalid(
                            "wx.openLocation scale must be a number between 5 and 18",
                        )
                    })?;
                if !(5.0..=18.0).contains(&scale) {
                    return Err(ProviderError::invalid(
                        "wx.openLocation scale must be a number between 5 and 18",
                    ));
                }
            }
        }
        for key in ["name", "address"] {
            if let Some(value) = payload.get(key) {
                if !value.is_string() {
                    return Err(ProviderError::invalid(format!(
                        "wx.openLocation {key} must be a string"
                    )));
                }
            }
        }
        if !self.permitted("location") {
            return Err(ProviderError::permission("location"));
        }
        Ok(json!({"errMsg": "openLocation:ok"}))
    }

    pub(super) fn scan_code_call(
        &self,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context("wx.scanCode", payload, context)?;
        if !self.permitted("photos/camera") {
            return Err(ProviderError::permission("photos/camera"));
        }
        if let Some(value) = payload.get("onlyFromCamera") {
            if !value.is_boolean() {
                return Err(ProviderError::invalid(
                    "wx.scanCode onlyFromCamera must be a boolean",
                ));
            }
        }
        if let Some(value) = payload.get("scanType") {
            let values = value
                .as_array()
                .ok_or_else(|| ProviderError::invalid("wx.scanCode scanType must be an array"))?;
            const ALLOWED: &[&str] = &["barCode", "qrCode", "datamatrix", "pdf417"];
            if values.is_empty()
                || values
                    .iter()
                    .any(|item| item.as_str().is_none_or(|item| !ALLOWED.contains(&item)))
            {
                return Err(ProviderError::invalid(
                    "wx.scanCode scanType contains an unsupported value",
                ));
            }
        }
        // The sandbox has no camera or decoder. Return the complete public
        // result shape with an empty payload so hosts can replace only the
        // resource acquisition and preserve the bridge/error contract.
        Ok(json!({
            "result": "",
            "scanType": "QR_CODE",
            "charSet": "utf-8",
            "path": "",
            "rawData": "",
            "errMsg": "scanCode:ok",
        }))
    }

    /// Validate media-picker options at the provider boundary and return the
    /// complete documented result shape.  The sandbox intentionally has no
    /// host camera or photo library, so a granted request yields an empty
    /// selection.  Keeping option validation here means native providers can
    /// reuse the same error contract while replacing only the resource
    /// selection and file lifetime implementation.
    pub(super) fn media_picker_call(
        &self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context(name, payload, context)?;
        if !self.permitted("photos/camera") {
            return Err(ProviderError::permission("photos/camera"));
        }

        let _count = match payload.get("count") {
            // Both picker APIs default to the maximum selection count in the
            // WeChat runtime when the option is omitted.
            None => 9_u64,
            Some(Value::Number(value)) => value
                .as_u64()
                .filter(|value| (1..=9).contains(value))
                .ok_or_else(|| {
                    ProviderError::invalid(format!(
                        "{name} count must be an integer between 1 and 9"
                    ))
                })?,
            Some(_) => {
                return Err(ProviderError::invalid(format!(
                    "{name} count must be an integer between 1 and 9"
                )))
            }
        };

        fn string_options(
            payload: &Map<String, Value>,
            key: &str,
            allowed: &[&str],
            name: &str,
        ) -> Result<(), ProviderError> {
            let Some(value) = payload.get(key) else {
                return Ok(());
            };
            let values = value
                .as_array()
                .ok_or_else(|| ProviderError::invalid(format!("{name} {key} must be an array")))?;
            if values.is_empty()
                || values
                    .iter()
                    .any(|item| item.as_str().is_none_or(|item| !allowed.contains(&item)))
            {
                return Err(ProviderError::invalid(format!(
                    "{name} {key} contains an unsupported value"
                )));
            }
            Ok(())
        }

        if name == "wx.chooseMedia" {
            string_options(payload, "mediaType", &["image", "video", "mix"], name)?;
            string_options(payload, "sourceType", &["album", "camera"], name)?;
            if let Some(camera) = payload.get("camera") {
                let camera = camera.as_str().ok_or_else(|| {
                    ProviderError::invalid("wx.chooseMedia camera must be front or back")
                })?;
                if !matches!(camera, "front" | "back") {
                    return Err(ProviderError::invalid(
                        "wx.chooseMedia camera must be front or back",
                    ));
                }
            }
        } else {
            string_options(payload, "sizeType", &["original", "compressed"], name)?;
            string_options(payload, "sourceType", &["album", "camera"], name)?;
        }

        Ok(json!({
            "tempFiles": [],
            "tempFilePaths": [],
            "errMsg": format!("{name}:ok"),
        }))
    }

    /// Execute one command for a `wx.createInnerAudioContext` instance.
    ///
    /// The sandbox models the observable state machine (source, transport,
    /// seeking and playback properties) but never claims to decode or output
    /// audio. A native provider can consume the same command payload and
    /// return real duration/buffer progress without changing the JS facade.
    pub(super) fn inner_audio_call(
        &mut self,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context("wx.innerAudioContext", payload, context)?;
        let context_id = payload
            .get("contextId")
            .or_else(|| payload.get("context_id"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| ProviderError::invalid("wx.innerAudioContext contextId is required"))?
            .to_owned();
        let command = payload
            .get("command")
            .or_else(|| payload.get("action"))
            .and_then(Value::as_str)
            .unwrap_or("snapshot");

        if command == "create" {
            if self
                .destroyed_audio_contexts
                .get(&context_id)
                .copied()
                .unwrap_or(false)
            {
                return Err(ProviderError::invalid(
                    "wx.innerAudioContext context has been destroyed",
                ));
            }
            let state = self
                .audio_contexts
                .entry(context_id.clone())
                .or_insert_with(|| InnerAudioState::new(context_id.clone()));
            return Ok(state.snapshot(None));
        }

        if command == "destroy" {
            let mut state = self
                .audio_contexts
                .remove(&context_id)
                .unwrap_or_else(|| InnerAudioState::new(context_id.clone()));
            state.destroyed = true;
            self.destroyed_audio_contexts.insert(context_id, true);
            return Ok(state.snapshot(Some("destroy")));
        }

        if self
            .destroyed_audio_contexts
            .get(&context_id)
            .copied()
            .unwrap_or(false)
        {
            return Err(ProviderError::invalid(
                "wx.innerAudioContext context has been destroyed",
            ));
        }

        let state = self
            .audio_contexts
            .entry(context_id.clone())
            .or_insert_with(|| InnerAudioState::new(context_id));
        if state.destroyed {
            return Err(ProviderError::invalid(
                "wx.innerAudioContext context has been destroyed",
            ));
        }

        if command == "set" {
            if let Some(value) = payload.get("src") {
                state.src = value
                    .as_str()
                    .ok_or_else(|| {
                        ProviderError::invalid("innerAudioContext src must be a string")
                    })?
                    .to_owned();
            }
            if let Some(value) = payload.get("startTime") {
                state.start_time = nonnegative_number(value, "innerAudioContext startTime")?;
            }
            if let Some(value) = payload.get("autoplay") {
                state.autoplay = value.as_bool().ok_or_else(|| {
                    ProviderError::invalid("innerAudioContext autoplay must be a boolean")
                })?;
            }
            if let Some(value) = payload.get("loop") {
                state.looped = value.as_bool().ok_or_else(|| {
                    ProviderError::invalid("innerAudioContext loop must be a boolean")
                })?;
            }
            if let Some(value) = payload.get("volume") {
                let volume = nonnegative_number(value, "innerAudioContext volume")?;
                if volume > 1.0 {
                    return Err(ProviderError::invalid(
                        "innerAudioContext volume must be between 0 and 1",
                    ));
                }
                state.volume = volume;
            }
            if let Some(value) = payload.get("playbackRate") {
                let rate = nonnegative_number(value, "innerAudioContext playbackRate")?;
                if !(0.5..=2.0).contains(&rate) {
                    return Err(ProviderError::invalid(
                        "innerAudioContext playbackRate must be between 0.5 and 2",
                    ));
                }
                state.playback_rate = rate;
            }
            if let Some(value) = payload.get("obeyMuteSwitch") {
                state.obey_mute_switch = value.as_bool().ok_or_else(|| {
                    ProviderError::invalid("innerAudioContext obeyMuteSwitch must be a boolean")
                })?;
            }
            return Ok(state.snapshot(Some("set")));
        }

        let event = match command {
            "play" => {
                if state.src.trim().is_empty() {
                    return Err(ProviderError::invalid(
                        "innerAudioContext play requires src",
                    ));
                }
                state.paused = false;
                state.current_time = state.start_time;
                "play"
            }
            "pause" => {
                state.paused = true;
                "pause"
            }
            "stop" => {
                state.paused = true;
                state.current_time = 0.0;
                "stop"
            }
            "seek" => {
                let position = payload.get("position").ok_or_else(|| {
                    ProviderError::invalid("innerAudioContext seek requires position")
                })?;
                state.current_time = nonnegative_number(position, "innerAudioContext position")?;
                "seeked"
            }
            "snapshot" => return Ok(state.snapshot(None)),
            _ => {
                return Err(ProviderError::invalid(format!(
                    "innerAudioContext command {command} is unsupported"
                )))
            }
        };
        Ok(state.snapshot(Some(event)))
    }

    /// Execute one command for a `wx.createCameraContext` instance.
    ///
    /// Context creation and state transitions are deterministic and observable
    /// in the sandbox. Camera acquisition is deliberately host-owned: after
    /// permission and option validation, takePhoto/startRecord/stopRecord and
    /// frame streaming return a structured unsupported error instead of
    /// claiming a fabricated path or image buffer.
    pub(super) fn camera_context_call(
        &mut self,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context("wx.cameraContext", payload, context)?;
        let context_id = payload
            .get("contextId")
            .or_else(|| payload.get("context_id"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| ProviderError::invalid("wx.createCameraContext contextId is required"))?
            .to_owned();
        let command = payload
            .get("command")
            .or_else(|| payload.get("action"))
            .and_then(Value::as_str)
            .unwrap_or("snapshot");

        if command == "create" {
            if self
                .destroyed_camera_contexts
                .get(&context_id)
                .copied()
                .unwrap_or(false)
            {
                return Err(ProviderError::invalid(
                    "wx.createCameraContext context has been destroyed",
                ));
            }
            let state = self
                .camera_contexts
                .entry(context_id.clone())
                .or_insert_with(|| CameraContextState::new(context_id.clone()));
            return Ok(state.snapshot(None));
        }

        if command == "destroy" {
            let mut state = self.camera_contexts.remove(&context_id).ok_or_else(|| {
                ProviderError::invalid("wx.createCameraContext context not found")
            })?;
            state.destroyed = true;
            self.destroyed_camera_contexts.insert(context_id, true);
            return Ok(state.snapshot(Some("destroy")));
        }

        if self
            .destroyed_camera_contexts
            .get(&context_id)
            .copied()
            .unwrap_or(false)
        {
            return Err(ProviderError::invalid(
                "wx.createCameraContext context has been destroyed",
            ));
        }
        let camera_permitted = self.permitted("photos/camera");
        let state = self.camera_contexts.get_mut(&context_id).ok_or_else(|| {
            ProviderError::invalid("wx.createCameraContext context is not created")
        })?;
        if state.destroyed {
            return Err(ProviderError::invalid(
                "wx.createCameraContext context has been destroyed",
            ));
        }

        match command {
            "snapshot" => Ok(state.snapshot(None)),
            "takePhoto" => {
                if !camera_permitted {
                    return Err(ProviderError::permission("photos/camera"));
                }
                let quality = payload
                    .get("quality")
                    .map(|value| {
                        value.as_str().ok_or_else(|| {
                            ProviderError::invalid(
                                "wx.createCameraContext takePhoto quality must be high, normal, or low",
                            )
                        })
                    })
                    .transpose()?
                    .unwrap_or("high");
                if !matches!(quality, "high" | "normal" | "low") {
                    return Err(ProviderError::invalid(
                        "wx.createCameraContext takePhoto quality must be high, normal, or low",
                    ));
                }
                state.last_quality = quality.to_owned();
                Err(ProviderError {
                    code: ProviderErrorCode::Unsupported,
                    message: "wx.createCameraContext takePhoto requires a host camera provider"
                        .to_owned(),
                    retryable: false,
                })
            }
            "startRecord" => {
                if !camera_permitted {
                    return Err(ProviderError::permission("photos/camera"));
                }
                let timeout = payload
                    .get("timeout")
                    .map(|value| {
                        value.as_u64().filter(|value| (1..=60).contains(value)).ok_or_else(|| {
                            ProviderError::invalid(
                                "wx.createCameraContext startRecord timeout must be an integer between 1 and 60",
                            )
                        })
                    })
                    .transpose()?
                    .unwrap_or(30);
                state.record_timeout = timeout;
                Err(ProviderError {
                    code: ProviderErrorCode::Unsupported,
                    message: "wx.createCameraContext startRecord requires a host camera provider"
                        .to_owned(),
                    retryable: false,
                })
            }
            "stopRecord" => {
                if !camera_permitted {
                    return Err(ProviderError::permission("photos/camera"));
                }
                Err(ProviderError {
                    code: ProviderErrorCode::Unsupported,
                    message: "wx.createCameraContext stopRecord requires a host camera provider"
                        .to_owned(),
                    retryable: false,
                })
            }
            "frameStart" | "frameStop" => {
                if !camera_permitted {
                    return Err(ProviderError::permission("photos/camera"));
                }
                Err(ProviderError {
                    code: ProviderErrorCode::Unsupported,
                    message: "wx.createCameraContext onCameraFrame requires a host camera provider"
                        .to_owned(),
                    retryable: false,
                })
            }
            _ => Err(ProviderError::invalid(format!(
                "wx.createCameraContext command {command} is unsupported"
            ))),
        }
    }

    /// Execute one command for a `wx.createVideoContext` instance. The
    /// sandbox keeps transport and UI state deterministic while native hosts
    /// provide decoder, surface, fullscreen and orientation integration.
    pub(super) fn video_context_call(
        &mut self,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context("wx.videoContext", payload, context)?;
        let context_id = payload
            .get("contextId")
            .or_else(|| payload.get("context_id"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| ProviderError::invalid("wx.createVideoContext contextId is required"))?
            .to_owned();
        let command = payload
            .get("command")
            .or_else(|| payload.get("action"))
            .and_then(Value::as_str)
            .unwrap_or("snapshot");
        if command == "create" {
            if self
                .destroyed_video_contexts
                .get(&context_id)
                .copied()
                .unwrap_or(false)
            {
                return Err(ProviderError::invalid(
                    "wx.createVideoContext context has been destroyed",
                ));
            }
            let video_id = payload
                .get("videoId")
                .or_else(|| payload.get("video_id"))
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| ProviderError::invalid("wx.createVideoContext videoId is required"))?
                .to_owned();
            let state = self
                .video_contexts
                .entry(context_id.clone())
                .or_insert_with(|| VideoContextState::new(context_id.clone(), video_id));
            return Ok(state.snapshot(None));
        }
        if command == "destroy" {
            let mut state = self
                .video_contexts
                .remove(&context_id)
                .ok_or_else(|| ProviderError::invalid("wx.createVideoContext context not found"))?;
            state.destroyed = true;
            self.destroyed_video_contexts.insert(context_id, true);
            return Ok(state.snapshot(Some("destroy")));
        }
        if self
            .destroyed_video_contexts
            .get(&context_id)
            .copied()
            .unwrap_or(false)
        {
            return Err(ProviderError::invalid(
                "wx.createVideoContext context has been destroyed",
            ));
        }
        let state = self.video_contexts.get_mut(&context_id).ok_or_else(|| {
            ProviderError::invalid("wx.createVideoContext context is not created")
        })?;
        let event = match command {
            "play" => {
                state.playing = true;
                "play"
            }
            "pause" => {
                state.playing = false;
                "pause"
            }
            "stop" => {
                state.playing = false;
                state.position = 0.0;
                "stop"
            }
            "seek" => {
                let position = payload.get("position").ok_or_else(|| {
                    ProviderError::invalid("wx.createVideoContext seek requires position")
                })?;
                state.position = nonnegative_number(position, "video position")?;
                "seeked"
            }
            "playbackRate" => {
                let rate = payload.get("rate").ok_or_else(|| {
                    ProviderError::invalid("wx.createVideoContext playbackRate requires rate")
                })?;
                let rate = nonnegative_number(rate, "video playbackRate")?;
                if !(0.5..=2.0).contains(&rate) {
                    return Err(ProviderError::invalid(
                        "wx.createVideoContext playbackRate must be between 0.5 and 2",
                    ));
                }
                state.playback_rate = rate;
                "playbackRate"
            }
            "sendDanmu" => {
                let text = payload
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| {
                        ProviderError::invalid("wx.createVideoContext sendDanmu requires text")
                    })?;
                let mut item = json!({"text": text});
                if let Some(color) = payload.get("color") {
                    let color = color.as_str().ok_or_else(|| {
                        ProviderError::invalid("wx.createVideoContext danmu color must be a string")
                    })?;
                    item["color"] = Value::String(color.to_owned());
                }
                state.danmu.push(item);
                "sendDanmu"
            }
            "requestFullScreen" => {
                if let Some(direction) = payload.get("direction") {
                    let direction = direction.as_str().ok_or_else(|| {
                        ProviderError::invalid(
                            "wx.createVideoContext direction must be horizontal or vertical",
                        )
                    })?;
                    if !matches!(direction, "horizontal" | "vertical") {
                        return Err(ProviderError::invalid(
                            "wx.createVideoContext direction must be horizontal or vertical",
                        ));
                    }
                }
                state.fullscreen = true;
                "fullscreenchange"
            }
            "exitFullScreen" => {
                state.fullscreen = false;
                "fullscreenchange"
            }
            "showStatusBar" => {
                state.status_bar_visible = true;
                "showStatusBar"
            }
            "hideStatusBar" => {
                state.status_bar_visible = false;
                "hideStatusBar"
            }
            "snapshot" => return Ok(state.snapshot(None)),
            _ => {
                return Err(ProviderError::invalid(format!(
                    "wx.createVideoContext command {command} is unsupported"
                )))
            }
        };
        Ok(state.snapshot(Some(event)))
    }

    pub(super) fn ui_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.check_operation_context(name, payload, context)?;
        match name {
            "wx.showToast" => {
                let title = payload
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| ProviderError::invalid("wx.showToast requires title"))?;
                let icon = payload
                    .get("icon")
                    .and_then(Value::as_str)
                    .unwrap_or("success");
                if !matches!(icon, "success" | "error" | "loading" | "none") {
                    return Err(ProviderError::invalid(
                        "wx.showToast icon must be success, error, loading, or none",
                    ));
                }
                let duration = payload
                    .get("duration")
                    .and_then(Value::as_u64)
                    .unwrap_or(1500)
                    .min(10_000);
                self.ui.toast = Some(json!({
                    "title": title,
                    "icon": icon,
                    "duration": duration,
                    "mask": payload.get("mask").and_then(Value::as_bool).unwrap_or(false),
                }));
                Ok(json!({"errMsg": "showToast:ok"}))
            }
            "wx.hideToast" => {
                self.ui.toast = None;
                Ok(json!({"errMsg": "hideToast:ok"}))
            }
            "wx.showLoading" => {
                let title = payload
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| ProviderError::invalid("wx.showLoading requires title"))?;
                self.ui.loading = Some(json!({
                    "title": title,
                    "mask": payload.get("mask").and_then(Value::as_bool).unwrap_or(false),
                }));
                Ok(json!({"errMsg": "showLoading:ok"}))
            }
            "wx.hideLoading" => {
                self.ui.loading = None;
                Ok(json!({"errMsg": "hideLoading:ok"}))
            }
            "wx.showModal" => {
                let content = payload
                    .get("content")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ProviderError::invalid("wx.showModal requires content"))?;
                let title = payload.get("title").and_then(Value::as_str).unwrap_or("");
                let show_cancel = payload
                    .get("showCancel")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let result =
                    json!({"confirm": true, "cancel": !show_cancel, "errMsg": "showModal:ok"});
                self.ui.modal = Some(json!({
                    "title": title,
                    "content": content,
                    "showCancel": show_cancel,
                    "result": result,
                }));
                Ok(result)
            }
            "wx.showActionSheet" => {
                let items = payload
                    .get("itemList")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        ProviderError::invalid("wx.showActionSheet requires itemList")
                    })?;
                if items.is_empty() || items.iter().any(|item| item.as_str().is_none()) {
                    return Err(ProviderError::invalid(
                        "wx.showActionSheet itemList must contain at least one string",
                    ));
                }
                let result = json!({"tapIndex": 0, "errMsg": "showActionSheet:ok"});
                self.ui.action_sheet = Some(json!({"itemList": items, "result": result}));
                Ok(result)
            }
            // Scrolling is a Session/View mutation. A provider cannot claim
            // success by recording an intention without publishing pixels.
            "wx.pageScrollTo" => Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: "wx.pageScrollTo requires the session scrolling dispatcher".into(),
                retryable: false,
            }),
            "wx.setNavigationBarColor" => {
                let front = payload
                    .get("frontColor")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        ProviderError::invalid("wx.setNavigationBarColor requires frontColor")
                    })?;
                let background = payload
                    .get("backgroundColor")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        ProviderError::invalid("wx.setNavigationBarColor requires backgroundColor")
                    })?;
                if !is_hex_color(front) || !is_hex_color(background) {
                    return Err(ProviderError::invalid(
                        "wx.setNavigationBarColor colors must be #RRGGBB",
                    ));
                }
                self.ui.navigation_bar = Some(json!({
                    "frontColor": front,
                    "backgroundColor": background,
                    "animation": payload.get("animation").cloned().unwrap_or(Value::Null),
                }));
                Ok(json!({"errMsg": "setNavigationBarColor:ok"}))
            }
            "wx.showShareMenu" => {
                if let Some(value) = payload.get("withShareTicket") {
                    if !value.is_boolean() {
                        return Err(ProviderError::invalid(
                            "wx.showShareMenu withShareTicket must be a boolean",
                        ));
                    }
                }
                let menus = if let Some(value) = payload.get("menus") {
                    let list = value.as_array().ok_or_else(|| {
                        ProviderError::invalid("wx.showShareMenu menus must be an array")
                    })?;
                    let mut menus = Vec::new();
                    for item in list {
                        let name = item.as_str().ok_or_else(|| {
                            ProviderError::invalid("wx.showShareMenu menus must contain strings")
                        })?;
                        if !matches!(name, "shareAppMessage" | "shareTimeline") {
                            return Err(ProviderError::invalid(
                                "wx.showShareMenu menus must be shareAppMessage or shareTimeline",
                            ));
                        }
                        if !menus.iter().any(|existing: &String| existing == name) {
                            menus.push(name.to_owned());
                        }
                    }
                    Some(menus)
                } else {
                    None
                };
                self.ui.share_menu = Some(json!({
                    "withShareTicket": payload.get("withShareTicket").and_then(Value::as_bool).unwrap_or(false),
                    "menus": menus,
                }));
                Ok(json!({"errMsg": "showShareMenu:ok"}))
            }
            "wx.hideShareMenu" => {
                self.ui.share_menu = None;
                Ok(json!({"errMsg": "hideShareMenu:ok"}))
            }
            "wx.hideHomeButton" => {
                self.ui.home_button_hidden = true;
                Ok(json!({"errMsg": "hideHomeButton:ok"}))
            }
            "wx.setNavigationBarTitle" => {
                let title = payload
                    .get("title")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        ProviderError::invalid("wx.setNavigationBarTitle requires title")
                    })?;
                self.ui.navigation_bar_title = Some(title.to_owned());
                Ok(json!({"errMsg": "setNavigationBarTitle:ok"}))
            }
            _ => Err(ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: format!("provider {name} is not implemented"),
                retryable: false,
            }),
        }
    }
}

fn validate_optional_coordinate(
    payload: &Map<String, Value>,
    api: &str,
    key: &str,
    min: f64,
    max: f64,
) -> Result<(), ProviderError> {
    if payload.get(key).is_none() {
        return Ok(());
    }
    validate_required_coordinate(payload, api, key, min, max)
}

fn validate_required_coordinate(
    payload: &Map<String, Value>,
    api: &str,
    key: &str,
    min: f64,
    max: f64,
) -> Result<(), ProviderError> {
    let number = payload
        .get(key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
        .ok_or_else(|| {
            ProviderError::invalid(format!(
                "{api} {key} must be a number between {min} and {max}"
            ))
        })?;
    if !(min..=max).contains(&number) {
        return Err(ProviderError::invalid(format!(
            "{api} {key} must be a number between {min} and {max}"
        )));
    }
    Ok(())
}

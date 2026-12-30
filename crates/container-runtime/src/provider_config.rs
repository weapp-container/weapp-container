use super::*;
use std::str::FromStr;

impl SandboxProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_response(mut self, url: impl Into<String>, value: Value) -> Self {
        self.responses.insert(url.into(), value);
        self
    }

    pub fn grant(mut self, permission: impl Into<String>) -> Self {
        self.permissions.insert(permission.into(), true);
        self
    }

    /// Explicitly deny a capability in the deterministic sandbox. Network is
    /// allowed by default for backwards-compatible fixtures, while hosts can
    /// opt into deny-by-default by calling `deny("network")`.
    pub fn deny(mut self, permission: impl Into<String>) -> Self {
        self.permissions.insert(permission.into(), false);
        self
    }

    pub fn seed_file(mut self, path: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        self.files
            .insert(normalize_path(&path.into()), bytes.into());
        self
    }

    pub fn clipboard(&self) -> &str {
        &self.clipboard
    }

    /// Set the development location-update flag without the sandbox permission.
    /// Interactive development treats the launcher mock as consent.
    pub fn set_location_updates(&mut self, active: bool) {
        self.device.location_updates = active;
    }

    /// Configure the deterministic network snapshot used by
    /// `wx.getNetworkType`. The same closed set is accepted by native host
    /// adapters, so fixtures cannot accidentally depend on a browser-only
    /// network label.
    pub fn network_type(mut self, value: &str) -> Result<Self, ProviderError> {
        self.device.network_type = NetworkType::from_str(value)?;
        Ok(self)
    }

    /// Seed the keep-screen-on state without requiring a bridge call. This is
    /// useful when a host restores state after background/foreground changes.
    pub fn keep_screen_on(mut self, value: bool) -> Self {
        self.device.keep_screen_on = value;
        self
    }

    pub fn device_state(&self) -> &DeviceState {
        &self.device
    }

    /// Whether a development permission is currently granted.
    pub fn permission_allowed(&self, permission: &str) -> bool {
        match permission {
            "location" | "profile" => self.permitted(permission),
            "camera" | "photos/camera" => self.permitted("photos/camera"),
            "clipboard" | "device" => self.permissions.get(permission).copied().unwrap_or(true),
            _ => false,
        }
    }

    /// Grant or deny a development permission used by the launcher and player.
    pub fn set_named_permission(
        &mut self,
        permission: &str,
        granted: bool,
    ) -> Result<(), ProviderError> {
        let key = match permission {
            "location" | "profile" | "clipboard" | "device" => permission,
            "camera" | "photos/camera" => "photos/camera",
            _ => {
                return Err(ProviderError::invalid(
                    "permission must be location, camera, clipboard, device, or profile",
                ))
            }
        };
        self.permissions.insert(key.to_owned(), granted);
        Ok(())
    }

    /// Return the last validated cross-mini-program handoff accepted by the
    /// deterministic provider. Native hosts can use this request as the
    /// portable input to their own navigation surface.
    pub fn last_mini_program_redirect(&self) -> Option<&MiniProgramRedirectRequest> {
        self.last_mini_program_redirect.as_ref()
    }

    /// Return the last validated share request accepted by the deterministic
    /// provider. Native providers can use the same typed request to invoke
    /// their platform share surface and report its eventual lifecycle.
    pub fn last_share(&self) -> Option<&ShareRequest> {
        self.last_share.as_ref()
    }

    /// Configure the deterministic snapshot returned by `wx.getDeviceInfo`.
    /// Native providers can populate the same fields from their platform
    /// device service without changing the synchronous bridge contract.
    pub fn with_device_info(mut self, snapshot: DeviceInfoSnapshot) -> Self {
        self.device_info = snapshot;
        self
    }

    /// Fallible variant for hosts that want to reject invalid device metadata
    /// while constructing their provider. Runtime calls validate the snapshot
    /// again so the compatibility builder cannot silently produce a success.
    pub fn try_with_device_info(self, snapshot: DeviceInfoSnapshot) -> Result<Self, ProviderError> {
        snapshot.validate()?;
        Ok(self.with_device_info(snapshot))
    }

    pub fn device_info_snapshot(&self) -> &DeviceInfoSnapshot {
        &self.device_info
    }

    /// Configure the provider-owned part of the `wx.getSystemInfo*` snapshot.
    /// Host geometry and platform values continue to come from
    /// [`ProviderContext::host`].
    pub fn with_system_info(mut self, snapshot: SystemInfoSnapshot) -> Result<Self, ProviderError> {
        snapshot.validate()?;
        self.system_info = snapshot;
        Ok(self)
    }

    pub fn system_info_snapshot(&self) -> &SystemInfoSnapshot {
        &self.system_info
    }

    /// Return the latest deterministic UI state for host adapters and tests.
    pub fn ui_state(&self) -> &UiState {
        &self.ui
    }

    /// Configure the deterministic battery snapshot returned by
    /// `wx.getBatteryInfo`. Native providers can source the same shape from
    /// the host battery service instead.
    pub fn battery(mut self, level: u8, is_charging: bool) -> Self {
        self.battery_level = level.min(100);
        self.battery_charging = is_charging;
        self
    }

    /// Configure the deterministic screen brightness snapshot. Values are
    /// normalized to the API's inclusive 0..=1 range; invalid values are
    /// rejected so fixtures cannot accidentally claim a valid host result.
    pub fn screen_brightness(mut self, value: f64) -> Result<Self, ProviderError> {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err(ProviderError::invalid(
                "wx.setScreenBrightness value must be a finite number between 0 and 1",
            ));
        }
        self.screen_brightness = value;
        Ok(self)
    }

    pub fn screen_brightness_value(&self) -> f64 {
        self.screen_brightness
    }

    /// Configure the deterministic synchronous system-setting snapshot.
    /// Native providers can source the same fields from Bluetooth, location,
    /// Wi-Fi and device-orientation services.
    pub fn with_system_setting(mut self, snapshot: SystemSettingSnapshot) -> Self {
        self.system_setting = snapshot;
        self
    }

    pub fn system_setting_snapshot(&self) -> &SystemSettingSnapshot {
        &self.system_setting
    }

    /// Configure the deterministic subscription authorization snapshot used
    /// when `withSubscriptions` is requested by `wx.getSetting` or
    /// `wx.openSetting`.
    pub fn with_subscription_setting(
        mut self,
        snapshot: SubscriptionSettingSnapshot,
    ) -> Result<Self, ProviderError> {
        snapshot.validate()?;
        self.subscription_setting = snapshot;
        Ok(self)
    }

    pub fn subscription_setting_snapshot(&self) -> &SubscriptionSettingSnapshot {
        &self.subscription_setting
    }

    /// Configure the deterministic mini-program account snapshot returned by
    /// `wx.getAccountInfoSync`.
    pub fn with_account_info(
        mut self,
        app_id: impl Into<String>,
        env_version: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        self.account_info = MiniProgramAccountInfo {
            app_id: app_id.into(),
            env_version: env_version.into(),
            version: version.into(),
        };
        self
    }

    pub fn account_info_snapshot(&self) -> &MiniProgramAccountInfo {
        &self.account_info
    }

    /// Configure the deterministic `wx.getUserProfile` result used by
    /// conformance fixtures.  The profile is returned only when the host has
    /// explicitly granted the `profile` permission.
    pub fn with_user_profile(mut self, profile: UserProfileSnapshot) -> Self {
        self.user_profile = profile;
        self
    }

    pub fn user_profile_snapshot(&self) -> &UserProfileSnapshot {
        &self.user_profile
    }

    /// Configure the deterministic code returned by `wx.login`.
    ///
    /// Native providers can replace this with a platform-issued code while
    /// preserving the same provider and bridge result shape. Empty values
    /// are ignored so the sandbox never returns a malformed successful code.
    pub fn with_login_code(mut self, code: impl Into<String>) -> Self {
        let code = code.into();
        if !code.trim().is_empty() {
            self.login_code = code;
        }
        self
    }

    /// Seed whether the sandbox account session is currently valid. This is
    /// useful when a host restores a persisted login before app startup.
    pub fn with_account_session(mut self, valid: bool) -> Self {
        self.account_session_valid = valid;
        self
    }

    /// Return the current deterministic account-session state for host
    /// adapters and conformance assertions.
    pub fn account_session_valid(&self) -> bool {
        self.account_session_valid
    }

    /// Configure the deterministic extension configuration returned by
    /// `wx.getExtConfigSync` and `wx.getExtConfig`.
    pub fn with_ext_config(mut self, value: Value) -> Self {
        self.ext_config = value;
        self
    }

    pub fn ext_config_snapshot(&self) -> &ExtConfigSnapshot {
        &self.ext_config
    }

    /// Return a deterministic audio-context snapshot for conformance tests.
    /// The method intentionally exposes state only; audio output remains a
    /// host concern and is never fabricated by the sandbox.
    pub fn inner_audio_state(&self, context_id: &str) -> Option<&InnerAudioState> {
        self.audio_contexts.get(context_id)
    }

    /// Return the latest deterministic video-context state for conformance
    /// tests and host adapters. The actual decoder/surface remains host-owned.
    pub fn video_state(&self, context_id: &str) -> Option<&VideoContextState> {
        self.video_contexts.get(context_id)
    }

    /// Return the latest deterministic camera-context state for conformance
    /// tests and host adapters. Camera acquisition remains host-owned.
    pub fn camera_state(&self, context_id: &str) -> Option<&CameraContextState> {
        self.camera_contexts.get(context_id)
    }

    /// Return a deterministic socket snapshot for conformance tests and host
    /// adapters.  Socket transport itself remains provider-owned.
    pub fn socket_state(&self, socket_id: &str) -> Option<&SocketState> {
        self.sockets.get(socket_id)
    }
}

//! Preview integrations are chosen by their actual owner, not the existence
//! of an API name in the portable catalog. Optional Web features are granted
//! by the current presenter and withdrawn when that presenter retires.
use super::*;

pub(super) const BROWSER_COMMANDS: &[&str] = &[
    "wx.chooseMessageFile",
    "wx.openDocument",
    "wx.openAppAuthorizeSetting",
    "wx.saveFileToDisk",
    "wx.cropImage",
    "wx.editImage",
    "wx.showShareImageMenu",
    "wx.checkDeviceSupportHevc",
    "wx.getAvailableAudioSources",
    "wx.chooseContact",
    "wx.shareFileMessage",
    "wx.shareVideoMessage",
    "wx.startAccelerometer",
    "wx.stopAccelerometer",
    "wx.startGyroscope",
    "wx.stopGyroscope",
    "wx.startCompass",
    "wx.stopCompass",
    "wx.startDeviceMotionListening",
    "wx.stopDeviceMotionListening",
];

pub(super) const OBSERVATIONS: &[&str] = &[
    "BatteryInfoChange",
    "ThemeChange",
    "WindowStateChange",
    "KeyDown",
    "KeyUp",
    "KeyboardHeightChange",
    "NetworkWeakChange",
    "AudioInterruptionBegin",
    "AudioInterruptionEnd",
];

const PAGE_EVENTS: &[&str] = &["BeforePageLoad", "AfterPageLoad", "AppRouteDone"];
const WORKER: &[&str] = &[
    "wx.createWorker",
    "wx.preDownloadSubpackage",
    "object:Worker.postMessage",
    "object:Worker.terminate",
    "object:Worker.onMessage",
    "object:Worker.onError",
    "object:PreDownloadSubpackageTask.onProgressUpdate",
];
const CANVAS: &[&str] = &[
    "wx.canvasGetImageData",
    "wx.canvasPutImageData",
    "wx.canvasToTempFilePath",
];
const LOCAL: &[&str] = &[
    "wx.getRealtimeLogManager",
    "wx.reportAnalytics",
    "wx.reportEvent",
    "wx.reportMonitor",
    "wx.reportPerformance",
    "wx.setBackgroundFetchToken",
    "wx.getBackgroundFetchToken",
    "wx.getApiCategory",
    "wx.createCacheManager",
    "wx.getFuzzyLocation",
    "wx.onLocationChangeError",
    "wx.offLocationChangeError",
];
const OPTIONAL: &[(&str, &[&str])] = &[
    (
        "windowState",
        &["wx.onWindowStateChange", "wx.offWindowStateChange"],
    ),
    (
        "keyboard",
        &["wx.onKeyboardHeightChange", "wx.offKeyboardHeightChange"],
    ),
    (
        "networkWeak",
        &["wx.onNetworkWeakChange", "wx.offNetworkWeakChange"],
    ),
    ("theme", &["wx.onThemeChange", "wx.offThemeChange"]),
    (
        "audioSession",
        &[
            "wx.onAudioInterruptionBegin",
            "wx.offAudioInterruptionBegin",
            "wx.onAudioInterruptionEnd",
            "wx.offAudioInterruptionEnd",
        ],
    ),
    ("videoEncoder", &["wx.checkDeviceSupportHevc"]),
    ("pip", &["wx.checkIsPictureInPictureActive"]),
    ("save", &["wx.saveFileToDisk"]),
    ("contact", &["wx.chooseContact"]),
    ("share", &["wx.shareFileMessage", "wx.shareVideoMessage"]),
    (
        "motion",
        &[
            "wx.startAccelerometer",
            "wx.stopAccelerometer",
            "wx.onAccelerometerChange",
            "wx.offAccelerometerChange",
            "wx.startGyroscope",
            "wx.stopGyroscope",
            "wx.onGyroscopeChange",
            "wx.offGyroscopeChange",
        ],
    ),
    (
        "orientation",
        &[
            "wx.startCompass",
            "wx.stopCompass",
            "wx.onCompassChange",
            "wx.offCompassChange",
            "wx.startDeviceMotionListening",
            "wx.stopDeviceMotionListening",
            "wx.onDeviceMotionChange",
            "wx.offDeviceMotionChange",
        ],
    ),
    (
        "recorder",
        &[
            "wx.getRecorderManager",
            "wx.startRecord",
            "wx.stopRecord",
            "wx.getAvailableAudioSources",
            "object:RecorderManager.start",
            "object:RecorderManager.pause",
            "object:RecorderManager.resume",
            "object:RecorderManager.stop",
            "object:RecorderManager.onStart",
            "object:RecorderManager.onStop",
            "object:RecorderManager.onPause",
            "object:RecorderManager.onResume",
            "object:RecorderManager.onError",
            "object:RecorderManager.onInterruptionBegin",
        ],
    ),
];

pub(super) fn observer_event(name: &str) -> bool {
    name.strip_prefix("wx.on")
        .is_some_and(|event| OBSERVATIONS.contains(&event))
}

#[derive(Default)]
pub(super) struct Builtins {
    names: BTreeSet<&'static str>,
    optional: BTreeSet<&'static str>,
    pub(super) worker_bytes: usize,
}
impl Builtins {
    pub(super) fn browser() -> Self {
        let mut names = BTreeSet::new();
        names.extend(LOCAL.iter().chain(CANVAS).copied());
        names.extend(
            BROWSER_COMMANDS
                .iter()
                .copied()
                .filter(|name| !OPTIONAL.iter().any(|(_, apis)| apis.contains(name))),
        );
        for descriptor in host_api_catalog() {
            let name = descriptor.name.as_str();
            let event = name
                .strip_prefix("wx.on")
                .or_else(|| name.strip_prefix("wx.off"));
            if event.is_some_and(|e| {
                matches!(e, "KeyDown" | "KeyUp" | "BatteryInfoChange") || PAGE_EVENTS.contains(&e)
            }) || name.starts_with("object:RealtimeLogManager.")
                || name.starts_with("object:RealtimeTagLogManager.")
                || name.starts_with("object:CacheManager.")
            {
                names.insert(name);
            }
        }
        Self {
            names,
            ..Default::default()
        }
    }
    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().chain(&self.optional).copied()
    }
    pub(super) fn supports(&self, name: &str) -> bool {
        self.names.contains(name) || self.optional.contains(name)
    }
    pub(super) fn is_rpc(&self, name: &str) -> bool {
        (self.supports(name) && (BROWSER_COMMANDS.contains(&name) || CANVAS.contains(&name)))
            || name == "wx.previewCanvasDraw"
            || (name == "wx.previewRecorder" && self.optional.contains("wx.getRecorderManager"))
    }
}

impl Session {
    /// This hook is available to the embedding simulator only. The list of
    /// names is fixed here, never supplied by the browser or by AppService.
    pub fn set_preview_devices(&mut self, features: &[String]) -> Result<(), BridgeError> {
        if features.len() > OPTIONAL.len()
            || features
                .iter()
                .any(|f| !OPTIONAL.iter().any(|(key, _)| key == f))
        {
            return Err(BridgeError::invalid("unknown preview feature"));
        }
        let device_allowed = self.permission_snapshot()["device"] == true;
        let preview = self
            .preview_wx
            .as_mut()
            .filter(|p| p.browser)
            .ok_or_else(|| BridgeError::invalid("no preview browser"))?;
        let mut registered = BTreeSet::new();
        for &(key, apis) in OPTIONAL {
            if features.iter().any(|feature| feature == key)
                && (device_allowed
                    || matches!(
                        key,
                        "save" | "share" | "theme" | "windowState" | "videoEncoder" | "pip"
                    ))
                && !apis.iter().any(|api| preview.fixtures.contains_key(*api))
            {
                registered.extend(apis.iter().copied());
            }
        }
        if preview.builtins.optional != registered {
            preview.builtins.optional = registered;
            self.with_engine_host_turn(None, |session| session.sync_engine_capabilities())?;
        }
        Ok(())
    }

    /// Only verified scripts in the pack's declared workers root can enable it.
    pub fn enable_preview_worker(&mut self, bytes: usize) -> Result<(), BridgeError> {
        if self.initialized || bytes == 0 || self.config.engine != EngineKind::Quickjs {
            return Err(BridgeError::invalid("worker must precede QuickJS startup"));
        }
        let preview = self
            .preview_wx
            .as_mut()
            .filter(|p| p.browser)
            .ok_or_else(|| BridgeError::invalid("no preview browser"))?;
        let installation = preview
            .installation
            .as_mut()
            .ok_or_else(|| BridgeError::invalid("preview already installed"))?;
        if WORKER
            .iter()
            .any(|name| preview.fixtures.contains_key(*name))
        {
            return Err(BridgeError::invalid(
                "explicit Worker fixtures conflict with packaged scripts",
            ));
        }
        preview.builtins.names.extend(WORKER.iter().copied());
        preview.builtins.worker_bytes = bytes;
        installation["workerBytes"] = json!(bytes);
        Ok(())
    }

    pub fn preview_host_operation(&self, name: &str) -> bool {
        name == "wx.createWorker"
            && self
                .preview_wx
                .as_ref()
                .is_some_and(|p| p.builtins.supports(name))
    }

    pub(super) fn builtin_dependency(&self, name: &str) -> Option<&'static str> {
        match name {
            "wx.getFuzzyLocation" => Some("wx.getLocation"),
            "wx.onLocationChangeError" | "wx.offLocationChangeError" => {
                Some("wx.startLocationUpdate")
            }
            "wx.previewCanvasDraw" => Some("wx.createCanvasContext"),
            "wx.previewRecorder" => Some("wx.getRecorderManager"),
            "wx.preDownloadSubpackage" => Some("wx.createWorker"),
            "wx.createCacheManager" => Some("wx.request"),
            _ => None,
        }
    }
}

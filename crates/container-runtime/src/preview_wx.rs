//! Opt-in developer surface. A pack cannot opt itself into browser calls or
//! configure a simulated device. Fixtures never invoke a native service.
use super::*;

const DOM: &[&str] = &[
    "wx.pageScrollTo",
    "wx.getSelectedTextRange",
    "wx.hideKeyboard",
    "wx.setWindowSize",
    "wx.getRendererUserAgent",
    "wx.setEnableDebug",
    "wx.enableAlertBeforeUnload",
    "wx.disableAlertBeforeUnload",
    "wx.setTopBarText",
    "wx.getImageInfo",
    "wx.compressImage",
    "wx.getVideoInfo",
    "wx.previewImage",
    "wx.previewMedia",
    "wx.loadFontFace",
    "wx.preloadAssets",
];
const AUDIO: &[&str] = &[
    "wx.createInnerAudioContext",
    "wx.setInnerAudioOption",
    "wx.getBackgroundAudioManager",
    "wx.getBackgroundAudioPlayerState",
    "wx.playBackgroundAudio",
    "wx.pauseBackgroundAudio",
    "wx.stopBackgroundAudio",
    "wx.seekBackgroundAudio",
    "wx.onBackgroundAudioPlay",
    "wx.onBackgroundAudioPause",
    "wx.onBackgroundAudioStop",
    "wx.playVoice",
    "wx.pauseVoice",
    "wx.stopVoice",
    "wx.innerAudioContext",
];

fn audio_member(name: &str) -> bool {
    let Some((ty, member)) = name.split_once('.') else {
        return false;
    };
    let inner = ty == "object:InnerAudioContext";
    if !inner && ty != "object:BackgroundAudioManager" {
        return false;
    }
    if let Some(event) = member
        .strip_prefix("on")
        .or_else(|| member.strip_prefix("off").filter(|_| inner))
    {
        return matches!(
            event,
            "Canplay"
                | "Ended"
                | "Error"
                | "Pause"
                | "Play"
                | "Seeked"
                | "Seeking"
                | "Stop"
                | "TimeUpdate"
                | "Waiting"
        );
    }
    matches!(
        member,
        "src"
            | "startTime"
            | "playbackRate"
            | "currentTime"
            | "duration"
            | "buffered"
            | "paused"
            | "play"
            | "pause"
            | "stop"
            | "seek"
    ) || if inner {
        matches!(member, "destroy" | "autoplay" | "loop" | "volume")
    } else {
        matches!(
            member,
            "title" | "coverImgUrl" | "singer" | "epname" | "webUrl"
        )
    }
}

#[derive(Default)]
pub(super) struct PreviewWx {
    pub(super) browser: bool,
    pub(super) fixtures: BTreeMap<String, Value>,
    pub(super) builtins: preview_builtin::Builtins,
    audio_members: Vec<&'static str>,
    pub(super) installation: Option<Value>,
}

impl PreviewWx {
    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.fixtures
            .keys()
            .map(String::as_str)
            .chain(self.builtins.names())
            .chain(
                DOM.iter()
                    .chain(AUDIO)
                    .chain(&self.audio_members)
                    .copied()
                    .chain(["wx.chooseVideo"])
                    .filter(|_| self.browser),
            )
    }
}

// Catalog entries describe signatures, not authorization. Payment, wallet,
// order and card services belong to a trusted host SDK, never preview JSON.
fn sdk_only(name: &str) -> bool {
    let method = name.strip_prefix("wx.").unwrap_or(name);
    method.contains("Payment")
        || method.contains("SecureElementPass")
        || method.contains("TransitCard")
        || method.starts_with("object:GlobalPayment.")
        || method.starts_with("weappContainer.payment.")
        || method.starts_with("weappContainer.plugin.")
        || method.contains("VoIP")
        || method.starts_with("object:RewardedVideoAd.")
        || method.starts_with("object:InterstitialAd.")
        || method.starts_with("object:LivePusherContext.")
        || matches!(
            method,
            "createRewardedVideoAd"
                | "createInterstitialAd"
                | "getShowSplashAdStatus"
                | "createLivePusherContext"
                | "join1v1Chat"
                | "setEnable1v1Chat"
                | "requestFacialVerify"
                | "checkIsSupportFacialRecognition"
                | "requestSubscribeEmployeeMessage"
        )
        || matches!(
            method,
            "addCard"
                | "openCard"
                | "chooseInvoice"
                | "chooseInvoiceTitle"
                | "openStoreCouponDetail"
                | "openStoreOrderDetail"
                | "showRedPackage"
        )
}

fn descriptor(name: &str, fixture: &Value) -> Result<Value, BridgeError> {
    if sdk_only(name) {
        return Err(BridgeError::invalid(format!(
            "{name} requires a trusted host SDK, not a wx preview fixture"
        )));
    }
    let api = host_api_descriptor(name)
        .ok_or_else(|| BridgeError::invalid(format!("unknown preview API: {name}")))?;
    if api.owner != "host"
        || !(name.starts_with("wx.") || name.starts_with("object:"))
        || api.metadata.get("baseline").and_then(Value::as_str) != Some("included")
        || api.metadata.get("component") == Some(&Value::Bool(true))
    {
        return Err(BridgeError::invalid(format!(
            "not a preview host API: {name}"
        )));
    }
    let valid = fixture.as_object().is_some_and(|o| {
        o.len() == 1
            && (o
                .get("reject")
                .and_then(Value::as_str)
                .is_some_and(|v| !v.trim().is_empty() && v.len() <= 2048)
                || if api.kind == "subscription" {
                    o.get("events")
                        .and_then(Value::as_array)
                        .is_some_and(|events| {
                            events.len() <= 128
                                && events.iter().all(|e| {
                                    e.as_object().is_some_and(|entry| {
                                        entry.contains_key("value")
                                            && entry
                                                .keys()
                                                .all(|k| matches!(k.as_str(), "value" | "delayMs"))
                                            && entry.get("delayMs").is_none_or(|t| {
                                                t.as_u64().is_some_and(|ms| ms <= 60000)
                                            })
                                    })
                                })
                        })
                } else {
                    o.contains_key("resolve")
                })
    });
    if !valid {
        return Err(BridgeError::invalid(format!(
            "invalid fixture for {name}: expected one resolve, reject or subscription events"
        )));
    }
    let meta = &api.metadata;
    Ok(
        json!({"kind":api.kind,"receiver":meta.get("receiver"),"objectType":api.object_type,
        "property":meta.get("property"),"writable":meta.get("writable"),"counterpart":api.counterpart,
        "returns":meta.get("signatures").and_then(|s|s.pointer("/0/returns")),"fixture":fixture}),
    )
}

impl Session {
    /// Trusted, pre-init opt-in for the local developer simulator only. Never
    /// deserialized from app.init or a package's capability declarations.
    pub fn enable_preview_wx(
        &mut self,
        fixtures: &BTreeMap<String, Value>,
    ) -> Result<(), BridgeError> {
        if self.initialized
            || self.preview_wx.is_some()
            || self.host_services.config.is_some()
            || self.manifest.is_game()
            || self.config.host.platform != "simulator"
        {
            return Err(BridgeError::invalid(
                "wx preview requires a fresh simulator session",
            ));
        }
        if fixtures.len() > host_api_catalog().len()
            || serde_json::to_vec(fixtures)
                .map_err(|e| BridgeError::invalid(e.to_string()))?
                .len()
                > 256 * 1024
        {
            return Err(BridgeError::invalid("wx preview fixture budget exceeded"));
        }
        let browser = self.config.browser_view_enabled
            && self.config.renderer_override != Some(container_ir::RendererProfile::Skia);
        let mut preview = PreviewWx {
            browser,
            builtins: if browser {
                preview_builtin::Builtins::browser()
            } else {
                Default::default()
            },
            ..Default::default()
        };
        for (name, fixture) in fixtures {
            if DOM.contains(&name.as_str())
                || AUDIO.contains(&name.as_str())
                || audio_member(name)
                || preview.builtins.supports(name)
                || self.manifest.capabilities.contains_key(name)
                || name == "wx.chooseVideo"
            {
                return Err(BridgeError::invalid(format!(
                    "{name} already has a local provider or an explicit package policy"
                )));
            }
            let record = descriptor(name, fixture)?;
            if let Some(off) = record["counterpart"]
                .as_str()
                .filter(|n| n.rsplit('.').next().is_some_and(|m| m.starts_with("off")))
            {
                if !fixtures.contains_key(off)
                    && !self.manifest.capabilities.contains_key(off)
                    && host_api_descriptor(off).is_some()
                {
                    preview
                        .fixtures
                        .insert(off.into(), descriptor(off, &json!({"events":[]}))?);
                }
            }
            preview.fixtures.insert(name.clone(), record);
        }
        if browser {
            preview.audio_members = host_api_catalog()
                .iter()
                .filter(|d| audio_member(&d.name))
                .map(|d| d.name.as_str())
                .collect();
            for name in SYSTEM_TAB_BAR_APIS
                .into_iter()
                .chain(tab_bar::ITEM_APIS)
                .chain(preview_chrome::APIS)
                .chain(["wx.createIntersectionObserver"])
            {
                self.config
                    .capabilities
                    .entry(name.into())
                    .or_insert(CapabilitySupport::Partial);
            }
        }
        preview.fixtures.retain(|name, _| {
            self.config.capabilities.get(name) != Some(&CapabilitySupport::Unsupported)
                && distribution::showcase_capability_allowed(name)
        });
        let commands = DOM
            .iter()
            .chain(preview_builtin::BROWSER_COMMANDS)
            .filter(|name| browser && !preview.fixtures.contains_key(**name))
            .collect::<Vec<_>>();
        preview.installation = Some(json!({"fixtures":preview.fixtures, "commands":commands,
            "browser":browser,"audio":browser,"apiCategory":"default"}));
        self.preview_wx = Some(preview);
        self.invalidate_engine_host_environment();
        Ok(())
    }

    pub(super) fn preview_support(
        &self,
        name: &str,
        provider: &BTreeMap<String, CapabilitySupport>,
    ) -> Option<CapabilitySupport> {
        let preview = self.preview_wx.as_ref()?;
        if sdk_only(name) {
            return Some(CapabilitySupport::Unsupported);
        }
        let dom = preview.browser
            && (preview.builtins.supports(name)
                || preview.builtins.is_rpc(name)
                || name == "wx.chooseVideo"
                || DOM.contains(&name)
                || AUDIO.contains(&name)
                || audio_member(name));
        if !dom && !preview.fixtures.contains_key(name) {
            return None;
        }
        if self.host_calls.is_closed()
            || (dom && !self.browser_route_active() && name != "wx.pageScrollTo")
        {
            return Some(CapabilitySupport::Unsupported);
        }
        if name == "wx.pageScrollTo" {
            return None;
        }
        if dom
            && self.builtin_dependency(name).is_some_and(|dependency| {
                self.effective_capability_with_provider(dependency, provider)
                    == CapabilitySupport::Unsupported
            })
        {
            return Some(CapabilitySupport::Unsupported);
        }
        if name == "wx.chooseVideo"
            && ["wx.chooseMedia", "wx.getVideoInfo"].iter().any(|api| {
                self.effective_capability_with_provider(api, provider)
                    == CapabilitySupport::Unsupported
            })
        {
            return Some(CapabilitySupport::Unsupported);
        }
        Some(
            [
                self.manifest.capabilities.get(name),
                self.config.capabilities.get(name),
                provider.get(name),
            ]
            .into_iter()
            .flatten()
            .copied()
            .fold(CapabilitySupport::Partial, min_support),
        )
    }

    pub fn preview_browser_api(&self, name: &str) -> bool {
        self.preview_wx.as_ref().is_some_and(|p| {
            p.browser
                && (DOM.contains(&name)
                    || name == "wx.innerAudioContext"
                    || p.builtins.is_rpc(name))
        }) && self.browser_route_active()
    }

    pub(super) fn preview_handles(&self, name: &str) -> bool {
        self.preview_browser_api(name)
            || self.preview_host_operation(name)
            || self
                .preview_wx
                .as_ref()
                .is_some_and(|preview| preview.fixtures.contains_key(name))
    }

    fn preview_local_result(
        &mut self,
        name: &str,
        options: &Map<String, Value>,
    ) -> Result<Value, BridgeError> {
        if preview_chrome::APIS.contains(&name) {
            return self.preview_chrome_result(name, options);
        }
        let record = self
            .preview_wx
            .as_ref()
            .and_then(|p| p.fixtures.get(name))
            .ok_or_else(|| BridgeError::invalid("no local preview handler"))?;
        let fixture = &record["fixture"];
        if let Some(message) = fixture["reject"].as_str() {
            return Err(BridgeError::invalid(message));
        }
        fixture
            .get("resolve")
            .cloned()
            .ok_or_else(|| BridgeError::invalid("subscriptions require a JavaScript listener"))
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn preview_engine_call(
        &mut self,
        id: u64,
        name: &str,
        options: Map<String, Value>,
    ) -> Result<(), BridgeError> {
        if self.effective_capability(name) == CapabilitySupport::Unsupported {
            return self.resolve_engine_api(
                id,
                name,
                Err(BridgeError::new(
                    BridgeErrorCode::UnsupportedCapability,
                    format!("{name} unavailable"),
                )),
            );
        }
        if self.preview_browser_api(name) || self.preview_host_operation(name) {
            let result = self.provider_context(&options, 30000).and_then(|context| {
                self.queue_host_call(
                    name,
                    Value::Object(options),
                    context,
                    async_host::CallTargetKind::Engine {
                        id,
                        name: name.into(),
                    },
                )
            });
            return match result {
                Ok(_) => Ok(()),
                Err(e) => self.resolve_engine_api(id, name, Err(e)),
            };
        }
        let result = self.preview_local_result(name, &options);
        self.resolve_engine_api(id, name, result)
    }

    pub(super) fn preview_bridge_call(
        &mut self,
        request: &BridgeEnvelope,
        name: &str,
        options: &Map<String, Value>,
        support: CapabilitySupport,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        if self.preview_browser_api(name) || self.preview_host_operation(name) {
            let mut context = self.provider_context(options, 30000)?;
            if let Some(deadline) = request.deadline_ns {
                context.deadline_ns = Some(deadline.min(context.deadline_ns.unwrap_or(deadline)));
            }
            if request.cancel_token.is_some() {
                context.cancel_token.clone_from(&request.cancel_token);
            }
            let id = self.queue_host_call(
                name,
                Value::Object(options.clone()),
                context,
                async_host::CallTargetKind::Bridge {
                    request_id: request.request_id.clone(),
                    name: name.into(),
                },
            )?;
            return Ok(vec![self.response(
                request,
                json!({"ok":true,"pending":true,"callId":id,"name":name}),
            )]);
        }
        let result = self.preview_local_result(name, options)?;
        let mut messages = vec![self.response(
            request,
            json!({"ok":true,"name":name,"result":result,"support":support}),
        )];
        self.append_engine_effects(&mut messages)?;
        Ok(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wx_preview_cannot_be_a_payment_or_wallet_provider() {
        for name in [
            "wx.requestPayment",
            "wx.requestVirtualPayment",
            "wx.requestOrderPayment",
            "wx.addPaymentPassFinish",
            "wx.addPaymentPassGetCertificateData",
            "wx.rechargeTransitCard",
            "wx.canAddSecureElementPass",
            "wx.showRedPackage",
            "object:GlobalPayment.methodKey",
            "weappContainer.payment.request",
            "wx.createRewardedVideoAd",
            "object:RewardedVideoAd.show",
            "wx.createLivePusherContext",
            "wx.joinVoIPChat",
            "wx.requestFacialVerify",
            "weappContainer.plugin.billing.confirm",
        ] {
            let error = descriptor(name, &json!({"resolve":{"ok":true}})).unwrap_err();
            assert!(error.message.contains("trusted host SDK"), "{name}");
        }
    }

    #[cfg(feature = "quickjs-native")]
    #[test]
    fn wx_preview_grants_are_session_local_and_cannot_be_supplied_by_the_pack() {
        let source = r#"App({});
            exports.read = function() {
              return { payment: [typeof wx.requestPayment, wx.canIUse('requestPayment'),
                    typeof wx.addPaymentPassFinish, wx.canIUse('addPaymentPassFinish')],
                local: wx.canIUse('getExptInfoSync') ? wx.getExptInfoSync(['test']) : null,
                missing: wx.canIUse('getWeRunData'), installer: typeof __container_install_preview_wx };
            }"#;
        let mut manifest = ContainerManifestV1::default();
        manifest.compiler.commit = "wx-preview-contract".into();
        manifest.app.app_json = "app.json".into();
        manifest.app.entry_module = "app.js".into();
        manifest.modules.push(container_ir::Module {
            id: "module:app.js".into(),
            sha256: container_ir::hex_digest(source.as_bytes()),
            format: ModuleFormat::Commonjs,
            scope: container_ir::ModuleScope::App,
            dependencies: vec![],
        });
        for name in ["wx.requestPayment", "wx.addPaymentPassFinish"] {
            manifest
                .capabilities
                .insert(name.into(), CapabilitySupport::Full);
        }
        manifest.refresh_integrity().unwrap();
        for enabled in [true, false] {
            let config = SessionConfig {
                host: HostMetadata {
                    platform: "simulator".into(),
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut session = Session::new(manifest.clone(), config).unwrap();
            let mut fixtures = BTreeMap::new();
            if enabled {
                fixtures.insert(
                    "wx.getExptInfoSync".to_owned(),
                    json!({"resolve":{"test":42,"extra":false}}),
                );
            }
            session.enable_preview_wx(&fixtures).unwrap();
            let init = session.dispatch(BridgeEnvelope::request(
                "session-1",
                "init",
                op::APP_INIT,
                json!({"modules":[{"id":"module:app.js","source":source}]}),
            ));
            assert_eq!(init.messages[0].payload["ok"], true, "{init:?}");
            let values = session.dispatch(BridgeEnvelope::request(
                "session-1",
                "read",
                op::MODULE_CALL,
                json!({"moduleId":"module:app.js","export":"read","args":[]}),
            ));
            assert_eq!(
                values.messages[0].payload["result"][0],
                json!({
                    "payment":["undefined",false,"undefined",false],"local": if enabled {json!({"test":42})} else {Value::Null},
                    "missing":false, "installer":"undefined"
                }),
                "{values:?}"
            );
        }
    }

    #[test]
    fn wx_preview_accepts_only_catalogued_explicit_outcomes() {
        let name = "wx.onCompassChange";
        assert!(descriptor(name, &json!({"events":[{"value":{"direction":42}}]})).is_ok());
        for fixture in [
            json!({"resolve":{}}),
            json!({"events":[{"delayMs":5}]}),
            json!({"events":[{"delayMs":-1,"value":1}]}),
            json!({"reject":""}),
            json!({"resolve":1,"reject":"ambiguous"}),
        ] {
            assert!(descriptor(name, &fixture).is_err());
        }
        assert!(descriptor("wx.madeUp", &json!({"resolve":1})).is_err());
        assert!(descriptor("wx.setStorageSync", &json!({"resolve":1})).is_err());
    }
}

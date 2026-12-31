use super::*;
use crate::host_services::{HostApiDescriptor, HostServicesConfig, TrustedApplication};
use crate::plugin::{
    PluginApiDescriptor, PluginDescriptor, RuntimePlugin, PLUGIN_PROTOCOL_VERSION,
};
use crate::provider::{HostApiProvider, ProviderContext, ProviderStart};
use container_ir::CapabilitySupport;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const API: &str = "weappContainer.plugin.fixture.run";

struct FixturePlugin {
    descriptor: PluginDescriptor,
    provider: RecordingProvider,
}

impl FixturePlugin {
    fn new() -> Self {
        Self {
            descriptor: PluginDescriptor {
                id: "fixture".into(),
                version: "1.0.0".into(),
                protocol_version: PLUGIN_PROTOCOL_VERSION,
                apis: vec![PluginApiDescriptor {
                    descriptor: HostApiDescriptor {
                        name: API.into(),
                        kind: "async".into(),
                        owner: "plugin".into(),
                        permission: Some("fixture.run".into()),
                        factory: None,
                        object_type: None,
                        event: None,
                        counterpart: None,
                        metadata: BTreeMap::new(),
                    },
                    support: CapabilitySupport::Partial,
                }],
                component_namespaces: BTreeSet::new(),
            },
            provider: RecordingProvider::default(),
        }
    }
}

impl RuntimePlugin for FixturePlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.descriptor
    }

    fn into_provider(self: Box<Self>) -> Box<dyn HostApiProvider> {
        Box::new(self.provider)
    }
}

#[derive(Default)]
struct RecordingProvider {
    disabled: bool,
}

impl HostApiProvider for RecordingProvider {
    fn name(&self) -> &'static str {
        "fixture-plugin"
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        let level = if self.disabled {
            CapabilitySupport::Unsupported
        } else {
            CapabilitySupport::Full
        };
        BTreeMap::from([(API.into(), level)])
    }

    fn start_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> ProviderStart {
        assert!(!self.disabled);
        assert_eq!(name, API);
        if payload.get("defer") == Some(&Value::Bool(true)) {
            return ProviderStart::Pending;
        }
        ProviderStart::Ready(self.call(name, payload, context))
    }

    fn call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, crate::provider::ProviderError> {
        assert_eq!(name, API);
        let doubled = payload
            .get("value")
            .and_then(Value::as_i64)
            .and_then(|n| n.checked_mul(2))
            .ok_or_else(|| ProviderError::permission("private provider diagnostic"))?;
        Ok(json!({
            "doubled": doubled,
            "sessionId": context.session_id,
            "deadlineNs": context.deadline_ns,
            "cancelToken": context.cancel_token,
        }))
    }
}

fn manifest() -> ContainerManifestV1 {
    let mut manifest = ContainerManifestV1::default();
    manifest.compiler.commit = "plugin-session-tests".into();
    manifest.app.app_json = "app.json".into();
    manifest.app.entry_module = "app.js".into();
    manifest.refresh_integrity().unwrap();
    manifest
}

fn host_config(manifest: &ContainerManifestV1, apis: &[&str]) -> HostServicesConfig {
    HostServicesConfig {
        application: TrustedApplication {
            host_app_id: "host".into(),
            tenant_id: "tenant".into(),
            publisher_id: "publisher".into(),
            app_id: "app".into(),
            environment: "trial".into(),
            version: "1.0.0".into(),
            pack_root: manifest.integrity.root.clone(),
        },
        account: HostAccount::default(),
        apis: apis.iter().map(|api| (*api).into()).collect(),
        sync_values: BTreeMap::new(),
    }
}

#[test]
fn registered_plugin_descriptor_enters_host_configuration_and_negotiation() {
    let mut session = Session::new(manifest(), SessionConfig::default()).unwrap();
    session
        .register_plugin(Box::new(FixturePlugin::new()))
        .unwrap();
    assert_eq!(
        session.provider.capabilities()[API],
        CapabilitySupport::Partial,
        "capability negotiation must use the plugin descriptor"
    );
    let config = host_config(session.manifest(), &[API]);
    session.configure_host_services(config).unwrap();
    assert!(session.host_services.registered.contains(API));
    assert_eq!(
        session.provider.capabilities()[API],
        CapabilitySupport::Partial
    );
}

#[test]
fn unregistered_plugin_api_is_rejected_and_duplicate_api_is_atomic() {
    let mut session = Session::new(manifest(), SessionConfig::default()).unwrap();
    assert!(session
        .configure_host_services(host_config(session.manifest(), &[API]))
        .is_err());

    session
        .register_plugin(Box::new(FixturePlugin::new()))
        .unwrap();
    let mut duplicate = FixturePlugin::new();
    duplicate.descriptor.apis[0].descriptor.name = "weappContainer.plugin.fixture.other".into();
    assert!(session.register_plugin(Box::new(duplicate)).is_err());
    assert_eq!(session.provider.api_descriptors().len(), 1);
}

#[test]
fn plugin_allowlist_rejects_duplicates_and_non_rpc_descriptors() {
    let mut session = Session::new(manifest(), SessionConfig::default()).unwrap();
    let mut plugin = FixturePlugin::new();
    let mut object = plugin.descriptor.apis[0].clone();
    object.descriptor.name = "weappContainer.plugin.fixture.create".into();
    object.descriptor.kind = "object".into();
    plugin.descriptor.apis.push(object);
    session.register_plugin(Box::new(plugin)).unwrap();
    for apis in [
        vec![API, API],
        vec!["weappContainer.plugin.fixture.create"],
        vec!["weappContainer.plugin.fixture.*"],
    ] {
        assert!(session
            .configure_host_services(host_config(session.manifest(), &apis))
            .is_err());
    }
    session
        .configure_host_services(host_config(session.manifest(), &[API]))
        .unwrap();
    assert_eq!(
        session.effective_capability(API),
        CapabilitySupport::Partial
    );
}

#[test]
fn plugin_registration_is_closed_after_configuration_or_app_init() {
    let mut configured = Session::new(manifest(), SessionConfig::default()).unwrap();
    configured
        .register_plugin(Box::new(FixturePlugin::new()))
        .unwrap();
    configured
        .configure_host_services(host_config(configured.manifest(), &[API]))
        .unwrap();
    assert!(configured
        .register_plugin(Box::new(FixturePlugin::new()))
        .is_err());

    let mut initialized = Session::new(manifest(), SessionConfig::default()).unwrap();
    // The native engine is feature-gated in this crate's default test build;
    // set the same lifecycle fence that a successful app.init establishes.
    initialized.initialized = true;
    assert!(initialized
        .register_plugin(Box::new(FixturePlugin::new()))
        .is_err());
}

#[test]
fn configured_plugin_provider_receives_the_session_context() {
    let mut session = Session::new(manifest(), SessionConfig::default()).unwrap();
    session
        .register_plugin(Box::new(FixturePlugin::new()))
        .unwrap();
    session
        .configure_host_services(host_config(session.manifest(), &[API]))
        .unwrap();

    let context = ProviderContext {
        session_id: "session-7".into(),
        deadline_ns: Some(123),
        cancel_token: Some("cancel-7".into()),
        ..ProviderContext::default()
    };
    let payload = Map::from_iter([(String::from("value"), json!(7))]);
    let result = session.provider.start_call(API, &payload, &context);
    assert_eq!(
        result,
        ProviderStart::Ready(Ok(json!({
            "doubled": 14,
            "sessionId": "session-7",
            "deadlineNs": 123,
            "cancelToken": "cancel-7"
        })))
    );
}

fn dispatch(session: &mut Session, op: &str, payload: Value) -> Value {
    let request =
        BridgeEnvelope::request(session.config().session_id.clone(), "client", op, payload);
    session.dispatch(request).messages.remove(0).payload
}

#[test]
fn bridge_calls_enforce_the_allowlist_and_provider_limits_even_for_declared_names() {
    for (installed, allowed, descriptor, provider, policy) in [
        (false, false, true, true, true),
        (true, false, true, true, true),
        (true, true, false, true, true),
        (true, true, true, false, true),
        (true, true, true, true, false),
    ] {
        let mut manifest = manifest();
        manifest
            .capabilities
            .insert(API.into(), CapabilitySupport::Full);
        manifest.refresh_integrity().unwrap();
        let mut config = SessionConfig::default();
        if !policy {
            config
                .capabilities
                .insert(API.into(), CapabilitySupport::Unsupported);
        }
        let mut session = Session::new(manifest, config).unwrap();
        assert!(session.set_host_methods(vec![API.into()]).is_err());
        if installed {
            let mut plugin = FixturePlugin::new();
            if !descriptor {
                plugin.descriptor.apis[0].support = CapabilitySupport::Unsupported;
            }
            plugin.provider.disabled = !provider;
            session.register_plugin(Box::new(plugin)).unwrap();
        }
        let apis: &[&str] = if allowed { &[API] } else { &[] };
        session
            .configure_host_services(host_config(session.manifest(), apis))
            .unwrap();
        assert_eq!(dispatch(&mut session, op::APP_INIT, json!({}))["ok"], true);
        let visible = dispatch(
            &mut session,
            op::API_CALL,
            json!({"name":"wx.canIUse","target":API}),
        );
        assert_eq!(visible["result"], false);
        let response = dispatch(&mut session, op::API_CALL, json!({"name": API, "value": 4}));
        assert_eq!(response["error"]["code"], "ERR_UNSUPPORTED_CAPABILITY");
        assert!(session.take_host_requests().is_empty());
    }
}

#[test]
fn bridge_plugin_uses_the_real_provider_and_pending_calls_have_native_ownership() {
    let mut session = Session::new(manifest(), SessionConfig::default()).unwrap();
    session
        .register_plugin(Box::new(FixturePlugin::new()))
        .unwrap();
    session
        .configure_host_services(host_config(session.manifest(), &[API]))
        .unwrap();
    assert_eq!(dispatch(&mut session, op::APP_INIT, json!({}))["ok"], true);
    let ready = dispatch(
        &mut session,
        op::API_CALL,
        json!({"name":API,"value":9,"cancelToken":"one"}),
    );
    assert_eq!(ready["result"]["doubled"], 18);
    assert_eq!(ready["result"]["cancelToken"], "one");
    assert!(ready["result"]["deadlineNs"].is_u64());
    assert!(session.take_host_requests().is_empty());

    let expired = dispatch(
        &mut session,
        op::API_CALL,
        json!({"name":API,"deadlineNs":1}),
    );
    assert_eq!(expired["error"]["code"], "ERR_TIMEOUT");
    dispatch(&mut session, op::CANCEL, json!({"cancelToken":"stopped"}));
    let cancelled = dispatch(
        &mut session,
        op::API_CALL,
        json!({"name":API,"cancelToken":"stopped"}),
    );
    assert_eq!(cancelled["error"]["code"], "ERR_CANCELLED");
    let failure = dispatch(&mut session, op::API_CALL, json!({"name": API}));
    assert_eq!(failure["error"]["code"], "ERR_PERMISSION_DENIED");
    assert!(!failure.to_string().contains("private provider diagnostic"));

    let pending = dispatch(
        &mut session,
        op::API_CALL,
        json!({"name":API,"defer":true,"cancelToken":"two"}),
    );
    let requests = session.take_host_requests();
    let [HostRequest::Call {
        call_id,
        method,
        context: Some(context),
        ..
    }] = requests.as_slice()
    else {
        panic!("expected one native request, got {requests:?}");
    };
    assert_eq!(pending["callId"], call_id.as_str());
    assert_eq!(method, API);
    assert_eq!(context.application.app_id, "app");
    assert_eq!(context.api, API);
    assert_eq!(context.cancel_token.as_deref(), Some("two"));
    let batch = session.poll_host_timeouts(u64::MAX).unwrap();
    let event = batch
        .messages
        .iter()
        .find(|message| message.op == op::API_RESULT)
        .unwrap();
    assert_eq!(event.payload["requestId"], "client");
    assert_eq!(event.payload["error"]["code"], "ERR_TIMEOUT");
    assert_eq!(
        session.take_host_requests(),
        vec![HostRequest::Cancel {
            call_id: call_id.clone()
        }]
    );
    assert!(session
        .complete_host_call(call_id, Ok(json!(99)))
        .unwrap()
        .messages
        .is_empty());
}

#[cfg(feature = "quickjs-native")]
#[test]
fn quickjs_plugin_invocation_and_direct_effects_share_admission_and_settlement() {
    let source = r#"
        App({});
        const api = 'weappContainer.plugin.fixture.run';
        const unknown = 'weappContainer.plugin.fixture.private';
        const log = {};
        exports.run = () => {
            const invoke = (field, promise) => promise.then(
                value => { log[field] = value; },
                error => { log[field] = error; }
            );
            invoke('allowed', weappContainer.invoke(api, {value: 6}, {cancelToken: 'first'}));
            invoke('direct', __container_api_call(api, {value: 11}));
            invoke('missing', weappContainer.invoke(unknown, {}));
            invoke('blocked', __container_api_call(unknown, {defer: true}));
            invoke('invalid', weappContainer.invoke(api, 42));
            invoke('failed', weappContainer.invoke(api, {}));
            invoke('deferred', weappContainer.invoke(api, {defer: true}, {cancelToken: 'second'}));
            return {allowed: wx.canIUse(api), unknown: wx.canIUse(unknown), global: typeof wx.plugin};
        };
        exports.read = () => log;
    "#;
    let mut manifest = manifest();
    manifest.modules.push(container_ir::Module {
        id: "module:app.js".into(),
        sha256: container_ir::hex_digest(source.as_bytes()),
        format: ModuleFormat::Commonjs,
        scope: container_ir::ModuleScope::App,
        dependencies: vec![],
    });
    manifest.refresh_integrity().unwrap();
    let mut session = Session::new(manifest, SessionConfig::default()).unwrap();
    session
        .register_plugin(Box::new(FixturePlugin::new()))
        .unwrap();
    session
        .configure_host_services(host_config(session.manifest(), &[API]))
        .unwrap();
    let init = dispatch(
        &mut session,
        op::APP_INIT,
        json!({"modules":[{"id":"module:app.js","source":source}]}),
    );
    assert_eq!(init["ok"], true, "{init}");
    let call = |session: &mut Session, export: &str| {
        let result = dispatch(
            session,
            op::MODULE_CALL,
            json!({"moduleId":"module:app.js","export":export}),
        );
        assert_eq!(result["ok"], true, "{result}");
        result["result"][0].clone()
    };
    assert_eq!(
        call(&mut session, "run"),
        json!({"allowed":true,"unknown":false,"global":"undefined"})
    );
    let requests = session.take_host_requests();
    let [HostRequest::Call {
        call_id,
        method,
        payload,
        cancel_token,
        ..
    }] = requests.as_slice()
    else {
        panic!("expected one deferred invocation, got {requests:?}");
    };
    assert_eq!(method, API);
    assert_eq!(payload, &json!({"defer": true}));
    assert_eq!(cancel_token.as_deref(), Some("second"));
    session
        .complete_host_api_call(
            call_id,
            Err(HostApiFailure {
                code: ProviderErrorCode::PermissionDenied,
                message: "private transport diagnostic".into(),
                details: BTreeMap::from([("secret".into(), json!("private metadata"))]),
                retryable: false,
            }),
        )
        .unwrap();
    let log = call(&mut session, "read");
    assert_eq!(log["allowed"]["doubled"], 12);
    assert_eq!(log["allowed"]["cancelToken"], "first");
    assert_eq!(log["direct"]["doubled"], 22);
    for key in ["missing", "blocked"] {
        assert_eq!(log[key]["code"], "ERR_UNSUPPORTED_CAPABILITY");
    }
    assert_eq!(log["invalid"]["code"], "ERR_INVALID_REQUEST");
    for key in ["failed", "deferred"] {
        assert_eq!(log[key]["code"], "ERR_PERMISSION_DENIED");
        assert!(!log[key].to_string().contains("private"));
    }
}

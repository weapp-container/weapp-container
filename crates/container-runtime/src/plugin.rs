//! Trusted, build-time runtime plugins.
//!
//! Plugins extend the host-provider boundary without adding platform-specific
//! implementations to the portable runtime. A host must register every plugin
//! before host services are configured or AppService initialization starts.

use crate::host_services::{host_api_descriptor, HostApiDescriptor};
use crate::provider::{
    HostApiProvider, NetworkType, ProviderContext, ProviderError, ProviderErrorCode, ProviderStart,
};
use crate::{async_host, deadline_expired, min_support, provider_bridge_error, Session};
use container_bridge::{BridgeError, BridgeErrorCode};
use container_ir::CapabilitySupport;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const PLUGIN_PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginApiDescriptor {
    pub descriptor: HostApiDescriptor,
    pub support: CapabilitySupport,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginDescriptor {
    pub id: String,
    pub version: String,
    pub protocol_version: u32,
    #[serde(default)]
    pub apis: Vec<PluginApiDescriptor>,
    #[serde(default)]
    pub component_namespaces: BTreeSet<String>,
}

impl PluginDescriptor {
    /// This entire namespace is reserved even when no plugin is installed.
    pub fn is_reserved_name(name: &str) -> bool {
        name == "weappContainer.plugin" || name.starts_with("weappContainer.plugin.")
    }

    pub fn valid_id(value: &str) -> bool {
        !value.is_empty()
            && value.len() <= 48
            && value.as_bytes()[0].is_ascii_lowercase()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    }

    /// Parse an exact guest-invokable name, not a wildcard or a namespace.
    pub fn api_id(name: &str) -> Option<&str> {
        let (id, method) = name
            .strip_prefix("weappContainer.plugin.")?
            .split_once('.')?;
        (name.len() <= 128 && Self::valid_id(id) && method.split('.').all(valid_identifier))
            .then_some(id)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("plugin descriptor is invalid: {0}")]
    InvalidDescriptor(String),
    #[error("plugin id is already registered: {0}")]
    DuplicatePlugin(String),
    #[error("plugin API conflicts with an existing API: {0}")]
    ApiConflict(String),
}

/// A trusted plugin supplies metadata and one host provider. The host owns the
/// plugin instance and must compile it into the embedding binary.
pub trait RuntimePlugin: Send {
    fn descriptor(&self) -> &PluginDescriptor;
    fn into_provider(self: Box<Self>) -> Box<dyn HostApiProvider>;
}

struct RegisteredPlugin {
    descriptor: PluginDescriptor,
    provider: Box<dyn HostApiProvider>,
}

/// Routes namespaced plugin APIs to their registered provider and leaves all
/// other calls with the ordinary host provider. This keeps plugin state behind
/// the same deadline, cancellation and structured-error boundary.
pub struct PluginHostProvider {
    fallback: Box<dyn HostApiProvider>,
    plugins: BTreeMap<String, RegisteredPlugin>,
    api_owner: BTreeMap<String, (String, usize)>,
}

impl PluginHostProvider {
    pub fn new(fallback: Box<dyn HostApiProvider>) -> Self {
        Self {
            fallback,
            plugins: BTreeMap::new(),
            api_owner: BTreeMap::new(),
        }
    }

    pub fn set_fallback(&mut self, fallback: Box<dyn HostApiProvider>) {
        self.fallback = fallback;
    }

    pub(super) fn wrap_fallback(
        &mut self,
        wrap: impl FnOnce(Box<dyn HostApiProvider>) -> Box<dyn HostApiProvider>,
    ) {
        // The trait object has no default. Keep the slot fail-closed if the
        // host unwinds while taking ownership of the existing provider.
        let unconfigured: Box<dyn HostApiProvider> = Box::<crate::StrictHostProvider>::default();
        let provider = std::mem::replace(&mut self.fallback, unconfigured);
        self.fallback = wrap(provider);
    }

    pub fn register_plugin(&mut self, plugin: Box<dyn RuntimePlugin>) -> Result<(), PluginError> {
        let descriptor = plugin.descriptor().clone();
        validate_descriptor(&descriptor)?;
        if self.plugins.contains_key(&descriptor.id) {
            return Err(PluginError::DuplicatePlugin(descriptor.id));
        }
        for api in &descriptor.apis {
            let name = &api.descriptor.name;
            if self.api_owner.contains_key(name) || host_api_descriptor(name).is_some() {
                return Err(PluginError::ApiConflict(name.clone()));
            }
        }
        let id = descriptor.id.clone();
        for (index, api) in descriptor.apis.iter().enumerate() {
            self.api_owner
                .insert(api.descriptor.name.clone(), (id.clone(), index));
        }
        self.plugins.insert(
            id,
            RegisteredPlugin {
                descriptor,
                provider: plugin.into_provider(),
            },
        );
        Ok(())
    }

    pub fn api_descriptors(&self) -> BTreeMap<String, HostApiDescriptor> {
        self.plugins
            .values()
            .flat_map(|plugin| {
                plugin
                    .descriptor
                    .apis
                    .iter()
                    .map(|api| (api.descriptor.name.clone(), api.descriptor.clone()))
            })
            .collect()
    }

    pub fn descriptors(&self) -> impl Iterator<Item = &PluginDescriptor> {
        self.plugins.values().map(|plugin| &plugin.descriptor)
    }

    pub(super) fn api_descriptor(&self, name: &str) -> Option<&HostApiDescriptor> {
        let (owner, index) = self.api_owner.get(name)?;
        let api = self.plugins.get(owner)?.descriptor.apis.get(*index)?;
        Some(&api.descriptor)
    }

    fn route(&mut self, name: &str) -> Result<&mut dyn HostApiProvider, ProviderError> {
        if !PluginDescriptor::is_reserved_name(name) {
            return Ok(self.fallback.as_mut());
        }
        let plugin = self
            .api_owner
            .get(name)
            .and_then(|(owner, _)| self.plugins.get_mut(owner))
            .ok_or_else(|| ProviderError {
                code: ProviderErrorCode::Unsupported,
                message: "plugin API is not registered".into(),
                retryable: false,
            })?;
        Ok(plugin.provider.as_mut())
    }
}

impl HostApiProvider for PluginHostProvider {
    fn stable_sync_capabilities(&self) -> bool {
        self.plugins.is_empty() && self.fallback.stable_sync_capabilities()
    }

    fn name(&self) -> &'static str {
        if self.plugins.is_empty() {
            self.fallback.name()
        } else {
            "plugin-router"
        }
    }

    fn capabilities(&self) -> BTreeMap<String, CapabilitySupport> {
        let mut capabilities = self.fallback.capabilities();
        for plugin in self.plugins.values() {
            for api in &plugin.descriptor.apis {
                capabilities.insert(api.descriptor.name.clone(), api.support);
            }
        }
        capabilities
    }

    fn capabilities_for_host(
        &self,
        host: &crate::HostMetadata,
    ) -> BTreeMap<String, CapabilitySupport> {
        let mut capabilities = self.fallback.capabilities_for_host(host);
        for plugin in self.plugins.values() {
            let provider_capabilities = plugin.provider.capabilities_for_host(host);
            for api in &plugin.descriptor.apis {
                let support = provider_capabilities
                    .get(&api.descriptor.name)
                    .copied()
                    .map_or(api.support, |level| min_support(api.support, level));
                capabilities.insert(api.descriptor.name.clone(), support);
            }
        }
        capabilities
    }

    fn sync_file_snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.fallback.sync_file_snapshot()
    }

    fn supports_sync_filesystem(&self) -> bool {
        self.fallback.supports_sync_filesystem()
    }

    fn provider_file(&self, path: &str) -> Option<Vec<u8>> {
        self.fallback.provider_file(path)
    }

    fn store_provider_file(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), ProviderError> {
        self.fallback.store_provider_file(path, bytes)
    }

    fn cancel(&mut self, token: &str) -> bool {
        let mut cancelled = self.fallback.cancel(token);
        for plugin in self.plugins.values_mut() {
            cancelled |= plugin.provider.cancel(token);
        }
        cancelled
    }

    fn update_network_type(&mut self, network_type: NetworkType) -> Result<(), ProviderError> {
        self.fallback.update_network_type(network_type)?;
        for plugin in self.plugins.values_mut() {
            plugin.provider.update_network_type(network_type)?;
        }
        Ok(())
    }

    fn current_network_type(&self) -> NetworkType {
        self.fallback.current_network_type()
    }

    fn device_snapshot(&self) -> Value {
        self.fallback.device_snapshot()
    }

    fn set_screen_brightness(&mut self, value: f64) -> Result<(), ProviderError> {
        self.fallback.set_screen_brightness(value)
    }

    fn set_battery(&mut self, level: u8, charging: bool) -> Result<(), ProviderError> {
        self.fallback.set_battery(level, charging)
    }

    fn permission_snapshot(&self) -> Value {
        self.fallback.permission_snapshot()
    }

    fn set_permission(&mut self, permission: &str, granted: bool) -> Result<(), ProviderError> {
        self.fallback.set_permission(permission, granted)
    }

    fn location_updates_active(&self) -> bool {
        self.fallback.location_updates_active()
    }

    fn clipboard_text(&self) -> String {
        self.fallback.clipboard_text()
    }

    fn replace_clipboard(&mut self, text: String) -> Result<(), ProviderError> {
        self.fallback.replace_clipboard(text)
    }

    fn start_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> ProviderStart {
        match self.route(name) {
            Ok(provider) => provider.start_call(name, payload, context),
            Err(error) => ProviderStart::Ready(Err(error)),
        }
    }

    fn call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<Value, ProviderError> {
        self.route(name)?.call(name, payload, context)
    }
}

fn validate_descriptor(descriptor: &PluginDescriptor) -> Result<(), PluginError> {
    if descriptor.protocol_version != PLUGIN_PROTOCOL_VERSION {
        return Err(PluginError::InvalidDescriptor(format!(
            "unsupported protocol version {}",
            descriptor.protocol_version
        )));
    }
    if !PluginDescriptor::valid_id(&descriptor.id) {
        return Err(PluginError::InvalidDescriptor(
            "id must be 1-48 lowercase ASCII letters, digits or underscores and start with a letter"
                .into(),
        ));
    }
    if descriptor.version.trim().is_empty() || descriptor.version.len() > 128 {
        return Err(PluginError::InvalidDescriptor(
            "version must be nonempty and at most 128 bytes".into(),
        ));
    }
    let mut names = BTreeSet::new();
    for api in &descriptor.apis {
        let name = &api.descriptor.name;
        if PluginDescriptor::api_id(name) != Some(descriptor.id.as_str())
            || api.descriptor.owner != "plugin"
        {
            return Err(PluginError::InvalidDescriptor(format!(
                "API {name} must be a plugin-owned namespaced API"
            )));
        }
        if !names.insert(name) {
            return Err(PluginError::InvalidDescriptor(format!(
                "duplicate API {name}"
            )));
        }
    }
    for namespace in &descriptor.component_namespaces {
        let expected = format!("plugin://{}/", descriptor.id);
        if !namespace.starts_with(&expected) || namespace.len() == expected.len() {
            return Err(PluginError::InvalidDescriptor(format!(
                "component namespace {namespace} must stay under {expected}"
            )));
        }
    }
    Ok(())
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.as_bytes()[0].is_ascii_alphabetic()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

// Plugin errors can contain transport diagnostics. Preserve the public status
// and retry policy, never a provider's private message or native detail fields.
pub(super) fn guest_error(mut error: BridgeError) -> BridgeError {
    error.message = "plugin call failed".into();
    error
}

impl Session {
    /// A business method can never serve or shadow a plugin endpoint.
    pub fn valid_host_method_name(name: &str) -> bool {
        !name.trim().is_empty()
            && name.len() <= 128
            && !name.starts_with("wx.")
            && !PluginDescriptor::is_reserved_name(name)
    }

    /// Both bridge and engine calls enter this gate, including direct effects
    /// synthesized by guest code. Pending means delegation to the host outbox.
    pub(super) fn start_plugin_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> Result<ProviderStart, BridgeError> {
        if self.host_calls.is_closed() || context.cancelled {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "host call cancelled",
            ));
        }
        if self.effective_capability(name) == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "plugin API is unavailable",
            ));
        }
        async_host::validate_payload(payload, async_host::MAX_MESSAGE_BYTES)?;
        self.validate_host_service_call(name, payload)?;
        let check_deadline = || {
            if context.deadline_ns.is_some_and(deadline_expired) {
                Err(BridgeError::new(
                    BridgeErrorCode::Timeout,
                    "plugin call deadline exceeded",
                ))
            } else {
                Ok(())
            }
        };
        check_deadline()?;
        let started = self.provider.start_call(name, payload, context);
        check_deadline()?;
        match started {
            ProviderStart::Ready(Err(error)) => Err(guest_error(provider_bridge_error(error))),
            ProviderStart::Ready(Ok(value)) => {
                async_host::validate_payload(&value, async_host::MAX_RESULT_BYTES)?;
                Ok(ProviderStart::Ready(Ok(value)))
            }
            ProviderStart::Pending => Ok(started),
        }
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn apply_host_invocation(
        &mut self,
        id: u64,
        name: &str,
        wire: &Value,
    ) -> Result<(), BridgeError> {
        let empty = Map::new();
        let options = wire.as_object().unwrap_or(&empty);
        let (method, payload) = if name == "weappContainer.invoke" {
            (
                options.get("method").and_then(Value::as_str).unwrap_or(""),
                options.get("payload").unwrap_or(&Value::Null),
            )
        } else {
            (name, wire)
        };
        let plugin = PluginDescriptor::is_reserved_name(method);
        let api = if plugin { method } else { name };
        let mut dispatch = || {
            if !plugin && !self.has_host_method(method) {
                return Err(BridgeError::new(
                    BridgeErrorCode::UnsupportedCapability,
                    format!("host method {method} is not registered"),
                ));
            }
            let context = self.provider_context(options, 30_000)?;
            let payload = if plugin {
                let args = match payload {
                    Value::Null => &empty,
                    Value::Object(args) => args,
                    _ => return Err(BridgeError::invalid("plugin payload must be an object")),
                };
                match self.start_plugin_call(method, args, &context)? {
                    ProviderStart::Ready(result) => {
                        return result.map(Some).map_err(provider_bridge_error)
                    }
                    ProviderStart::Pending => Value::Object(args.clone()),
                }
            } else {
                payload.clone()
            };
            self.queue_host_call(
                method,
                payload,
                context,
                async_host::CallTargetKind::Engine {
                    id,
                    name: api.into(),
                },
            )?;
            Ok(None)
        };
        match dispatch() {
            Ok(None) => Ok(()),
            Ok(Some(value)) => self.resolve_engine_api(id, api, Ok(value)),
            Err(error) => self.resolve_engine_api(id, api, Err(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{ProviderErrorCode, SandboxProvider};

    struct FixturePlugin {
        descriptor: PluginDescriptor,
        provider: SandboxProvider,
    }

    impl FixturePlugin {
        fn new(id: &str, api: &str) -> Self {
            let name = format!("weappContainer.plugin.{id}.{api}");
            Self {
                descriptor: PluginDescriptor {
                    id: id.into(),
                    version: "1.0.0".into(),
                    protocol_version: PLUGIN_PROTOCOL_VERSION,
                    apis: vec![PluginApiDescriptor {
                        descriptor: HostApiDescriptor {
                            name,
                            kind: "async".into(),
                            owner: "plugin".into(),
                            permission: Some("fixture".into()),
                            factory: None,
                            object_type: None,
                            event: None,
                            counterpart: None,
                            metadata: BTreeMap::new(),
                        },
                        support: CapabilitySupport::Full,
                    }],
                    component_namespaces: BTreeSet::new(),
                },
                provider: SandboxProvider::new(),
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

    #[test]
    fn routes_registered_api_and_merges_capability() {
        let mut provider = PluginHostProvider::new(Box::new(SandboxProvider::new()));
        provider
            .register_plugin(Box::new(FixturePlugin::new("fixture", "run")))
            .unwrap();
        assert_eq!(provider.name(), "plugin-router");
        assert_eq!(
            provider.capabilities()["weappContainer.plugin.fixture.run"],
            CapabilitySupport::Full
        );
        let error = provider
            .call(
                "weappContainer.plugin.fixture.run",
                &Map::new(),
                &ProviderContext::default(),
            )
            .unwrap_err();
        assert_eq!(error.code, ProviderErrorCode::Unsupported);
    }

    #[test]
    fn rejects_duplicate_and_public_api_collisions() {
        let mut provider = PluginHostProvider::new(Box::new(SandboxProvider::new()));
        provider
            .register_plugin(Box::new(FixturePlugin::new("fixture", "run")))
            .unwrap();
        assert!(matches!(
            provider.register_plugin(Box::new(FixturePlugin::new("fixture", "other"))),
            Err(PluginError::DuplicatePlugin(_))
        ));
        assert!(matches!(
            provider.register_plugin(Box::new(FixturePlugin::new("other", "run"))),
            Ok(())
        ));
    }

    #[test]
    fn rejects_invalid_namespace_and_component_scope() {
        let mut plugin = FixturePlugin::new("fixture", "run");
        plugin.descriptor.apis[0].descriptor.name = "wx.private.run".into();
        let mut provider = PluginHostProvider::new(Box::new(SandboxProvider::new()));
        assert!(matches!(
            provider.register_plugin(Box::new(plugin)),
            Err(PluginError::InvalidDescriptor(_))
        ));
        let mut plugin = FixturePlugin::new("fixture", "run");
        plugin
            .descriptor
            .component_namespaces
            .insert("plugin://other/component".into());
        assert!(matches!(
            provider.register_plugin(Box::new(plugin)),
            Err(PluginError::InvalidDescriptor(_))
        ));
    }
}

use super::*;
use std::cell::Cell;

const ADD: &str = "weappContainer.plugin.counter.add";
const RESET: &str = "weappContainer.plugin.counter.reset";

struct Counter {
    descriptor: PluginDescriptor,
    total: i64,
}

impl Counter {
    fn new() -> Self {
        let api = |name: &str| PluginApiDescriptor {
            descriptor: HostApiDescriptor {
                name: name.into(),
                kind: "async".into(),
                owner: "plugin".into(),
                permission: None,
                factory: None,
                object_type: None,
                event: None,
                counterpart: None,
                metadata: BTreeMap::new(),
            },
            support: CapabilitySupport::Full,
        };
        Self {
            descriptor: PluginDescriptor {
                id: "counter".into(),
                version: "1.0".into(),
                protocol_version: PLUGIN_PROTOCOL_VERSION,
                apis: vec![api(ADD), api(RESET)],
                component_namespaces: BTreeSet::new(),
            },
            total: 0,
        }
    }
}

impl RuntimePlugin for Counter {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.descriptor
    }

    fn into_provider(self: Box<Self>) -> Box<dyn HostApiProvider> {
        self
    }
}

impl HostApiProvider for Counter {
    fn name(&self) -> &'static str {
        "counter"
    }

    fn start_call(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        context: &ProviderContext,
    ) -> ProviderStart {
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
    ) -> Result<Value, ProviderError> {
        assert!(context.deadline_ns.is_some());
        self.total = match name {
            ADD => payload
                .get("amount")
                .and_then(Value::as_i64)
                .and_then(|value| self.total.checked_add(value))
                .ok_or_else(|| ProviderError::invalid("invalid amount"))?,
            RESET => 0,
            _ => panic!("unexpected method: {name}"),
        };
        Ok(json!(self.total))
    }
}

#[test]
fn allowlisted_plugin_reloads_with_fresh_state_and_preserves_business_calls() {
    let pack = copied_pack(
        r#"
        const add = 'weappContainer.plugin.counter.add';
        const reset = 'weappContainer.plugin.counter.reset';
        this.setData({available: wx.canIUse(add), reset: wx.canIUse(reset)});
        weappContainer.invoke(add, {amount: 6})
          .then(() => weappContainer.invoke(add, {amount: 9}))
          .then(count => this.setData({count}));
        weappContainer.invoke(reset, {}).catch(error => this.setData({rejected: error.code}));
        weappContainer.invoke('counter.observe', {topic: 'count'})
          .then(message => this.setData({message}));
        "#,
    );
    let mut services = trusted_services(pack.path(), "plugin-reload", "counter-app");
    services.apis = vec![ADD.into()];
    let mut sdk = ContainerSession::new(ContainerConfig::default()).unwrap();
    assert!(sdk.configure_host_services(services.clone()).is_err());
    let created = Rc::new(Cell::new(0));
    let observed = Rc::clone(&created);
    sdk.register_plugin_factory("counter", move |app, account| {
        assert_eq!(app.app_id, "counter-app");
        assert_eq!(account.epoch, 1);
        observed.set(observed.get() + 1);
        Box::new(Counter::new())
    })
    .unwrap();
    assert!(sdk
        .register_plugin_factory("counter", |_, _| unreachable!())
        .is_err());
    assert!(sdk.register_host_method(ADD).is_err());
    assert!(sdk
        .command("registerHostMethod", json!({"name": RESET}))
        .is_err());
    sdk.register_host_method("counter.observe").unwrap();
    sdk.configure_host_services(services).unwrap();
    assert_eq!(created.get(), 0);
    for generation in 1..=2 {
        load(&mut sdk, pack.path());
        assert_eq!(created.get(), generation);
        let state = data(&sdk);
        assert_eq!(state["available"], true);
        assert_eq!(state["reset"], false);
        assert_eq!(state["rejected"], "ERR_UNSUPPORTED_CAPABILITY");
        assert_eq!(state["count"], 15);
        let events = sdk.take_events();
        let mut calls = events.iter().filter(|event| event["type"] == "hostCall");
        let business = calls.next().unwrap();
        assert_eq!(business["method"], "counter.observe");
        assert!(business["context"].is_null());
        assert!(calls.next().is_none());
        sdk.complete_host_call(business["callId"].as_str().unwrap(), Ok(json!("seen")))
            .unwrap();
        assert_eq!(data(&sdk)["message"], "seen");
    }
    assert!(sdk
        .register_plugin_factory("other", |_, _| unreachable!())
        .is_err());
}

#[test]
fn pending_plugin_work_is_correlated_and_retired_across_sdk_replacement() {
    let pack = copied_pack(
        r#"
        weappContainer.invoke('weappContainer.plugin.counter.add',
          {defer: true, amount: 8}, {cancelToken: 'sum'})
          .then(count => this.setData({count}), () => this.setData({count: -1}));
        "#,
    );
    let mut services = trusted_services(pack.path(), "plugin-pending", "counter-app");
    services.apis = vec![ADD.into()];
    let mut sdk = ContainerSession::new(ContainerConfig {
        host_services: Some(services),
        ..Default::default()
    })
    .unwrap();
    sdk.register_plugin_factory("counter", |_, _| Box::new(Counter::new()))
        .unwrap();
    let start = |sdk: &mut ContainerSession| {
        load(sdk, pack.path());
        let events = sdk.take_events();
        let call = events.iter().find(|event| event["type"] == "hostCall").unwrap();
        assert_eq!(call["method"], ADD);
        assert_eq!(call["payload"]["amount"], 8);
        assert_eq!(call["context"]["application"]["appId"], "counter-app");
        assert_eq!(call["context"]["cancelToken"], "sum");
        let id = call["callId"].as_str().unwrap().to_owned();
        (id, events)
    };
    let (old, _) = start(&mut sdk);
    let (live, events) = start(&mut sdk);
    assert_ne!(old, live);
    assert!(events.iter().any(|event| {
        event["type"] == "hostCallCancelled" && event["callId"] == old
    }));
    sdk.complete_host_api_call(&old, Ok(json!(99))).unwrap();
    assert_eq!(data(&sdk)["count"], 0);
    sdk.complete_host_api_call(&live, Ok(json!(8))).unwrap();
    assert_eq!(data(&sdk)["count"], 8);
    sdk.complete_host_api_call(&live, Ok(json!(11))).unwrap();
    assert_eq!(data(&sdk)["count"], 8);
}

#[test]
fn unlisted_factory_is_neither_constructed_nor_exposed() {
    let pack = copied_pack(
        r#"
        const api = 'weappContainer.plugin.counter.add';
        this.setData({available: wx.canIUse(api)});
        weappContainer.invoke(api, {amount: 7}).catch(e => this.setData({message: e.code}));
        "#,
    );
    let mut services = trusted_services(pack.path(), "plugin-disabled", "counter-app");
    services.apis.clear();
    let mut sdk = ContainerSession::new(ContainerConfig {
        host_services: Some(services),
        ..Default::default()
    })
    .unwrap();
    sdk.register_plugin_factory("counter", |_, _| panic!("unlisted plugin was constructed"))
        .unwrap();
    load(&mut sdk, pack.path());
    assert_eq!(data(&sdk)["available"], false);
    assert_eq!(data(&sdk)["message"], "ERR_UNSUPPORTED_CAPABILITY");
    assert!(!sdk
        .take_events()
        .iter()
        .any(|event| event["type"] == "hostCall"));
}

#[test]
fn unknown_method_or_wrong_factory_identity_rejects_load_before_guest_code() {
    let pack = copied_pack("weappContainer.postMessage('leaked');");
    for (id, name) in [
        ("counter", "weappContainer.plugin.counter.missing"),
        ("other", "weappContainer.plugin.other.add"),
    ] {
        let mut services = trusted_services(pack.path(), "plugin-invalid", "counter-app");
        services.apis = vec![name.into()];
        let mut sdk = ContainerSession::new(ContainerConfig {
            host_services: Some(services),
            ..Default::default()
        })
        .unwrap();
        sdk.register_plugin_factory(id, |_, _| Box::new(Counter::new()))
            .unwrap();
        let error = sdk
            .load(
                PackSource::Directory(pack.path().into()),
                LoadOptions::default(),
            )
            .unwrap_err();
        assert_eq!(error.code(), "ERR_INVALID_REQUEST");
        assert!(!sdk
            .take_events()
            .iter()
            .any(|event| event["type"] == "message"));
    }
}

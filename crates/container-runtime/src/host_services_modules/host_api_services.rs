impl HostServicesConfig {
    /// Preflight without constructing executable plugins. A session still
    /// checks the exact API against the fresh descriptor before app.init.
    pub fn validate_for_plugin_factories(
        &self,
        registered: impl Fn(&str) -> bool,
    ) -> Result<(), BridgeError> {
        normalize_host_services_config(self.clone(), |name| {
            PluginDescriptor::api_id(name).is_some_and(&registered)
        })
        .map(|_| ())
    }
}

impl Session {
    /// Let a testing session serve unmocked host APIs from the development sandbox.
    /// Production embeddings keep native-only host APIs.
    #[cfg(feature = "testing")]
    pub fn enable_testing_host_fallback(&mut self) -> Result<(), BridgeError> {
        if self.initialized || self.host_services.config.is_some() {
            return Err(BridgeError::invalid(
                "testing host fallback must be enabled before host services and app.init",
            ));
        }
        self.host_services.sandbox_fallback = true;
        Ok(())
    }

    pub fn configure_host_services(
        &mut self,
        config: HostServicesConfig,
    ) -> Result<(), BridgeError> {
        if self.initialized || self.host_services.config.is_some() {
            return Err(BridgeError::invalid(
                "host services must be configured once before app.init",
            ));
        }
        if config.application.pack_root != self.manifest.integrity.root {
            return Err(BridgeError::invalid(
                "trusted application packRoot does not match loaded manifest",
            ));
        }
        let preview_memory_source = self.preview_wx.is_some()
            && config.apis == ["wx.onMemoryWarning"]
            && config.sync_values.is_empty();
        let NormalizedHostServices {
            config,
            registered,
            compatibility_cleanup_apis,
        } = normalize_host_services_config(config, |name| {
            self.provider.api_descriptor(name).is_some_and(|api| {
                api.kind == "async"
                    && api.factory.is_none()
                    && api.object_type.is_none()
                    && api.event.is_none()
                    && api.counterpart.is_none()
                    && !api.metadata.contains_key("receiver")
                    && api.metadata.get("property") != Some(&Value::Bool(true))
                    && api.metadata.get("baseline").and_then(Value::as_str)
                        != Some("newer-than-baseline")
            })
        })?;
        let synchronous = registered
            .iter()
            .filter(|name| sync_files::is_sync_filesystem(name))
            .cloned()
            .collect::<BTreeSet<_>>();
        if !synchronous.is_empty() {
            let binding = self.host_services.sync_binding.as_ref().ok_or_else(|| {
                BridgeError::invalid(
                    "synchronous filesystem registration requires a bound native provider",
                )
            })?;
            let supported = container_core::SyncHostApi::supported_apis(binding.as_ref())
                .into_iter()
                .collect::<BTreeSet<_>>();
            if synchronous.iter().any(|name| !supported.contains(name)) {
                return Err(BridgeError::invalid(
                    "synchronous filesystem method is not supported by the bound provider",
                ));
            }
            binding.allow(synchronous);
        }
        *self
            .host_services
            .snapshots
            .lock()
            .expect("host snapshot lock") = config.sync_values.clone();
        self.provider.wrap_fallback(|fallback| {
            Box::new(DelegatingProvider {
                fallback,
                registered: registered.clone(),
                sync_values: self.host_services.snapshots.clone(),
                host_app_id: config.application.host_app_id.clone(),
                preview_memory_source,
                sandbox_fallback: self.host_services.sandbox_fallback,
            })
        });
        self.host_services.registered = registered;
        self.host_services.compatibility_cleanup_apis = compatibility_cleanup_apis;
        self.host_services.config = Some(config);
        self.invalidate_engine_host_environment();
        Ok(())
    }

    /// Refresh host-observed values on the owner thread without executing any
    /// application listener. Identity changes still require session revocation.
    pub fn update_host_service_snapshots(
        &mut self,
        values: BTreeMap<String, Value>,
    ) -> Result<(), BridgeError> {
        let config = self
            .host_services
            .config
            .as_ref()
            .ok_or_else(|| BridgeError::invalid("host services are not configured"))?;
        if self.host_calls.is_closed() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "host session closed",
            ));
        }
        for (name, value) in &values {
            if name == "wx.getAccountInfoSync"
                || !config.apis.contains(name)
                || !host_api_descriptor(name).is_some_and(|api| api.kind == "syncSnapshot")
            {
                return Err(BridgeError::invalid(format!(
                    "{name} is not a mutable registered snapshot"
                )));
            }
            if serde_json::to_vec(value)
                .map_err(|error| BridgeError::invalid(error.to_string()))?
                .len()
                > 1024 * 1024
            {
                return Err(BridgeError::invalid("native snapshot exceeds byte budget"));
            }
        }
        self.ensure_engine_execution_healthy()?;
        self.host_services
            .snapshots
            .lock()
            .expect("host snapshot lock")
            .extend(values.clone());
        self.host_services
            .config
            .as_mut()
            .expect("configured host services")
            .sync_values
            .extend(values);
        self.invalidate_engine_host_environment();
        Ok(())
    }

    /// Called only after the host has authorized the new pack and its first
    /// frame has been accepted. A presentation upgrade cannot change identity.
    pub fn update_trusted_application(
        &mut self,
        application: TrustedApplication,
    ) -> Result<(), BridgeError> {
        if self.host_calls.is_closed() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "host session closed",
            ));
        }
        let config = self
            .host_services
            .config
            .as_ref()
            .ok_or_else(|| BridgeError::invalid("host services are not configured"))?;
        let previous = &config.application;
        if application.host_app_id != previous.host_app_id
            || application.tenant_id != previous.tenant_id
            || application.publisher_id != previous.publisher_id
            || application.app_id != previous.app_id
            || application.environment != previous.environment
            || application.pack_root != self.manifest.integrity.root
            || application.version.len() > 512
        {
            return Err(BridgeError::invalid(
                "trusted pack upgrade must match the installed namespace and current manifest",
            ));
        }
        let account = json!({"miniProgram":{"appId":application.app_id,"envVersion":application.environment,"version":application.version},"plugin":{}});
        self.ensure_engine_execution_healthy()?;
        self.host_services
            .snapshots
            .lock()
            .expect("host snapshot lock")
            .insert("wx.getAccountInfoSync".into(), account.clone());
        let config = self
            .host_services
            .config
            .as_mut()
            .expect("configured host services");
        config
            .sync_values
            .insert("wx.getAccountInfoSync".into(), account);
        config.application = application;
        self.invalidate_engine_host_environment();
        Ok(())
    }

    pub(super) fn host_service_registered(&self, name: &str) -> bool {
        self.host_services.registered.contains(name) && !name.starts_with("component:")
    }

    pub(super) fn registered_host_capability(
        &self,
        name: &str,
        provider: &BTreeMap<String, CapabilitySupport>,
    ) -> Option<CapabilitySupport> {
        if !self.host_services.registered.contains(name)
            && !self.host_services.compatibility_cleanup_apis.contains(name)
        {
            return None;
        }
        let manifest = self
            .manifest
            .capabilities
            .get(name)
            .copied()
            .unwrap_or(CapabilitySupport::Partial);
        let host = self
            .config
            .capabilities
            .get(name)
            .copied()
            .unwrap_or(CapabilitySupport::Partial);
        let support = min_support(manifest, host);
        Some(
            if PluginDescriptor::is_reserved_name(name)
                || host_api_descriptor(name).is_some_and(|api| api.kind == "syncSnapshot")
            {
                min_support(
                    support,
                    provider
                        .get(name)
                        .copied()
                        .unwrap_or(CapabilitySupport::Unsupported),
                )
            } else {
                support
            },
        )
    }

    pub(super) fn host_api_context(
        &self,
        call_id: &str,
        api: &str,
        context: &ProviderContext,
        payload: &Value,
    ) -> Result<Option<HostApiCallContext>, BridgeError> {
        let Some(config) = self.host_services.config.as_ref() else {
            return Ok(None);
        };
        if !self.host_service_registered(api) {
            return Ok(None);
        }
        let component_target = if PluginDescriptor::is_reserved_name(api) {
            None
        } else if matches!(
            api,
            "wx.createCameraContext"
                | "wx.createVideoContext"
                | "wx.createLivePlayerContext"
                | "wx.createLivePusherContext"
                | "wx.createMapContext"
        ) {
            let tag = match api {
                "wx.createCameraContext" => "camera",
                "wx.createVideoContext" => "video",
                "wx.createLivePlayerContext" => "live-player",
                "wx.createLivePusherContext" => "live-pusher",
                _ => "map",
            };
            let scope = payload
                .get("componentScopeId")
                .filter(|value| !value.is_null())
                .map(|value| {
                    value
                        .as_str()
                        .ok_or_else(|| BridgeError::invalid("component scope must be a string"))
                })
                .transpose()?;
            let public_id = payload
                .get("id")
                .or_else(|| payload.get("videoId"))
                .or_else(|| payload.get("mapId"))
                .and_then(Value::as_str);
            if tag != "camera" && public_id.is_none_or(str::is_empty) {
                return Err(BridgeError::invalid(
                    "native context requires a component id",
                ));
            }
            let mut matches = self.host_component_snapshots().into_iter().filter(|node| {
                node.tag == tag
                    && node.owner_scope_id.as_deref() == scope
                    && public_id
                        .is_none_or(|id| node.attributes.get("id").map(String::as_str) == Some(id))
            });
            let target = matches.next().ok_or_else(|| {
                BridgeError::invalid(
                    "native context target does not exist in the selected component scope",
                )
            })?;
            if matches.next().is_some() {
                return Err(BridgeError::invalid(
                    "native context component id is ambiguous",
                ));
            }
            Some(HostApiComponentTarget {
                page_id: target.page_id,
                node_id: target.node_id,
                owner_scope_id: target.owner_scope_id,
            })
        } else {
            payload
                .get("objectId")
                .and_then(Value::as_str)
                .and_then(|id| self.host_services.objects.get(id))
                .or_else(|| {
                    payload
                        .get("receiverId")
                        .and_then(Value::as_str)
                        .and_then(|id| self.host_services.objects.get(id))
                })
                .and_then(|object| object.component_target.clone())
        };
        if let Some(target) = &component_target {
            if !self.host_component_snapshots().iter().any(|node| {
                node.page_id == target.page_id
                    && node.node_id == target.node_id
                    && node.owner_scope_id == target.owner_scope_id
            }) {
                return Err(BridgeError::invalid(
                    "native component owner is no longer presented",
                ));
            }
        }
        Ok(Some(HostApiCallContext {
            application: config.application.clone(),
            account: config.account.clone(),
            session_id: self.config.session_id.clone(),
            call_id: call_id.to_owned(),
            api: api.to_owned(),
            deadline_ns: context.deadline_ns,
            cancel_token: context.cancel_token.clone(),
            component_target,
        }))
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn install_host_services_bridge(&mut self) -> Result<(), BridgeError> {
        let Some(config) = &self.host_services.config else {
            return Ok(());
        };
        let descriptor = |api: &HostApiDescriptor| {
            json!({"name":api.name,"kind":api.kind,"owner":api.owner,
            "objectType":api.object_type,"receiver":api.metadata.get("receiver"),"event":api.event,"counterpart":api.counterpart,
            "property":api.metadata.get("property"),"writable":api.metadata.get("writable"),
            "parameters":api.metadata.get("signatures").and_then(Value::as_array).and_then(|signatures|signatures.first())
                .and_then(|signature|signature.get("parameters")).and_then(Value::as_array)
                .map(|parameters|parameters.iter().filter_map(|parameter|parameter.get("name")).cloned().collect::<Vec<_>>()) })
        };
        let descriptors = config
            .apis
            .iter()
            .filter_map(|name| host_api_descriptor(name))
            .map(descriptor)
            .collect::<Vec<_>>();
        let object_descriptors = host_api_catalog()
            .iter()
            .filter(|api| {
                api.name.starts_with("object:")
                    && api.metadata.get("baseline").and_then(Value::as_str)
                        != Some("newer-than-baseline")
            })
            .map(descriptor)
            .collect::<Vec<_>>();
        let payload = json!({"apis":descriptors,"objectApis":object_descriptors});
        self.call_engine(
            CallTarget::Global {
                name: "__container_install_host_services".into(),
            },
            vec![payload],
        )?;
        Ok(())
    }

    pub(super) fn validate_host_service_call(
        &self,
        name: &str,
        payload: &Map<String, Value>,
    ) -> Result<(), BridgeError> {
        if !self.host_service_registered(name) {
            return Ok(());
        }
        validate_native_api_payload(name, payload).map_err(provider_bridge_error)?;
        if PluginDescriptor::is_reserved_name(name) {
            return Ok(());
        }
        let descriptor = host_api_descriptor(name)
            .ok_or_else(|| BridgeError::invalid("unrecognized native API"))?;
        if let Some(receiver) = descriptor.metadata.get("receiver").and_then(Value::as_str) {
            let key = if matches!(descriptor.kind.as_str(), "object" | "task") {
                "receiverId"
            } else {
                "objectId"
            };
            let id = native_id(payload, key)?;
            if !self
                .host_services
                .objects
                .get(id)
                .is_some_and(|object| object.object_type == receiver)
            {
                return Err(BridgeError::new(
                    BridgeErrorCode::Cancelled,
                    "native object is unknown, retired, or has a different receiver type",
                ));
            }
        }
        if matches!(descriptor.kind.as_str(), "object" | "task") {
            let id = native_id(payload, "objectId")?;
            if descriptor.object_type.is_none() || self.host_services.objects.contains_key(id) {
                return Err(BridgeError::invalid(
                    "native factory requires a fresh typed object identity",
                ));
            }
            if self.host_services.objects.len() >= 256 {
                return Err(BridgeError::invalid("native object limit exceeded"));
            }
        }
        if matches!(descriptor.kind.as_str(), "object" | "task" | "subscription")
            && self.host_services.retained_calls.len() >= 1024
        {
            return Err(BridgeError::invalid(
                "native retained resource limit exceeded",
            ));
        }
        if descriptor.kind == "subscription" {
            let id = native_id(payload, "subscriptionId")?;
            let object_id = payload
                .get("objectId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let unsubscribe = payload.get("action").and_then(Value::as_str) == Some("unsubscribe")
                || name
                    .rsplit('.')
                    .next()
                    .is_some_and(|leaf| leaf.starts_with("off"));
            if unsubscribe {
                if !self
                    .host_services
                    .subscriptions
                    .get(id)
                    .is_some_and(|subscription| {
                        subscription.object_id == object_id
                            && descriptor.counterpart.as_deref() == Some(subscription.api.as_str())
                    })
                {
                    return Err(BridgeError::invalid(
                        "native unsubscribe does not match an owned subscription",
                    ));
                }
            } else {
                if finite_notifications::is_producer(name)
                    && !self
                        .host_services
                        .finite_notification_registrations
                        .get(id)
                        .is_some_and(|registration| {
                            registration.api == name && registration.object_id == object_id
                        })
                {
                    return Err(BridgeError::new(
                        BridgeErrorCode::Cancelled,
                        "finite notification registration is not owned by a live callback",
                    ));
                }
                if self.host_services.subscriptions.len() >= 256 {
                    return Err(BridgeError::invalid("native subscription limit exceeded"));
                }
                if self.host_services.subscriptions.contains_key(id) {
                    return Err(BridgeError::invalid(
                        "native subscription identity is already active",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn record_native_resource_call(
        &mut self,
        name: &str,
        payload: &Value,
        call_id: &str,
        context: Option<&HostApiCallContext>,
    ) {
        if !self.host_service_registered(name) {
            return;
        }
        // Plugin RPCs have no catalog object, subscription or component authority.
        let Some(descriptor) = host_api_descriptor(name) else {
            return;
        };
        let component_target = context.and_then(|context| context.component_target.clone());
        if let Some(target) = &component_target {
            self.host_services
                .component_calls
                .insert(call_id.to_owned(), target.clone());
        }
        let operation = if matches!(descriptor.kind.as_str(), "object" | "task") {
            let id = payload["objectId"]
                .as_str()
                .expect("validated object ID")
                .to_owned();
            self.host_services.objects.insert(
                id.clone(),
                NativeObject {
                    object_type: descriptor.object_type.clone().expect("factory type"),
                    parent_id: payload
                        .get("receiverId")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    call_id: call_id.to_owned(),
                    component_target,
                },
            );
            self.host_services.retained_calls.insert(call_id.to_owned());
            Some(NativeOperation::Create {
                object_id: id,
                terminal_task: matches!(
                    descriptor.object_type.as_deref(),
                    Some("RequestTask" | "DownloadTask" | "UploadTask")
                ),
            })
        } else if descriptor.kind == "subscription" {
            let id = payload["subscriptionId"]
                .as_str()
                .expect("validated subscription ID")
                .to_owned();
            if payload["action"] == "unsubscribe"
                || name
                    .rsplit('.')
                    .next()
                    .is_some_and(|leaf| leaf.starts_with("off"))
            {
                self.host_services
                    .subscriptions
                    .remove(&id)
                    .and_then(|subscription| subscription.call_id)
                    .map(|creator_call_id| NativeOperation::Unsubscribe { creator_call_id })
            } else {
                self.host_services.subscriptions.insert(
                    id.clone(),
                    NativeSubscription {
                        api: name.to_owned(),
                        object_id: payload
                            .get("objectId")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        sequence: 0,
                        call_id: Some(call_id.to_owned()),
                    },
                );
                self.host_services.retained_calls.insert(call_id.to_owned());
                Some(NativeOperation::Subscribe {
                    subscription_id: id,
                })
            }
        } else if name == "object:UDPSocket.close"
            || name.starts_with("object:")
                && name
                    .rsplit('.')
                    .next()
                    .is_some_and(|leaf| matches!(leaf, "destroy" | "terminate"))
        {
            payload
                .get("objectId")
                .and_then(Value::as_str)
                .map(|id| NativeOperation::Destroy {
                    object_id: id.to_owned(),
                })
        } else {
            None
        };
        if let Some(operation) = operation {
            self.host_services
                .operations
                .insert(call_id.to_owned(), operation);
        }
    }

    fn retire_native_object(&mut self, id: &str) -> Vec<String> {
        let mut ids = vec![id.to_owned()];
        let mut calls = Vec::new();
        while let Some(id) = ids.pop() {
            ids.extend(
                self.host_services
                    .objects
                    .iter()
                    .filter(|(_, object)| object.parent_id.as_deref() == Some(&id))
                    .map(|(id, _)| id.clone()),
            );
            if let Some(object) = self.host_services.objects.remove(&id) {
                if finite_notifications::owns_object_receiver(&object.object_type) {
                    self.host_services
                        .finite_notification_object_retirements
                        .insert(id.clone());
                }
                calls.push(object.call_id);
            }
            let subscriptions = self
                .host_services
                .subscriptions
                .iter()
                .filter(|(_, subscription)| subscription.object_id.as_deref() == Some(&id))
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>();
            for id in subscriptions {
                if let Some(call_id) = self
                    .host_services
                    .subscriptions
                    .remove(&id)
                    .and_then(|subscription| subscription.call_id)
                {
                    calls.push(call_id);
                }
            }
        }
        for call_id in &calls {
            self.host_services.retained_calls.remove(call_id);
        }
        calls
    }

    /// Retire page/component authority without resolving old guest promises.
    /// The native cancellation is still delivered for work already dispatched.
    pub(super) fn retire_native_component_owners(
        &mut self,
        page: PageId,
        scopes: Option<&BTreeSet<String>>,
    ) {
        let owns = |target: &HostApiComponentTarget| {
            target.page_id == page.0
                && scopes.is_none_or(|scopes| {
                    target
                        .owner_scope_id
                        .as_ref()
                        .is_some_and(|scope| scopes.contains(scope))
                })
        };
        let objects = self
            .host_services
            .objects
            .iter()
            .filter(|(_, object)| object.component_target.as_ref().is_some_and(owns))
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        let mut calls = self
            .host_services
            .component_calls
            .iter()
            .filter(|(_, target)| owns(target))
            .map(|(id, _)| id.clone())
            .collect::<BTreeSet<_>>();
        for object in objects {
            calls.extend(self.retire_native_object(&object));
        }
        for call in &calls {
            self.host_services.component_calls.remove(call);
            self.host_services.operations.remove(call);
        }
        self.abandon_native_resource_calls(calls);
    }

    pub(super) fn finish_native_resource_call(
        &mut self,
        call_id: &str,
        succeeded: bool,
    ) -> Vec<String> {
        self.host_services.component_calls.remove(call_id);
        match self.host_services.operations.remove(call_id) {
            Some(NativeOperation::Create {
                object_id,
                terminal_task,
            }) if !succeeded || terminal_task => self.retire_native_object(&object_id),
            Some(NativeOperation::Destroy { object_id }) if succeeded => {
                self.retire_native_object(&object_id)
            }
            Some(NativeOperation::Subscribe { subscription_id }) if !succeeded => {
                if self
                    .host_services
                    .subscriptions
                    .get(&subscription_id)
                    .and_then(|subscription| subscription.call_id.as_deref())
                    == Some(call_id)
                {
                    self.host_services.subscriptions.remove(&subscription_id);
                }
                self.host_services.retained_calls.remove(call_id);
                vec![call_id.to_owned()]
            }
            Some(NativeOperation::Unsubscribe { creator_call_id }) if succeeded => {
                self.host_services.retained_calls.remove(&creator_call_id);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn validate_native_resource_result(
        &self,
        call_id: &str,
        result: &Value,
    ) -> Result<(), ProviderError> {
        if let Some(NativeOperation::Create { object_id, .. }) =
            self.host_services.operations.get(call_id)
        {
            if result
                .get("objectId")
                .is_some_and(|id| id.as_str() != Some(object_id))
            {
                return Err(ProviderError::invalid(
                    "native factory returned a different object identity",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn release_native_resource_calls(&mut self) -> Vec<String> {
        let retired_objects = self
            .host_services
            .objects
            .iter()
            .filter(|(_, object)| finite_notifications::owns_object_receiver(&object.object_type))
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        self.host_services
            .finite_notification_object_retirements
            .extend(retired_objects);
        self.host_services.subscriptions.clear();
        self.host_services.objects.clear();
        self.host_services.component_calls.clear();
        self.host_services.operations.clear();
        self.host_services.finite_notification_registrations.clear();
        self.host_services.phone_buttons.clear();
        self.host_services.component_sequences.clear();
        self.host_services
            .component_presentation
            .borrow_mut()
            .clear();
        std::mem::take(&mut self.host_services.retained_calls)
            .into_iter()
            .collect()
    }

    pub(super) fn cancel_native_subscription(&mut self, id: &str) -> Result<(), BridgeError> {
        if let Some(call_id) = self
            .host_services
            .subscriptions
            .remove(id)
            .and_then(|subscription| subscription.call_id)
        {
            self.host_services.retained_calls.remove(&call_id);
            self.cancel_native_resource_call(&call_id)?;
        }
        Ok(())
    }

    pub fn dispatch_host_api_event(
        &mut self,
        mut event: HostApiEvent,
    ) -> Result<BridgeBatch, BridgeError> {
        self.ensure_initialized()?;
        let Some(config) = &self.host_services.config else {
            return Ok(BridgeBatch::new(vec![]));
        };
        if event.session_id != self.config.session_id
            || event.account_epoch != config.account.epoch
            || self.host_calls.is_closed()
        {
            return Ok(BridgeBatch::new(vec![]));
        }
        let Some(subscription) = self
            .host_services
            .subscriptions
            .get_mut(&event.subscription_id)
        else {
            return Ok(BridgeBatch::new(vec![]));
        };
        if event.sequence <= subscription.sequence || event.object_id != subscription.object_id {
            return Ok(BridgeBatch::new(vec![]));
        }
        if event.event.as_deref().is_some_and(|event| {
            host_api_descriptor(&subscription.api).and_then(|api| api.event.as_deref())
                != Some(event)
        }) {
            return Ok(BridgeBatch::new(vec![]));
        }
        if serde_json::to_vec(&event.value)
            .map_err(|e| BridgeError::invalid(e.to_string()))?
            .len()
            > 1024 * 1024
        {
            return Err(BridgeError::invalid("native event exceeds byte budget"));
        }
        let finite_api =
            finite_notifications::is_producer(&subscription.api).then(|| subscription.api.clone());
        self.materialize_host_binaries(&mut event.value)?;
        self.host_services
            .subscriptions
            .get_mut(&event.subscription_id)
            .expect("validated subscription")
            .sequence = event.sequence;
        let mut payload = serde_json::to_value(&event).expect("native event JSON");
        payload["sequence"] = Value::String(event.sequence.to_string());
        self.with_engine_batch_turn(None, |session| {
            if let Some(api) = finite_api {
                session.dispatch_finite_notification(&api, &payload)?;
            } else {
                session.call_engine(
                    CallTarget::Global {
                        name: "__container_receive_native_event".into(),
                    },
                    vec![payload],
                )?;
            }
            let mut messages = Vec::new();
            session.append_engine_effects(&mut messages)?;
            session.append_host_completions(&mut messages);
            Ok(BridgeBatch::new(messages))
        })
    }

}

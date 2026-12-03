impl ContainerSession {
    pub fn command(&mut self, operation: &str, payload: Value) -> Result<Value, SdkError> {
        self.check_owner()?;
        if matches!(
            operation,
            "devState"
                | "clearDevStorage"
                | "classifyDevPack"
                | "applyDevPack"
                | "inspectPackChrome"
                | "authorizeInstalledPack"
                | "beginDevPackAttempt"
                | "queryDevPackAttempt"
                | "applyDevPackAttempt"
                | "cancelDevPackAttempt"
                | "registerHostMethod"
        ) {
            require_full_distribution()?;
        }
        if self.identity_blocked()
            && !matches!(
                operation,
                "state"
                    | "renderDiagnostics"
                    | "capabilities"
                    | "hostComponents"
                    | "managedFileScope"
                    | "pump"
                    | "takeEvents"
                    | "close"
                    | "switchAccount"
                    | "queryAccountSwitch"
                    | "cancelAccountSwitch"
                    | "retryAccountSwitch"
                    | "updateAccountSwitchLaunch"
                    | "acknowledgeAccountCleanup"
                    | "prepareAccountHostServiceSnapshots"
                    | "updateHostServiceSnapshots"
                    | "hostSurface"
                    | "observeHostLayout"
                    | "hostLayout"
                    | "presented"
                    | "detachSurface"
                    | "attachSurface"
            )
        {
            return Err(SdkError::new(
                "ERR_IDENTITY_SWITCHING",
                "business commands are blocked during account replacement",
            ));
        }
        match operation {
            "hostComponents" => {
                if self.identity_blocked() {
                    return Ok(json!([]));
                }
                return serde_json::to_value(
                    self.active
                        .as_ref()
                        .map(|active| active.session.host_component_snapshots())
                        .unwrap_or_default(),
                )
                .map_err(SdkError::invalid);
            }
            "managedFileScope" => {
                self.ensure_lifecycle_open()?;
                if self.identity_blocked()
                    && !self.account_switch.as_ref().is_some_and(|pending| {
                        pending.receipt.phase == AccountSwitchPhase::AwaitingPresentation
                    })
                {
                    return Err(SdkError::new(
                        "ERR_IDENTITY_SWITCHING",
                        "managed files require the new account owner to start",
                    ));
                }
                if self.managed_file_scope.is_none() {
                    self.managed_file_scope =
                        Some(managed_files::ManagedFileScope::open(&self.config)?);
                }
                return Ok(self
                    .managed_file_scope
                    .as_ref()
                    .unwrap()
                    .describe(&self.config));
            }
            "configureHostServices" => self.configure_host_services(
                serde_json::from_value(payload).map_err(SdkError::invalid)?,
            )?,
            "registerApiHandler" => self.register_api_handler(required_str(&payload, "name")?)?,
            "authorizeInstalledPack" => self.authorize_installed_pack(
                serde_json::from_value(payload).map_err(SdkError::invalid)?,
            )?,
            "migrateLegacyStorage" => {
                self.migrate_legacy_storage(required_str(&payload, "sourceKey")?)?
            }
            "deleteAccountData" => {
                self.ensure_open()?;
                let principal = required_str(&payload, "principalId")?;
                let count = self
                    .account_manager
                    .as_ref()
                    .ok_or_else(|| SdkError::invalid("host services not configured"))?
                    .delete_principal_data(principal)?;
                self.push_event(json!({"type":"accountDataDeleted","principalId":principal,"deletedScopes":count,"backendRevocationRequired":true}));
                return Ok(json!({"deletedScopes":count}));
            }
            "switchAccount" => {
                let account = serde_json::from_value(
                    payload
                        .get("account")
                        .cloned()
                        .ok_or_else(|| SdkError::invalid("switchAccount requires account"))?,
                )
                .map_err(SdkError::invalid)?;
                let launches =
                    serde_json::from_value(payload.get("launches").cloned().unwrap_or(json!({})))
                        .map_err(SdkError::invalid)?;
                return serde_json::to_value(self.switch_account(account, launches)?)
                    .map_err(SdkError::invalid);
            }
            "queryAccountSwitch" => {
                return serde_json::to_value(
                    self.account_switch_status(payload.get("operationId").and_then(Value::as_str))?,
                )
                .map_err(SdkError::invalid)
            }
            "cancelAccountSwitch" => {
                self.cancel_account_switch(required_str(&payload, "operationId")?)?
            }
            "retryAccountSwitch" => self.retry_account_switch(
                serde_json::from_value(payload.get("options").cloned().unwrap_or(json!({})))
                    .map_err(SdkError::invalid)?,
            )?,
            "updateAccountSwitchLaunch" => self.update_account_switch_launch(
                serde_json::from_value(payload.get("options").cloned().unwrap_or(json!({})))
                    .map_err(SdkError::invalid)?,
            )?,
            "acknowledgeAccountCleanup" => {
                self.acknowledge_account_cleanup(required_str(&payload, "operationId")?)?
            }
            "prepareAccountHostServiceSnapshots" => {
                self.ensure_lifecycle_open()?;
                self.poll_account_switch()?;
                let operation = required_str(&payload, "operationId")?;
                let pending = self
                    .account_switch
                    .as_ref()
                    .ok_or_else(|| SdkError::invalid("no account replacement is pending"))?;
                if pending.receipt.operation_id != operation || pending.cleanup_acknowledged {
                    return Err(SdkError::new(
                        "ERR_CANCELLED",
                        "snapshot preparation belongs to an inactive cleanup operation",
                    ));
                }
                let values: BTreeMap<String, Value> = serde_json::from_value(
                    payload
                        .get("values")
                        .cloned()
                        .ok_or_else(|| SdkError::invalid("fresh snapshots are required"))?,
                )
                .map_err(SdkError::invalid)?;
                let mut config = self
                    .config
                    .host_services
                    .clone()
                    .ok_or_else(|| SdkError::invalid("host services not configured"))?;
                config.sync_values.extend(values);
                let mut compatibility_snapshots = config.sync_values.clone();
                self.pin_compatibility_version(&mut compatibility_snapshots);
                config.sync_values = compatibility_snapshots;
                container_runtime::validate_host_services_config(&config)?;
                self.config.host_services = Some(config);
            }
            "updateHostServiceSnapshots" => {
                let mut values: BTreeMap<String, Value> =
                    serde_json::from_value(payload.get("values").cloned().unwrap_or(json!({})))
                        .map_err(SdkError::invalid)?;
                self.pin_compatibility_version(&mut values);
                self.ensure_lifecycle_open()?;
                self.ensure_current_account_epoch()?;
                if self.identity_blocked()
                    && !self.account_switch.as_ref().is_some_and(|pending| {
                        pending.receipt.phase == AccountSwitchPhase::AwaitingPresentation
                    })
                {
                    return Err(SdkError::new(
                        "ERR_IDENTITY_SWITCHING",
                        "live snapshots require the new account owner to start",
                    ));
                }
                if let Some(context) = payload.get("context") {
                    self.validate_native_snapshot_owner(context)?;
                }
                let mut config = self
                    .config
                    .host_services
                    .clone()
                    .ok_or_else(|| SdkError::invalid("host services not configured"))?;
                config.sync_values.extend(values.clone());
                let mut compatibility_snapshots = config.sync_values.clone();
                self.pin_compatibility_version(&mut compatibility_snapshots);
                config.sync_values = compatibility_snapshots;
                container_runtime::validate_host_services_config(&config)?;
                if let Some(active) = self.active.as_mut() {
                    active.session.update_host_service_snapshots(values)?;
                }
                self.config.host_services = Some(config);
            }
            "hostApiEvent" => self.dispatch_host_api_event(
                serde_json::from_value(payload).map_err(SdkError::invalid)?,
            )?,
            "hostComponentFrame" => {
                self.ensure_open()?;
                let frame = serde_json::from_value(payload).map_err(SdkError::invalid)?;
                let accepted = self
                    .active_mut()?
                    .session
                    .submit_host_component_frame(frame)?;
                if accepted {
                    self.finish_operation()?;
                }
                return Ok(json!({"accepted":accepted,"revision":self.revision.to_string()}));
            }
            "hostComponentEvent" => self.dispatch_host_component_event(
                serde_json::from_value(payload).map_err(SdkError::invalid)?,
            )?,
            "authorizePhoneButton" => {
                self.ensure_open()?;
                let batch = self
                    .active_mut()?
                    .session
                    .authorize_phone_button(required_str(&payload, "nodeId")?)?;
                self.observe_batch(&batch)?;
                self.finish_operation()?;
            }
            "hostApiResource" => {
                // Native Value transports can encode their exact integer
                // numbers as JSON 1048576.0. Accept those within the fixed
                // resource bound; fractions, negative and unsafe values fail.
                fn resource_index<'de, D: serde::Deserializer<'de>>(
                    deserializer: D,
                ) -> Result<usize, D::Error> {
                    let value = Value::deserialize(deserializer)?;
                    container_runtime::host_wire_bounded_integer(
                        &value,
                        container_runtime::HOST_API_RESOURCE_MAX_BYTES,
                    )
                    .ok_or_else(|| {
                        serde::de::Error::custom(
                            "resource indices must be exact bounded nonnegative integers",
                        )
                    })
                }
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct ResourceChunkRequest {
                    context: HostApiCallContext,
                    #[serde(default, deserialize_with = "resource_index")]
                    offset: usize,
                    #[serde(deserialize_with = "resource_index")]
                    length: usize,
                }
                let request: ResourceChunkRequest =
                    serde_json::from_value(payload).map_err(SdkError::invalid)?;
                return self.host_api_resource_chunk(
                    &request.context,
                    request.offset,
                    request.length,
                );
            }
            "createHostBinary" => {
                self.ensure_open()?;
                let values = payload
                    .get("bytes")
                    .and_then(Value::as_array)
                    .ok_or_else(|| SdkError::invalid("createHostBinary requires a byte array"))?;
                if values.len() > 1024 * 1024 {
                    return Err(SdkError::invalid(
                        "binary transport chunks are limited to 1 MiB",
                    ));
                }
                let bytes = values
                    .iter()
                    .map(|byte| {
                        bounded_wire_integer(byte, 255, "binary byte").map(|byte| byte as u8)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                return serde_json::to_value(
                    self.active_mut()?.session.register_host_binary(bytes)?,
                )
                .map_err(SdkError::invalid);
            }
            "readHostBinary" => {
                self.ensure_open()?;
                let id = required_str(&payload, "id")?;
                let offset = payload
                    .get("offset")
                    .map(|value| bounded_wire_integer(value, 32 * 1024 * 1024, "binary offset"))
                    .transpose()?
                    .unwrap_or(0);
                let length = bounded_wire_integer(
                    payload
                        .get("length")
                        .ok_or_else(|| SdkError::invalid("readHostBinary requires length"))?,
                    1024 * 1024,
                    "binary length",
                )?;
                return Ok(json!(self
                    .active_mut()?
                    .session
                    .read_host_binary(id, offset, length)?));
            }
            "retainHostBinary" => {
                self.ensure_open()?;
                self.active_mut()?
                    .session
                    .retain_host_binary(required_str(&payload, "id")?)?;
            }
            "releaseHostBinary" => {
                self.ensure_open()?;
                self.active_mut()?
                    .session
                    .release_host_binary(required_str(&payload, "id")?)?;
            }
            "beginDevPackAttempt" => {
                return serde_json::to_value(self.begin_dev_pack_attempt(payload)?)
                    .map_err(SdkError::invalid)
            }
            "applyDevPackAttempt" => {
                return serde_json::to_value(self.apply_dev_pack_attempt(payload)?)
                    .map_err(SdkError::invalid)
            }
            "queryDevPackAttempt" => {
                return serde_json::to_value(self.query_dev_pack_attempt(
                    required_str(&payload, "ownerId")?,
                    required_str(&payload, "attemptId")?,
                )?)
                .map_err(SdkError::invalid)
            }
            "acceptedPackIdentity" => {
                return serde_json::to_value(self.accepted_pack_identity()?)
                    .map_err(SdkError::invalid)
            }
            "cancelDevPackAttempt" => {
                return serde_json::to_value(self.cancel_dev_pack_attempt(
                    required_str(&payload, "ownerId")?,
                    required_str(&payload, "attemptId")?,
                )?)
                .map_err(SdkError::invalid)
            }
            "hostSurface" => match required_str(&payload, "action")? {
                "attach" => {
                    return serde_json::to_value(self.begin_host_surface()?)
                        .map_err(SdkError::invalid)
                }
                "detach" => self.end_host_surface(&HostSurfaceIdentity {
                    owner_id: required_str(&payload, "ownerId")?.into(),
                    surface_generation: required_str(&payload, "surfaceGeneration")?.into(),
                })?,
                _ => {
                    return Err(SdkError::invalid(
                        "hostSurface action must be attach or detach",
                    ))
                }
            },
            "observeHostLayout" => {
                if payload.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
                    return Err(SdkError::new(
                        "ERR_PROTOCOL_VERSION",
                        "host layout observation schema must be 1",
                    ));
                }
                let identity = HostSurfaceIdentity {
                    owner_id: required_str(&payload, "ownerId")?.into(),
                    surface_generation: required_str(&payload, "surfaceGeneration")?.into(),
                };
                let metrics = serde_json::from_value(
                    payload
                        .get("windowMetrics")
                        .cloned()
                        .ok_or_else(|| SdkError::invalid("observation requires windowMetrics"))?,
                )
                .map_err(SdkError::invalid)?;
                return serde_json::to_value(self.observe_host_layout(identity, metrics)?)
                    .map_err(SdkError::invalid);
            }
            "hostLayout" => self
                .update_host_layout(serde_json::from_value(payload).map_err(SdkError::invalid)?)?,
            "completeNavigationLayout" => {
                let ticket = required_str(&payload, "ticket")?.to_owned();
                let layout =
                    serde_json::from_value(payload.get("layout").cloned().ok_or_else(|| {
                        SdkError::invalid("completeNavigationLayout requires layout")
                    })?)
                    .map_err(SdkError::invalid)?;
                self.complete_navigation_host_layout(&ticket, layout)?;
            }
            "cancelNavigation" => {
                self.ensure_open()?;
                let ticket = required_str(&payload, "ticket")?.to_owned();
                let batch = self.active_mut()?.session.cancel_navigation(
                    &ticket,
                    container_bridge::BridgeErrorCode::Cancelled,
                    "host cancelled navigation",
                )?;
                self.observe_batch(&batch)?;
                self.finish_operation()?;
            }
            "load" => {
                let path = required_str(&payload, "packPath")?;
                let options = LoadOptions {
                    initial_host_layout: payload
                        .get("initialHostLayout")
                        .map(|value| {
                            serde_json::from_value(value.clone()).map_err(SdkError::invalid)
                        })
                        .transpose()?,
                    initial_host_chrome: payload
                        .get("initialHostChrome")
                        .map(|value| {
                            serde_json::from_value(value.clone()).map_err(SdkError::invalid)
                        })
                        .transpose()?,
                    route: payload
                        .get("route")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    options: payload
                        .get("options")
                        .map(|v| {
                            v.as_object()
                                .cloned()
                                .ok_or_else(|| SdkError::invalid("options must be an object"))
                        })
                        .transpose()?
                        .unwrap_or_default(),
                };
                self.load(PackSource::Directory(path.into()), options)?;
            }
            "classifyDevPack" => {
                let path = required_str(&payload, "packPath")?;
                return Ok(
                    json!({"reloadKind":self.classify_dev_pack(PackSource::Directory(path.into()))?}),
                );
            }
            "applyDevPack" => {
                let path = required_str(&payload, "packPath")?;
                let options = LoadOptions {
                    initial_host_layout: payload
                        .get("initialHostLayout")
                        .map(|value| {
                            serde_json::from_value(value.clone()).map_err(SdkError::invalid)
                        })
                        .transpose()?,
                    initial_host_chrome: payload
                        .get("initialHostChrome")
                        .map(|value| {
                            serde_json::from_value(value.clone()).map_err(SdkError::invalid)
                        })
                        .transpose()?,
                    route: payload
                        .get("route")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    options: payload
                        .get("options")
                        .map(|value| {
                            value
                                .as_object()
                                .cloned()
                                .ok_or_else(|| SdkError::invalid("options must be an object"))
                        })
                        .transpose()?
                        .unwrap_or_default(),
                };
                return serde_json::to_value(
                    self.apply_dev_pack(PackSource::Directory(path.into()), options)?,
                )
                .map_err(SdkError::invalid);
            }
            "inspectPackChrome" => {
                let path = required_str(&payload, "packPath")?;
                return self.inspect_pack_chrome(
                    PackSource::Directory(path.into()),
                    payload.get("route").and_then(Value::as_str),
                );
            }
            "hostChrome" => self
                .update_host_chrome(serde_json::from_value(payload).map_err(SdkError::invalid)?)?,
            "setPreviewOccluded" => self.set_preview_occluded(
                payload
                    .get("occluded")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| SdkError::invalid("occluded must be boolean"))?,
            )?,
            "switchTab" => {
                let route = required_str(&payload, "route")?;
                let active = self.active_mut()?;
                active.pack.route(Some(route))?;
                active.dispatch(op::API_CALL, json!({"name":"wx.switchTab", "url":route}))?;
                self.finish_operation()?;
            }
            "clearDevStorage" => {
                self.ensure_open()?;
                self.active_mut()?.session.app_service_mut().clear_storage();
                self.queue_storage()?;
            }
            "devState" => {
                self.ensure_open()?;
                let pages = self
                    .active
                    .as_ref()
                    .map(|active| {
                        active
                            .session
                            .app_service()
                            .pages()
                            .iter()
                            .map(|page| json!({"id":page.id.0,"route":page.path,"data":page.data}))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                return Ok(json!({"state":self.state()?,"pages":pages}));
            }
            "lifecycle" => {
                let event = required_str(&payload, "event")?;
                match event {
                    "show" => self.set_foreground(true)?,
                    "hide" => self.set_foreground(false)?,
                    _ => return Err(SdkError::invalid("lifecycle event must be show or hide")),
                }
            }
            "navigate" => self.navigate(
                required_str(&payload, "route")?,
                payload.get("query").cloned().unwrap_or(json!({})),
                payload
                    .get("replace")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            )?,
            "back" => self.back()?,
            "sendMessage" => {
                self.send_message(payload.get("message").cloned().unwrap_or(Value::Null))?
            }
            "registerHostMethod" => self.register_host_method(required_str(&payload, "name")?)?,
            "completeHostCall" => {
                let result = if let Some(error) = payload.get("error") {
                    Err(serde_json::from_value(error.clone()).map_err(SdkError::invalid)?)
                } else {
                    Ok(payload.get("result").cloned().unwrap_or(Value::Null))
                };
                self.complete_host_api_call(required_str(&payload, "callId")?, result)?;
            }
            "presented" => {
                self.validate_presentation_layout(&payload)?;
                self.acknowledge_presented_inner(
                    payload
                        .get("generation")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| SdkError::invalid("presented requires generation"))?,
                    payload
                        .get("revision")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| SdkError::invalid("presented requires revision"))?,
                )?;
            }
            "pump" => self.pump(
                payload
                    .get("nowNs")
                    .and_then(Value::as_u64)
                    .unwrap_or_else(clock_now_ns),
            )?,
            "flushStorage" => return self.begin_flush_storage(),
            "close" => return self.begin_close(),
            "takeEvents" => return Ok(json!(self.take_events())),
            "state" => return self.state(),
            "renderDiagnostics" => return Ok(self.render_diagnostics.report()),
            "capabilities" => return self.capabilities(),
            "input" => self.input(
                payload
                    .get("events")
                    .and_then(Value::as_array)
                    .cloned()
                    .ok_or_else(|| SdkError::invalid("input requires events array"))?,
            )?,
            "resize" => self.resize(
                required_u32(&payload, "width")?,
                required_u32(&payload, "height")?,
            )?,
            "windowMetrics" => {
                if self.atomic_host_layout() {
                    return Err(SdkError::new(
                        "ERR_UNSUPPORTED_CAPABILITY",
                        "atomic layout requires observeHostLayout followed by hostLayout",
                    ));
                }
                self.update_window_metrics(
                    serde_json::from_value(payload).map_err(SdkError::invalid)?,
                )?;
            }
            _ => {
                return Err(SdkError::invalid(format!(
                    "unknown SDK command: {operation}"
                )))
            }
        }
        self.state()
    }

    fn check_owner(&self) -> Result<(), SdkError> {
        if self.owner == thread::current().id() {
            Ok(())
        } else {
            Err(SdkError::new(
                "ERR_WRONG_THREAD",
                "session must remain on its creating thread",
            ))
        }
    }
    fn ensure_open(&self) -> Result<(), SdkError> {
        self.ensure_lifecycle_open()?;
        if self.identity_blocked() && !self.identity_rebuilding {
            return Err(SdkError::new("ERR_IDENTITY_SWITCHING", "host account changed; this controller is blocked until its new identity is presented"));
        }
        Ok(())
    }
    fn ensure_lifecycle_open(&self) -> Result<(), SdkError> {
        self.check_owner()?;
        if self.closed || self.closing.is_some() {
            Err(SdkError::new("ERR_CLOSED", "session is closing or closed"))
        } else {
            Ok(())
        }
    }
    fn ensure_current_account_epoch(&self) -> Result<(), SdkError> {
        if self.account_epoch_stale() {
            Err(SdkError::new(
                "ERR_IDENTITY_SWITCHING",
                "revoked account cannot render or accept native work",
            ))
        } else {
            Ok(())
        }
    }
    /// Native refreshes are not pending guest API calls. They freeze their
    /// trusted owner before starting asynchronous work, and may only publish
    /// into that exact accepted application/account/session incarnation.
    fn validate_native_snapshot_owner(&self, context: &Value) -> Result<(), SdkError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SnapshotOwner {
            application: TrustedApplication,
            account: HostAccount,
            session_id: String,
        }
        // Full API contexts may carry extra call metadata. Those fields neither
        // authorize this update nor require a still-pending guest call.
        let expected: SnapshotOwner =
            serde_json::from_value(context.clone()).map_err(SdkError::invalid)?;
        let services = self
            .config
            .host_services
            .as_ref()
            .ok_or_else(|| SdkError::invalid("host services not configured"))?;
        let active = self.active.as_ref().ok_or_else(|| {
            SdkError::new("ERR_NOT_LOADED", "native snapshot owner is not loaded")
        })?;
        if expected.application != services.application
            || expected.account != services.account
            || expected.session_id != active.session.config().session_id
            || expected.application.pack_root != active.pack.manifest.integrity.root
        {
            return Err(SdkError::new(
                "ERR_CANCELLED",
                "native snapshot belongs to a retired application, account or session",
            ));
        }
        Ok(())
    }
    fn active_mut(&mut self) -> Result<&mut Active, SdkError> {
        self.active
            .as_mut()
            .ok_or_else(|| SdkError::new("ERR_NOT_LOADED", "no pack loaded"))
    }
    fn push_event(&mut self, event: Value) {
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
            if let Some(front) = self.events.front_mut() {
                *front = json!({"type":"error","error":{"code":"ERR_EVENT_OVERFLOW","message":"SDK event queue overflow; consume events regularly"}});
            }
        }
        self.events.push_back(event);
    }
    fn observe_batch(&mut self, batch: &BridgeBatch) -> Result<(), SdkError> {
        for event in console_events(batch) {
            self.push_event(event);
        }
        for message in &batch.messages {
            if message.op == op::ERROR {
                self.push_event(json!({"type":"error","error":message.payload}));
            }
        }
        validate_batch(batch)
    }
    fn finish_operation(&mut self) -> Result<(), SdkError> {
        self.finish_operation_with_render(true)
    }
    fn finish_operation_with_render(&mut self, render: bool) -> Result<(), SdkError> {
        let mut failure = None;
        let layout_ready = self.host_layout_ready();
        if let Some(active) = self.active.as_mut() {
            if render
                && active.foreground
                && !self.preview_occluded
                && layout_ready
                && !active.session.requires_dev_restart()
                && active.session.pending_navigation().is_none()
            {
                if let Err(error) = active.render(false) {
                    failure = Some(error);
                }
            }
        }
        let console = self
            .active
            .as_mut()
            .map(|active| std::mem::take(&mut active.pending_console))
            .unwrap_or_default();
        for event in console {
            self.push_event(event);
        }
        let health = self.active.as_ref().map(|active| {
            serde_json::to_value(active.session.execution_health()).expect("execution health JSON")
        });
        if health != self.observed_execution_health {
            self.observed_execution_health = health.clone();
            self.push_event(json!({"type":"executionHealth","schemaVersion":1,"sessionId":self.active.as_ref().map(|a|a.session.config().session_id.as_str()),"generation":self.generation,"health":health}));
        }
        let pending_navigation = self
            .active
            .as_ref()
            .and_then(|active| active.session.pending_navigation())
            .map(|request| serde_json::to_value(request).expect("navigation layout JSON"));
        if pending_navigation != self.observed_pending_navigation {
            self.observed_pending_navigation = pending_navigation.clone();
            self.push_event(json!({"type":"navigationLayout", "request":pending_navigation}));
        }
        let navigation = self.active.as_ref().map(|a| {
            (
                a.session.config().session_id.clone(),
                a.session
                    .app_service()
                    .pages()
                    .iter()
                    .map(|p| (p.id.0, p.path.clone()))
                    .collect::<Vec<_>>(),
            )
        });
        if navigation != self.observed_navigation {
            self.observed_navigation = navigation;
            if let Some((session_id, stack)) = &self.observed_navigation {
                let pages: Vec<_> = stack
                    .iter()
                    .map(|(id, route)| json!({"id":id,"route":route}))
                    .collect();
                self.push_event(json!({"type":"navigation","sessionId":session_id,"page":pages.last(),"stack":pages}));
            }
        }
        let chrome = self
            .active
            .as_ref()
            .map(|active| active.session.page_chrome())
            .transpose()?
            .flatten();
        let observed = chrome.map(|value| serde_json::to_value(value).expect("chrome JSON"));
        if observed != self.observed_chrome {
            self.observed_chrome = observed;
            self.chrome_revision = self
                .chrome_revision
                .checked_add(1)
                .ok_or_else(|| SdkError::invalid("chrome revision exhausted"))?;
            self.push_event(
                json!({"type":"chrome","chrome":self.chrome_state()?,"generation":self.generation}),
            );
        }
        let identity = self.active.as_ref().and_then(|a| {
            a.session.view().last_frame_id.map(|_| {
                (
                    a.session.config().session_id.clone(),
                    a.session.renderer().snapshot_revision(),
                )
            })
        });
        if identity != self.observed_frame {
            self.observed_frame = identity;
            self.snapshot_cache = None;
            self.revision = self
                .revision
                .checked_add(1)
                .ok_or_else(|| SdkError::new("ERR_RENDER", "frame revision exhausted"))?;
            if let Some(active) = self.active.as_ref() {
                let status = active.session.page_render_status();
                let observation = active.session.accepted_page_observation();
                self.render_diagnostics.accepted(self.generation, self.revision, json!({
                    "backend":status.backend,"mode":status.mode,"gpuSurface":status.gpu_surface,
                    "prepareMs":status.last_render_ms,
                    "logicalWidth":observation.map(|value|value.frame.viewport.width),
                    "logicalHeight":observation.map(|value|value.frame.viewport.height),
                    "physicalWidth":observation.map(|value|value.target.width),
                    "physicalHeight":observation.map(|value|value.target.height),
                    "pixelRatio":self.config.host.display_metrics.as_ref().map_or(1.0,|value|value.pixel_ratio),
                }));
            }
            self.push_event(json!({"type":"frame","revision":self.revision,"frameId":self.active.as_ref().and_then(|a|a.session.view().last_frame_id)}));
        }
        if let Err(error) = self.queue_storage() {
            if failure.is_none() {
                failure = Some(error);
            }
        }
        if let Err(error) = self.dispatch_effects() {
            if failure.is_none() {
                failure = Some(error);
            }
        }
        if let Some(error) = failure {
            self.push_event(json!({"type":"error","error":error}));
            Err(error)
        } else {
            Ok(())
        }
    }
    fn queue_storage(&mut self) -> Result<(), SdkError> {
        if let (Some(storage), Some(active)) = (&self.storage, &mut self.active) {
            let stamp = active.session.storage_stamp();
            if active.stored_stamp.as_ref() != Some(&stamp) {
                storage.queue(active.session.storage_snapshot())?;
                active.stored_stamp = Some(stamp);
            }
        }
        Ok(())
    }
}

impl container_core::JsEngine for V8Engine {
    fn install_api_delivery_provider(
        &mut self,
        provider: std::sync::Arc<dyn container_core::ApiDeliveryProvider>,
    ) -> Result<(), container_core::EngineError> {
        #[cfg(not(feature = "v8-native"))]
        {
            let _ = provider;
            Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                "native V8 API delivery claims are unavailable",
            ))
        }
        #[cfg(feature = "v8-native")]
        self.native
            .as_ref()
            .ok_or_else(|| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    "V8 is unavailable",
                )
            })?
            .api_delivery_provider
            .install(provider)
    }

    fn install_sync_host_api(
        &mut self,
        provider: std::sync::Arc<dyn container_core::SyncHostApi>,
    ) -> Result<(), container_core::EngineError> {
        #[cfg(not(feature = "v8-native"))]
        {
            let _ = provider;
            Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                "native V8 synchronous host callback is unavailable",
            ))
        }
        #[cfg(feature = "v8-native")]
        {
            let native = self.native.as_mut().ok_or_else(|| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    "V8 is unavailable",
                )
            })?;
            native.install_sync_host_api(provider).ok_or_else(|| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    "cannot install V8 synchronous host callback",
                )
            })
        }
    }
    fn load_module(
        &mut self,
        module: &[u8],
    ) -> Result<container_core::ModuleId, container_core::EngineError> {
        if module.is_empty() {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::ModuleLoad,
                EngineError::EmptyModule.to_string(),
            ));
        }
        if self.interrupted {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                EngineError::Interrupted.to_string(),
            ));
        }
        if self.mode() != EngineMode::V8 {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::ModuleLoad,
                EngineError::NativeBackendUnavailable.to_string(),
            ));
        }

        #[cfg(feature = "v8-native")]
        let source = match std::str::from_utf8(module) {
            Ok(source) => source,
            Err(_) => {
                return Err(container_core::EngineError::new(
                    container_core::EngineErrorCode::ModuleLoad,
                    EngineError::InvalidUtf8.to_string(),
                ))
            }
        };
        let id = container_core::ModuleId((self.loaded_modules + 1) as u64);

        #[cfg(feature = "v8-native")]
        {
            self.native.as_ref().ok_or_else(|| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::ModuleLoad,
                    EngineError::NativeBackendUnavailable.to_string(),
                )
            })?;
            self.install_host_environment_payload(serde_json::json!({
                "kind":"module-command", "operation":"anonymous", "id":"",
                "number":id.0, "source":source,
            }))
            .map_err(EngineError::into_core_error)?;
            if let Some(native) = &mut self.native {
                native.modules.insert(id.0, source.to_owned());
            }
        }

        self.loaded_modules = id.0 as usize;
        Ok(id)
    }

    fn call(
        &mut self,
        target: container_core::CallTarget,
        args: container_core::ValueBatch,
    ) -> Result<container_core::ValueBatch, container_core::EngineError> {
        if self.interrupted {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                EngineError::Interrupted.to_string(),
            ));
        }
        if self.mode() != EngineMode::V8 {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                EngineError::NativeBackendUnavailable.to_string(),
            ));
        }
        #[cfg(feature = "v8-native")]
        if matches!(&target, container_core::CallTarget::Global { name } if name == "__container_set_storage_snapshot")
        {
            let mut snapshot = args
                .first()
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if let Some(object) = snapshot.as_object_mut() {
                object
                    .entry("values")
                    .or_insert_with(|| serde_json::json!({}));
                object
                    .entry("undefinedKeys")
                    .or_insert_with(|| serde_json::json!([]));
            }
            self.install_host_environment_payload(
                serde_json::json!({"kind":"storage-restore","storage":snapshot}),
            )
            .map_err(EngineError::into_core_error)?;
            return Ok(vec![serde_json::Value::Bool(true)]);
        }
        if matches!(
            &target,
            container_core::CallTarget::Global { name } if name == "__container_drain_timers"
        ) {
            return self.drain_native_timer_tasks(args);
        }
        let args_json = serde_json::to_string(&args).map_err(|error| {
            container_core::EngineError::new(
                container_core::EngineErrorCode::Call,
                format!("cannot serialize argument batch: {error}"),
            )
        })?;
        let effect_drain = matches!(&target, container_core::CallTarget::Global { name } if name == "__container_drain_events");
        let (module_id, name) = match target {
            container_core::CallTarget::Global { name } => (None, name),
            container_core::CallTarget::Module { id, export } => (Some(id.0), export),
        };

        #[cfg(feature = "v8-native")]
        {
            let native = self.native.as_mut().ok_or_else(|| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    EngineError::NativeBackendUnavailable.to_string(),
                )
            })?;
            let encoded = native
                .call_batch(module_id, &name, &args_json)
                .map_err(|message| {
                    container_core::EngineError::new(container_core::EngineErrorCode::Call, message)
                })?;
            let mut value = decode_native_result_json(&encoded).map_err(|error| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    format!("V8 returned invalid JSON: {error}"),
                )
            })?;
            if effect_drain {
                // Strip all guest envelopes before authenticating the single
                // canonical pending drain through the retained native channel.
                if let Some(values) = value.as_array_mut() {
                    for value in values {
                        if let Some(batch) = value.as_object_mut() {
                            batch.remove("__componentMutations");
                            batch.remove("__dataWrites");
                            batch.remove("__storageTransactions");
                        }
                    }
                } else if let Some(batch) = value.as_object_mut() {
                    batch.remove("__componentMutations");
                    batch.remove("__dataWrites");
                    batch.remove("__storageTransactions");
                }
                let token = value
                    .get("__containerDrainId")
                    .and_then(serde_json::Value::as_u64);
                if let Some(token) = token {
                    let request = serde_json::to_string(
                        &serde_json::json!({"kind":"storage-transactions","drainId":token}),
                    )
                    .expect("storage drain token");
                    let transactions = latch_native_control_result(
                        &mut self.interrupted,
                        native.capture_receiver_incarnations(&request),
                    )?;
                    let transactions: serde_json::Value = serde_json::from_str(&transactions)
                        .map_err(|error| {
                            container_core::EngineError::new(
                                container_core::EngineErrorCode::Call,
                                error.to_string(),
                            )
                        })?;
                    let request = serde_json::to_string(
                        &serde_json::json!({"kind":"component-mutations","drainId":token}),
                    )
                    .expect("component drain token");
                    let mutations = latch_native_control_result(
                        &mut self.interrupted,
                        native.capture_receiver_incarnations(&request),
                    )?;
                    let mutations: serde_json::Value =
                        serde_json::from_str(&mutations).map_err(|error| {
                            container_core::EngineError::new(
                                container_core::EngineErrorCode::Call,
                                error.to_string(),
                            )
                        })?;
                    if mutations
                        .as_object()
                        .is_some_and(|records| !records.is_empty())
                    {
                        value["__componentMutations"] = mutations;
                    }
                    let request = serde_json::to_string(
                        &serde_json::json!({"kind":"data-write-receipts","drainId":token}),
                    )
                    .expect("write drain token");
                    let writes = latch_native_control_result(
                        &mut self.interrupted,
                        native.capture_receiver_incarnations(&request),
                    )?;
                    let writes: serde_json::Value =
                        serde_json::from_str(&writes).map_err(|error| {
                            container_core::EngineError::new(
                                container_core::EngineErrorCode::Call,
                                error.to_string(),
                            )
                        })?;
                    value["__dataWrites"] = writes;
                    value["__storageTransactions"] = transactions;
                    let ack = serde_json::to_string(
                        &serde_json::json!({"kind":"effects-ack", "drainId":token,"keepStorage":self.deferred_storage_commit}),
                    )
                    .expect("effect token serialization");
                    latch_native_control_result(
                        &mut self.interrupted,
                        native.install_host_environment(&ack, false),
                    )?;
                    value.as_object_mut().unwrap().remove("__containerDrainId");
                }
            }
            Ok(match value {
                serde_json::Value::Array(values) => values,
                value => vec![value],
            })
        }

        #[cfg(not(feature = "v8-native"))]
        {
            let _ = (module_id, name, args_json, args, effect_drain);
            unreachable!("stub mode returned before constructing a native call")
        }
    }

    fn drain_microtasks(&mut self) -> Result<(), container_core::EngineError> {
        if self.interrupted {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Interrupted,
                EngineError::Interrupted.to_string(),
            ));
        }
        if self.mode() != EngineMode::V8 {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Microtasks,
                EngineError::NativeBackendUnavailable.to_string(),
            ));
        }
        #[cfg(feature = "v8-native")]
        if let Some(native) = &mut self.native {
            let _ = native.drain_worker_messages();
            {
                let platform = initialize_v8_platform();
                let mut isolate = native.isolate.lock();
                // 排空 V8 前台任务队列（例如 WebAssembly 异步编译/实例化及 JIT 分层编译完成回调）。
                while v8::Platform::pump_message_loop(platform, &isolate, false) {}
                isolate.perform_microtask_checkpoint();
                let mut pumped = false;
                while v8::Platform::pump_message_loop(platform, &isolate, false) {
                    pumped = true;
                }
                if pumped {
                    isolate.perform_microtask_checkpoint();
                }
            }
            if native.drain_worker_messages() {
                native.isolate.lock().perform_microtask_checkpoint();
            }
            let result = native.flush_unhandled_rejections();
            if result
                .as_ref()
                .is_err_and(|error| error.code == container_core::EngineErrorCode::Interrupted)
            {
                self.interrupted = true;
                #[cfg(feature = "v8-native")]
                if let Some(native) = &self.native {
                    native.terminal_resources.retire();
                }
            }
            return result;
        }
        Err(container_core::EngineError::new(
            container_core::EngineErrorCode::Microtasks,
            EngineError::NativeBackendUnavailable.to_string(),
        ))
    }

    fn snapshot(
        &mut self,
    ) -> Result<Option<container_core::Snapshot>, container_core::EngineError> {
        if self.mode() != EngineMode::V8 {
            return Err(container_core::EngineError::new(
                container_core::EngineErrorCode::Snapshot,
                EngineError::NativeBackendUnavailable.to_string(),
            ));
        }
        // Runtime snapshots need an embedder-defined startup blob and a
        // module serializer. Returning None is the trait's explicit
        // "snapshot unavailable" result; it does not claim V8 is unavailable.
        Ok(None)
    }

    fn interrupt(&mut self) {
        <Self as JsEngineAdapter>::interrupt(self);
    }
}


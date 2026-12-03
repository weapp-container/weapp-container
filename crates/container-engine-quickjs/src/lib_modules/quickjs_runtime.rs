impl QuickJsEngine {
    /// Feature-only private exception interval. No public global/job checkpoint.
    #[cfg(all(feature = "quickjs-native", feature = "conformance-observation"))]
    pub fn observe_conformance_exceptions(
        &mut self,
        request: &container_core::ConformanceExceptionRequest,
    ) -> Result<container_core::ConformanceExceptionObservation, EngineError> {
        let value = self.capture_receiver_transport(serde_json::json!({
            "kind":"conformance-exceptions", "request":request
        }))?;
        serde_json::from_value(value).map_err(|error| EngineError::ScriptError(error.to_string()))
    }

    /// Native-owned desired media state; no public queue or job checkpoint.
    #[cfg(feature = "quickjs-native")]
    pub fn capture_media_query_state(
        &mut self,
        revision: Option<u64>,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({
            "kind":"media-query-state", "revision":revision.map(|value| value.to_string())
        }))
    }

    /// Native-owned desired intersection state; no public queue or job checkpoint.
    #[cfg(feature = "quickjs-native")]
    pub fn capture_intersection_query_state(
        &mut self,
        revision: Option<u64>,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({
            "kind":"intersection-query-state", "revision":revision.map(|value| value.to_string())
        }))
    }

    #[cfg(feature = "quickjs-native")]
    pub fn capture_component_snapshot_receipts(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        if scopes.len() > 100_000 {
            return Err(EngineError::ScriptError(
                "component scope budget exceeded".into(),
            ));
        }
        self.capture_receiver_transport(serde_json::json!({"pageId":page_id.to_string(),"scopes":scopes,"componentSnapshots":true}))
    }

    /// Completed mutation data captured during its ordinary guest turn.
    #[cfg(feature = "quickjs-native")]
    pub fn capture_component_data_receipts(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"pageId":page_id.to_string(),"scopes":scopes,"componentSnapshots":true,"componentData":true}))
    }

    /// Stage/commit only native-owned component event and selection metadata.
    #[cfg(feature = "quickjs-native")]
    pub fn component_presentation(
        &mut self,
        mut request: serde_json::Value,
    ) -> Result<serde_json::Value, EngineError> {
        request["kind"] = serde_json::json!("component-presentation");
        self.capture_receiver_transport(request)
    }

    #[cfg(feature = "quickjs-native")]
    pub fn capture_selector_query_requests(
        &mut self,
        after: u64,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(
            serde_json::json!({"kind":"selector-query-requests","after":after.to_string()}),
        )
    }

    #[cfg(feature = "quickjs-native")]
    pub fn capture_owned_canvas_requests(
        &mut self,
        after: u64,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(
            serde_json::json!({"kind":"canvas-draw-requests","after":after.to_string()}),
        )
    }

    #[cfg(feature = "quickjs-native")]
    pub fn capture_animation_write_snapshot(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"animation-write-snapshot","pageId":page_id.to_string(),"scopes":scopes}))
    }
    #[cfg(feature = "quickjs-native")]
    pub fn prepare_animation_host_writes(
        &mut self,
        page_id: u64,
        paths: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"animation-host-write-prepare","pageId":page_id.to_string(),"paths":paths}))
    }
    #[cfg(feature = "quickjs-native")]
    pub fn finish_animation_host_writes(
        &mut self,
        ticket: &str,
        completed: bool,
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"animation-host-write-finish","ticket":ticket,"completed":completed}))
    }

    #[cfg(feature = "quickjs-native")]
    pub fn capture_selector_query_receivers(
        &mut self,
        page_id: u64,
        scopes: &[String],
    ) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"selector-query-receivers","pageId":page_id.to_string(),"scopes":scopes}))
    }

    #[cfg(feature = "quickjs-native")]
    fn capture_receiver_transport(
        &mut self,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, EngineError> {
        self.with_execution(|engine| {
            let code = container_core::EngineErrorCode::Call;
            let encoded = serde_json::to_vec(&payload)
                .map_err(|error| container_core::EngineError::new(code, error.to_string()))?;
            let native = engine.native.as_ref().ok_or_else(|| {
                container_core::EngineError::new(
                    code,
                    EngineError::NativeBackendUnavailable.to_string(),
                )
            })?;
            let encoded = native.context.with(|ctx| {
                let result = || -> rquickjs::Result<String> {
                    let payload = ctx.json_parse(encoded.as_slice())?;
                    let capture = native.receiver_incarnations.clone().restore(&ctx)?;
                    capture.call((payload,))
                };
                result().map_err(|error| {
                    let error = native_execution_error(&engine.execution, &ctx, error, code);
                    if error.code == code {
                        container_core::EngineError::new(
                            code,
                            "native receiver identity unavailable",
                        )
                    } else {
                        error
                    }
                })
            })?;
            engine.execution.check()?;
            serde_json::from_str(&encoded)
                .map_err(|error| container_core::EngineError::new(code, error.to_string()))
        })
        .map_err(EngineError::Execution)
    }

    /// Dispatch through the bootstrap-retained listener loop. The expected
    /// snapshot is checked before admission and immediately before each actual
    /// receiver invocation. This is one task and performs no job checkpoint.
    #[cfg(feature = "quickjs-native")]
    pub fn invoke_receiver_event(
        &mut self,
        page_id: u64,
        expected: &serde_json::Value,
        event: &serde_json::Value,
        rethrow_handler_error: bool,
    ) -> Result<serde_json::Value, EngineError> {
        self.with_execution(|engine| {
            let code = container_core::EngineErrorCode::Call;
            let encoded = serde_json::to_vec(&serde_json::json!({
                "pageId":page_id.to_string(),"expected":expected,"event":event,
                "rethrowHandlerError":rethrow_handler_error
            }))
            .map_err(|error| container_core::EngineError::new(code, error.to_string()))?;
            let native = engine.native.as_ref().ok_or_else(|| {
                container_core::EngineError::new(
                    code,
                    EngineError::NativeBackendUnavailable.to_string(),
                )
            })?;
            let encoded = native.context.with(|ctx| {
                let result = || -> rquickjs::Result<String> {
                    let payload = ctx.json_parse(encoded.as_slice())?;
                    let invoke = native.receiver_event.clone().restore(&ctx)?;
                    invoke.call((payload,))
                };
                result()
                    .map_err(|error| native_execution_error(&engine.execution, &ctx, error, code))
            })?;
            engine.execution.check()?;
            serde_json::from_str(&encoded)
                .map_err(|error| container_core::EngineError::new(code, error.to_string()))
        })
        .map_err(EngineError::Execution)
    }

    /// Bind one real navigation target through a bootstrap-private handle.
    /// This bookkeeping operation invokes no application callback/checkpoint.
    #[cfg(feature = "quickjs-native")]
    pub fn bind_event_channel(
        &mut self,
        request_id: u64,
        page_id: u64,
    ) -> Result<bool, EngineError> {
        self.with_execution(|engine| {
            let native = engine.native.as_ref().ok_or_else(|| {
                container_core::EngineError::new(
                    container_core::EngineErrorCode::Call,
                    EngineError::NativeBackendUnavailable.to_string(),
                )
            })?;
            let bound = native.context.with(|ctx| {
                let result = || -> rquickjs::Result<bool> {
                    let bind = native.event_channel_binding.clone().restore(&ctx)?;
                    bind.call((request_id.to_string(), page_id.to_string()))
                };
                result().map_err(|error| {
                    native_execution_error(
                        &engine.execution,
                        &ctx,
                        error,
                        container_core::EngineErrorCode::Call,
                    )
                })
            })?;
            engine.execution.check()?;
            Ok(bound)
        })
        .map_err(EngineError::Execution)
    }

    /// Native event identity is checked by Session before this retained ingress.
    #[cfg(feature = "quickjs-native")]
    pub fn dispatch_finite_notification(
        &mut self,
        api: &str,
        event: &serde_json::Value,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(serde_json::json!({
            "kind":"finite-notification", "api":api, "event":event,
        }))
    }

    #[cfg(feature = "quickjs-native")]
    pub fn finite_notification_snapshot(&mut self) -> Result<serde_json::Value, EngineError> {
        self.capture_receiver_transport(serde_json::json!({"kind":"finite-notification-snapshot"}))
    }

    #[cfg(feature = "quickjs-native")]
    pub fn retire_finite_notification_object(
        &mut self,
        object_id: &str,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(serde_json::json!({
            "kind":"finite-notification-object-retire", "objectId":object_id,
        }))
    }

    #[cfg(feature = "quickjs-native")]
    pub fn acknowledge_finite_notification_cancellations(
        &mut self,
        subscription_id: &str,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(serde_json::json!({
            "kind":"finite-notification-cancel-ack", "subscriptionId":subscription_id,
        }))
    }

    #[cfg(feature = "quickjs-native")]
    pub fn install_host_environment(
        &mut self,
        snapshot: &container_core::HostEnvironmentSnapshot,
    ) -> Result<(), EngineError> {
        let payload = serde_json::to_value(snapshot)
            .map_err(|error| EngineError::ScriptError(error.to_string()))?;
        self.install_host_environment_payload(payload)
    }

    #[cfg(feature = "quickjs-native")]
    pub fn performance_navigation(
        &mut self,
        phase: &str,
        entry: &serde_json::Value,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(serde_json::json!({
            "kind": format!("performance-navigation-{phase}"),
            "entry": entry,
        }))
    }

    #[cfg(feature = "quickjs-native")]
    fn install_host_environment_payload(
        &mut self,
        payload: serde_json::Value,
    ) -> Result<(), EngineError> {
        self.with_execution(|engine| {
            engine.install_host_environment_payload_within_turn(payload, true)
        })
        .map_err(EngineError::Execution)
    }

    #[cfg(feature = "quickjs-native")]
    fn install_host_environment_payload_within_turn(
        &mut self,
        payload: serde_json::Value,
        check_completion: bool,
    ) -> Result<(), container_core::EngineError> {
        let module_command =
            payload.get("kind").and_then(serde_json::Value::as_str) == Some("module-command");
        let code = if module_command {
            container_core::EngineErrorCode::ModuleLoad
        } else {
            container_core::EngineErrorCode::Call
        };
        let encoded = serde_json::to_vec(&payload)
            .map_err(|error| container_core::EngineError::new(code, error.to_string()))?;
        let native = self.native.as_ref().ok_or_else(|| {
            container_core::EngineError::new(
                code,
                EngineError::NativeBackendUnavailable.to_string(),
            )
        })?;
        self.execution.check()?;
        native.context.with(|ctx| {
            let result = || -> rquickjs::Result<bool> {
                let payload = ctx.json_parse(encoded.as_slice())?;
                let installer = native.host_environment.clone().restore(&ctx)?;
                installer.call((payload,))
            };
            let accepted = result().map_err(|error| {
                let error = native_execution_error(&self.execution, &ctx, error, code);
                if error.code == code && !module_command {
                    container_core::EngineError::new(code, "host environment installation failed")
                } else {
                    error
                }
            })?;
            if check_completion {
                self.execution.check()?;
            }
            if accepted {
                Ok(())
            } else {
                Err(container_core::EngineError::new(
                    code,
                    "host environment installation failed",
                ))
            }
        })
    }

    #[cfg(feature = "quickjs-native")]
    fn acknowledge_effect_drain(
        &mut self,
        output: &mut container_core::ValueBatch,
    ) -> Result<(), container_core::EngineError> {
        // Every public envelope is untrusted, including replacement functions
        // returning an array. Only one verified pending drain may add authority.
        for value in output.iter_mut() {
            if let Some(batch) = value.as_object_mut() {
                batch.remove("__componentMutations");
                batch.remove("__dataWrites");
                batch.remove("__storageTransactions");
            }
        }
        let token = (output.len() == 1)
            .then(|| output.first())
            .flatten()
            .and_then(serde_json::Value::as_object)
            .and_then(|batch| batch.get("__containerDrainId"))
            .and_then(serde_json::Value::as_u64);
        if let Some(token) = token {
            let transactions = self
                .capture_receiver_transport(
                    serde_json::json!({"kind":"storage-transactions","drainId":token}),
                )
                .map_err(EngineError::into_core_error)?;
            let mutations = self
                .capture_receiver_transport(
                    serde_json::json!({"kind":"component-mutations","drainId":token}),
                )
                .map_err(EngineError::into_core_error)?;
            if mutations
                .as_object()
                .is_some_and(|records| !records.is_empty())
            {
                output.first_mut().unwrap()["__componentMutations"] = mutations;
            }
            let writes = self
                .capture_receiver_transport(
                    serde_json::json!({"kind":"data-write-receipts","drainId":token}),
                )
                .map_err(EngineError::into_core_error)?;
            output.first_mut().unwrap()["__dataWrites"] = writes;
            output.first_mut().unwrap()["__storageTransactions"] = transactions;
            // JSON conversion and the ordinary call's completion guard already
            // succeeded. ACK is the consumption commit: no final budget check
            // may turn a consumed batch into an undelivered error afterward.
            self.install_host_environment_payload_within_turn(
                serde_json::json!({"kind":"effects-ack", "drainId":token,"keepStorage":self.deferred_storage_commit}),
                false,
            )?;
            output
                .first_mut()
                .and_then(serde_json::Value::as_object_mut)
                .unwrap()
                .remove("__containerDrainId");
        }
        Ok(())
    }

    /// Prepare without a microtask checkpoint or an application-writable global.
    #[cfg(feature = "quickjs-native")]
    pub fn prepare_page_mirror(
        &mut self,
        token: &str,
        records: &serde_json::Value,
    ) -> Result<serde_json::Value, EngineError> {
        self.with_execution(|engine| {
            let code = container_core::EngineErrorCode::Call;
            let encoded = serde_json::to_vec(
                &serde_json::json!({"kind":"pages-prepare", "token":token, "records":records}),
            )
            .map_err(|error| container_core::EngineError::new(code, error.to_string()))?;
            let native = engine.native.as_ref().ok_or_else(|| {
                container_core::EngineError::new(code, "QuickJS native provider unavailable")
            })?;
            let result = native.context.with(|ctx| {
                let operation = || -> rquickjs::Result<String> {
                    let payload = ctx.json_parse(encoded.as_slice())?;
                    native
                        .host_environment
                        .clone()
                        .restore(&ctx)?
                        .call((payload,))
                };
                operation()
                    .map_err(|error| native_execution_error(&engine.execution, &ctx, error, code))
            })?;
            engine.execution.check()?;
            serde_json::from_str(&result)
                .map_err(|error| container_core::EngineError::new(code, error.to_string()))
        })
        .map_err(EngineError::Execution)
    }

    #[cfg(feature = "quickjs-native")]
    pub fn commit_page_mirror(&mut self, token: &str) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"pages-commit", "token":token}),
        )
    }

    #[cfg(feature = "quickjs-native")]
    pub fn cancel_page_mirror(&mut self, token: &str) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"pages-cancel", "token":token}),
        )
    }

    /// Compatibility surface; uses the same trusted retained transport.
    #[cfg(feature = "quickjs-native")]
    pub fn set_capabilities(
        &mut self,
        capabilities: &std::collections::BTreeMap<String, String>,
    ) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"capabilities", "capabilities":capabilities}),
        )
    }

    #[cfg(feature = "quickjs-native")]
    pub fn set_dom_query_contract(&mut self, enabled: bool) -> Result<(), EngineError> {
        self.install_host_environment_payload(
            serde_json::json!({"kind":"dom-query", "enabled":enabled}),
        )
    }

}

impl Session {
    fn prepare_browser_view_within_turn(
        &mut self,
        payload: &Value,
        surface_generation: u64,
    ) -> Result<BrowserViewSubmission, BridgeError> {
        self.ensure_engine_execution_healthy()?;
        self.ensure_view_execution_healthy()?;
        self.ensure_initialized()?;
        if self.app_service.lifecycle().state() != container_core::LifecycleState::Active {
            return Err(stale("browser presentation requires an active application"));
        }
        if !self.config.browser_view_enabled || !self.browser_route_active() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "no browser presentation backend enabled for this page",
            ));
        }
        if surface_generation < self.browser_view.generation {
            return Err(stale("stale browser surface generation"));
        }
        if self.browser_view.development.is_some() {
            return self.prepare_staged_dev_browser_view(payload, surface_generation);
        }
        let input = self.load_manifest_view_input(object_payload(payload)?, None)?;
        let page = self
            .app_service
            .pages()
            .current()
            .ok_or_else(|| invalid("browser presentation requires an active page"))?;
        if page.path != input.render.route_path {
            return Err(stale("browser template does not belong to the active page"));
        }
        if page.id.0 > 9_007_199_254_740_991 || input.render.frame_id > 9_007_199_254_740_991 {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "ViewDocument v1 identity exceeds the browser exact integer range",
            ));
        }
        let previous_page = page.id;
        let input_lifetime = self.input_lifetime_revision;
        let had_contacts = !self.browser_view.contacts.is_empty();
        // Evaluation can dispose scopes before a candidate is committed. End
        // old gestures now; a failed candidate retains only the old picture.
        self.browser_view.suspended = true;
        let retirement = self.settle_browser_contact_retirement("view-rebuilt");
        self.invalidate_browser_candidate();
        retirement?;
        if self.app_service.lifecycle().state() != container_core::LifecycleState::Active
            || self.app_service.pages().current().map(|page| page.id) != Some(previous_page)
            || self.input_lifetime_revision != input_lifetime
        {
            return Err(stale("page changed during browser contact cancellation"));
        }
        let input = if had_contacts {
            self.load_manifest_view_input(object_payload(payload)?, None)?
        } else {
            input
        };
        let sequence = self
            .browser_view
            .sequence
            .checked_add(1)
            .ok_or_else(|| invalid("presentation revision exhausted"))?;
        // From this point component preparation can invalidate an older event
        // graph even if it later fails. Suspend input before executing hooks.
        self.browser_view.suspended = true;
        self.browser_view.pending = None;
        let prepared = self.evaluate_manifest_view_input(input, None)?;
        self.ensure_engine_execution_healthy()?;
        if self.input_lifetime_revision != input_lifetime {
            return Err(stale(
                "logical input lifetime changed during View preparation",
            ));
        }
        let topology = ViewTopology::from_document(&prepared.document)
            .map_err(|error| invalid(error.to_string()))?;
        let key = PresentationKey {
            session_id: self.config.session_id.clone(),
            page_id: prepared.document.page_id,
            document_revision: prepared.document.revision,
            presentation_revision: sequence,
            surface_generation,
            profile: RendererProfile::WebView,
        };
        key.validate().map_err(|error| invalid(error.to_string()))?;
        let viewport = ViewViewport {
            width: f64::from(prepared.input.viewport.width),
            height: f64::from(prepared.input.viewport.height),
        };
        let animation_metadata = animation::submission_metadata(&prepared.animations, sequence)?;
        if self.browser_view.live.enabled && animation_metadata.is_some() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "numeric animation currently requires the v1 browser sample presentation lane",
            ));
        }
        let submission = BrowserViewSubmission {
            version: VIEW_PRESENTATION_VERSION.into(),
            key,
            viewport,
            document: prepared.document,
            animation: animation_metadata,
        };
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        let observer_receivers =
            if !self.browser_view.live.enabled && self.engine_provider_available() {
                // Capture receiver incarnations at evaluation, never from a replacement
                // Page or Component that happens to exist by the time the ACK arrives.
                let scopes = if self.browser_intersection_configured() {
                    Some(development::scopes(&submission.document))
                } else {
                    self.browser_canvas_scopes(&submission.document)?
                };
                scopes
                    .map(|scopes| {
                        self.selector_receiver_snapshot(
                            private_selector::FIRST_PRIVATE_ID,
                            submission.key.page_id,
                            &scopes,
                        )
                        .map(Box::new)
                    })
                    .transpose()?
            } else {
                None
            };
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        let observer_receivers = None;
        self.browser_view.sequence = sequence;
        self.browser_view.generation = surface_generation;
        self.browser_view.pending = Some(Candidate {
            submission: submission.clone(),
            page_input: prepared.input.page_input,
            topology,
            resources: prepared.input.resources,
            geometry: None,
            permit: None,
            live: None,
            observer_receivers,
            animations: prepared.animations,
            animation_baseline: None,
            development: None,
        });
        Ok(submission)
    }

    /// The host sends geometry while its candidate is hidden. Acceptance of
    /// this batch grants a commit permit; it does not run ready or accept input.
    pub fn prepare_browser_commit(
        &mut self,
        geometry: BrowserGeometryBatch,
    ) -> Result<BrowserCommitPermit, BridgeError> {
        self.with_engine_host_turn(None, |session| {
            session.prepare_browser_commit_within_turn(geometry)
        })
    }

    fn prepare_browser_commit_within_turn(
        &mut self,
        geometry: BrowserGeometryBatch,
    ) -> Result<BrowserCommitPermit, BridgeError> {
        if self.browser_view.live.enabled {
            return Err(BridgeError::protocol(
                "v1 geometry permits cannot authorize a live document",
            ));
        }
        self.ensure_engine_execution_healthy()?;
        self.ensure_view_execution_healthy()?;
        geometry
            .validate()
            .map_err(|error| invalid(error.to_string()))?;
        if !self.browser_key_is_current(&geometry.key) {
            return Err(stale(
                "browser candidate belongs to a retired page or surface",
            ));
        }
        animation::validate_template_animations(self, &geometry)?;
        let prepared = self
            .browser_view
            .pending
            .as_ref()
            .ok_or_else(|| stale("no pending browser candidate"))?;
        validate_geometry(&prepared.submission, &prepared.topology, &geometry)?;
        self.prepare_dev_browser_permit()?;
        let pending = self
            .browser_view
            .pending
            .as_mut()
            .ok_or_else(|| stale("no pending browser candidate"))?;
        validate_geometry(&pending.submission, &pending.topology, &geometry)?;
        if let Some(old) = &pending.geometry {
            if old != &geometry {
                return Err(stale(
                    "prepared browser geometry cannot change under a commit permit",
                ));
            }
            return Ok(pending
                .permit
                .clone()
                .expect("prepared geometry has permit"));
        }
        let permit = BrowserCommitPermit {
            version: VIEW_PRESENTATION_VERSION.into(),
            key: geometry.key.clone(),
            epoch: geometry.epoch.to_string(),
            permit_id: format!(
                "view:{}:{}",
                geometry.key.presentation_revision, geometry.key.surface_generation
            ),
        };
        pending.geometry = Some(geometry);
        pending.permit = Some(permit.clone());
        Ok(permit)
    }

    /// Called only after the browser has made the permitted candidate visible.
    /// The caller confirms the browser transaction after receiving this result.
    /// Repeated ACKs return the same accepted identity without repeating hooks.
    pub fn acknowledge_browser_presentation(
        &mut self,
        permit: &BrowserCommitPermit,
    ) -> Result<BridgeBatch, BridgeError> {
        if self.browser_view.live.enabled || permit.version != VIEW_PRESENTATION_VERSION {
            return Err(BridgeError::protocol(
                "v1 ACK cannot accept a live document permit",
            ));
        }
        self.with_engine_batch_turn(None, |session| {
            session.acknowledge_browser_presentation_within_turn(permit)
        })
    }

    fn acknowledge_browser_presentation_within_turn(
        &mut self,
        permit: &BrowserCommitPermit,
    ) -> Result<BridgeBatch, BridgeError> {
        self.ensure_engine_execution_healthy()?;
        self.ensure_view_execution_healthy()?;
        if !self.browser_key_is_current(&permit.key) {
            return Err(stale(
                "browser presentation belongs to a retired page or surface",
            ));
        }
        if self.browser_view.pending.is_none()
            && !self.browser_view.suspended
            && self
                .browser_view
                .presented
                .as_ref()
                .is_some_and(|accepted| &accepted.permit == permit)
        {
            return Ok(BridgeBatch::new(vec![]));
        }
        let pending = self
            .browser_view
            .pending
            .as_ref()
            .ok_or_else(|| stale("no permitted browser presentation"))?;
        if pending.permit.as_ref() != Some(permit) {
            return Err(stale("browser presentation permit mismatch"));
        }
        if let Some(animations) = pending.animations.as_ref() {
            self.validate_prepared_animations(animations)?;
        }
        let receivers = pending
            .observer_receivers
            .as_deref()
            .or_else(|| pending.live.as_ref().map(|live| &live.receiver_snapshot))
            .or_else(|| pending.development.as_ref()?.receiver_snapshot.as_ref());
        let canvas_bindings =
            self.prepare_browser_canvas_bindings(&pending.submission.document, receivers)?;
        let component_indexes = self.prepare_dev_browser_publication()?;
        let pending = self
            .browser_view
            .pending
            .take()
            .expect("validated candidate");
        self.accept_browser_canvas_bindings(canvas_bindings);
        let mut observer_receivers = pending.observer_receivers;
        if let Some(mut development) = pending.development {
            if pending.live.is_none() && self.browser_intersection_configured() {
                observer_receivers = development.receiver_snapshot.take().map(Box::new);
            }
            self.publish_dev_browser_presentation(development);
        }
        if let Some(animations) = pending.animations {
            self.accept_prepared_animations(animations);
        } else if pending.page_input.is_none() {
            self.animation_bindings
                .retire_page_topology(permit.key.page_id);
            self.animation_playback
                .retire_page_topology(permit.key.page_id);
        }
        self.browser_view.template_final = Some(permit.clone());
        let frame_id = pending.submission.document.revision;
        self.accepted_view_document = Some(pending.submission.document.clone());
        self.render_blobs = Arc::clone(&pending.resources);
        self.render_resources_verified = true;
        self.view.last_frame_id = Some(frame_id);
        self.observer_frame_page = Some(PageId(permit.key.page_id));
        self.observer_frame_valid = false; // Browser geometry is a separate store.
        self.browser_view.presented = Some(Presented {
            submission: pending.submission,
            page_input: pending.page_input,
            topology: pending.topology,
            resources: pending.resources,
            geometry: pending.geometry.expect("permit owns geometry"),
            permit: permit.clone(),
            receiver_snapshot: pending.live.map(|live| Arc::new(live.receiver_snapshot)),
            observer_receivers,
        });
        self.browser_view.suspended = false;
        // Publication is irreversible even if a ready hook throws or navigates.
        // The result contains committed diagnostics; never roll this key back.
        let request = BridgeEnvelope::event(
            self.config.session_id.clone(),
            "view.presented",
            json!({"key":permit.key}),
        );
        let mut messages = vec![];
        if let Err(error) = self.commit_dev_component_indexes(component_indexes) {
            messages.push(self.render_commit_diagnostic(
                &request,
                frame_id,
                "component metadata",
                &error,
            ));
        }
        if let Err(error) = self.ready_page_components() {
            messages.push(self.render_commit_diagnostic(&request, frame_id, "ready", &error));
        }
        let effects = self
            .ensure_engine_execution_healthy()
            .and_then(|()| self.append_engine_effects(&mut messages));
        if let Err(error) = effects {
            messages.push(self.render_commit_diagnostic(&request, frame_id, "effects", &error));
        }
        self.append_browser_observations(&mut messages);
        self.append_browser_retirement_messages(&mut messages);
        Ok(BridgeBatch::new(messages))
    }

    pub fn abort_browser_view(&mut self, key: &PresentationKey) -> Result<(), BridgeError> {
        if self.browser_view.live.enabled {
            return Err(BridgeError::protocol(
                "v1 abort cannot retire a live document transaction",
            ));
        }
        self.abort_browser_candidate(key)
    }

    fn abort_browser_candidate(&mut self, key: &PresentationKey) -> Result<(), BridgeError> {
        if self.browser_view.template_aborted.as_ref() == Some(key) {
            return Ok(());
        }
        if self
            .browser_view
            .pending
            .as_ref()
            .is_none_or(|pending| &pending.submission.key != key)
        {
            return Err(stale("browser abort does not own the pending candidate"));
        }
        let restore = self.dev_browser_abort_restoration();
        self.browser_view.template_aborted = Some(key.clone());
        self.browser_view.pending = None;
        self.browser_view.development = None;
        self.browser_view.suspended = restore.is_none();
        self.browser_view.development_abort = restore;
        Ok(())
    }

    fn settle_browser_view(&mut self, key: &PresentationKey) -> Result<Value, BridgeError> {
        if let Some(permit) = &self.browser_view.template_final {
            if &permit.key == key {
                return Ok(
                    json!({"ok":true,"version":VIEW_PRESENTATION_VERSION,"key":key,
                    "aborted":false,"presented":true,"permit":permit,"inputEnabled":false}),
                );
            }
        }
        self.abort_browser_view(key)?;
        let mut result =
            json!({"ok":true,"version":VIEW_PRESENTATION_VERSION,"key":key,"aborted":true});
        self.append_dev_browser_restoration(&mut result);
        Ok(result)
    }

    pub(super) fn browser_observer_receivers(&self) -> Option<&Value> {
        let accepted = self.browser_view.presented.as_ref()?;
        accepted
            .observer_receivers
            .as_deref()
            .or(accepted.receiver_snapshot.as_deref())
    }

    /// Native DOM scrolling/editing updates geometry without evaluating View
    /// functions, performing Rust layout or changing document identity.
    /// Direct callers drain observer work on the next owner poll; the
    /// `view.geometry` bridge drains it in the accepting turn.
    pub fn update_browser_geometry(
        &mut self,
        geometry: BrowserGeometryBatch,
    ) -> Result<(), BridgeError> {
        geometry
            .validate()
            .map_err(|error| invalid(error.to_string()))?;
        if !self.is_browser_view_presented() {
            return Err(stale("browser geometry awaits presentation"));
        }
        let accepted = self
            .browser_view
            .presented
            .as_mut()
            .expect("presented view");
        validate_geometry(&accepted.submission, &accepted.topology, &geometry)?;
        if geometry.epoch < accepted.geometry.epoch
            || (geometry.epoch == accepted.geometry.epoch && geometry != accepted.geometry)
        {
            return Err(stale("stale browser geometry epoch"));
        }
        if geometry.epoch != accepted.geometry.epoch {
            accepted.geometry = geometry;
            self.observer_observation_pending |= self.browser_intersections_active();
        }
        Ok(())
    }

    pub fn browser_geometry(&self) -> Option<&BrowserGeometryBatch> {
        self.is_browser_view_presented().then(|| {
            &self
                .browser_view
                .presented
                .as_ref()
                .expect("presented view")
                .geometry
        })
    }

    /// Raw content-addressed application bytes, independently transferred and
    /// hash-verified by the host. Internal executable/style blobs are not made
    /// browser-fetchable merely because their hashes happen to be known.
    pub fn browser_view_resource(
        &self,
        key: &PresentationKey,
        sha256: &str,
    ) -> Result<&[u8], BridgeError> {
        if !self.browser_key_is_current(key) {
            return Err(stale(
                "resource request belongs to a retired browser surface",
            ));
        }
        let (submission, resources) = if let Some(pending) = self
            .browser_view
            .pending
            .as_ref()
            .filter(|p| &p.submission.key == key)
        {
            (&pending.submission, &pending.resources)
        } else if let Some(accepted) = self
            .browser_view
            .presented
            .as_ref()
            .filter(|p| &p.submission.key == key)
        {
            (&accepted.submission, &accepted.resources)
        } else {
            return Err(stale("resource request does not own a retained view"));
        };
        if !submission.document.resources.iter().any(|asset| {
            asset.sha256 == sha256
                && container_core::BufferUrlStore::resource_url(&asset.path).is_none()
        }) {
            return Err(invalid("resource is not declared by this View document"));
        }
        resources
            .get(&format!("sha256:{sha256}"))
            .map(Vec::as_slice)
            .ok_or_else(|| invalid("declared View resource bytes are missing"))
    }

    fn preview_browser_checkbox(
        &self,
        target: &str,
    ) -> Option<crate::checkbox_group::CheckboxChange> {
        let presented = self.browser_view.presented.as_ref()?;
        let state = self.checkbox_groups_for_page(presented.submission.key.page_id);
        crate::checkbox_group::preview_document_checkbox(
            &presented.submission.document.nodes,
            &state,
            target,
        )
    }

    fn emit_browser_checkbox_change(
        &mut self,
        key: &PresentationKey,
        receiver_snapshot: &Option<Arc<Value>>,
        change: crate::checkbox_group::CheckboxChange,
        time_stamp: Option<f64>,
        messages: &mut Vec<BridgeEnvelope>,
    ) -> Result<(), BridgeError> {
        if !self.browser_key_is_current(key) {
            return Ok(());
        }
        let event = BrowserEvent {
            event_type: "change".into(),
            target_occurrence_id: change.group_id.clone(),
            detail: json!({"value": change.values}),
            time_stamp,
            touches: None,
            changed_touches: None,
        };
        let value = {
            let Some(presented) = self.browser_view.presented.as_ref() else {
                return Ok(());
            };
            if presented.submission.key.page_id != key.page_id {
                return Ok(());
            }
            match resolve_browser_event(&presented.topology, key, &event) {
                Ok((value, _)) => value,
                Err(_) => return Ok(()),
            }
        };
        self.commit_checkbox(key.page_id, &change);
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        if value
            .get("dispatches")
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
            && self.engine_provider_available()
        {
            if let Some(expected) = receiver_snapshot {
                self.invoke_browser_receiver_event(
                    key.page_id,
                    expected,
                    &value,
                    EventHandlerErrorPolicy::Report,
                )?;
            } else {
                self.invoke_page_event(
                    self.event_page_registration_index(&Value::Null),
                    value.clone(),
                )?;
            }
        }
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        let _ = (&value, receiver_snapshot);
        self.append_engine_effects(messages)?;
        Ok(())
    }

    fn share_browser_button(
        &mut self,
        key: &PresentationKey,
        receiver_snapshot: Option<&Value>,
        target: &Value,
        messages: &mut Vec<BridgeEnvelope>,
    ) -> Result<(), BridgeError> {
        if !self.browser_key_is_current(key) || !self.engine_provider_available() {
            return Ok(());
        }
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        if let Some(expected) = receiver_snapshot {
            self.verify_browser_event_receivers(key.page_id, expected)?;
        }
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        let _ = receiver_snapshot;
        let options = self.invoke_page_hook_for_id(
            PageId(key.page_id),
            "onShareAppMessage",
            vec![json!({"from":"button","target":target})],
        )?;
        self.append_engine_effects(messages)?;
        if !self.browser_key_is_current(key) || messages.iter().any(effect_continuation_stopped) {
            return Ok(());
        }
        // Use the same capability checks and provider as wx.shareAppMessage.
        // The preview provider records the request, not a completed user share.
        self.call_engine(
            CallTarget::Global {
                name: "__container_share".into(),
            },
            vec![
                json!("wx.shareAppMessage"),
                if options.is_null() {
                    json!({})
                } else {
                    options
                },
            ],
        )?;
        self.append_engine_effects(messages)
    }

    /// One batch of real DOM facts. Handler/path/owner/dataset fields are not
    /// accepted on the wire and cannot grant authority to invoke JavaScript.
    pub fn dispatch_browser_events(&mut self, payload: Value) -> Result<BridgeBatch, BridgeError> {
        self.with_engine_batch_turn(None, |session| {
            session.dispatch_browser_events_within_turn(payload)
        })
    }

    fn dispatch_browser_events_within_turn(
        &mut self,
        payload: Value,
    ) -> Result<BridgeBatch, BridgeError> {
        self.ensure_engine_execution_healthy()?;
        let batch: BrowserEventBatch = serde_json::from_value(payload)
            .map_err(|error| invalid(format!("invalid browser input: {error}")))?;
        if batch.version != VIEW_PRESENTATION_VERSION || batch.events.len() > 256 {
            return Err(invalid("invalid browser input version or batch budget"));
        }
        if !self.is_browser_view_presented() {
            return Err(stale("browser input awaits presentation"));
        }
        let accepted = self
            .browser_view
            .presented
            .as_ref()
            .expect("presented view");
        if batch.key != accepted.submission.key
            || batch.epoch != accepted.geometry.epoch.to_string()
        {
            return Err(stale("browser input does not match accepted geometry"));
        }
        let receiver_snapshot = accepted.receiver_snapshot.clone();
        if self.browser_view.live.enabled && receiver_snapshot.is_none() {
            return Err(stale(
                "live browser input has no accepted receiver identity",
            ));
        }
        // Validate the entire contact sequence without consuming ownership.
        // A navigation caused by event one must not pre-register event two.
        let mut simulated = self
            .browser_view
            .contacts
            .iter()
            .map(|(id, contact)| (*id, contact.target.clone()))
            .collect::<BTreeMap<_, _>>();
        let mut resolved = Vec::with_capacity(batch.events.len());
        for event in batch.events {
            event.validate_facts()?;
            let (value, scopes) = resolve_browser_event(&accepted.topology, &batch.key, &event)?;
            let target = value["target"]
                .as_str()
                .expect("resolved target")
                .to_owned();
            let mut input = ResolvedBrowserInput {
                event: value,
                starts: vec![],
                updates: vec![],
                ends: vec![],
                time_stamp: event.time_stamp,
                ignored: false,
            };
            if matches!(
                event.event_type.as_str(),
                "touchstart" | "touchmove" | "touchend" | "touchcancel"
            ) {
                let changed = event
                    .changed_touches
                    .as_ref()
                    .filter(|touches| !touches.is_empty())
                    .ok_or_else(|| {
                        invalid("browser touch events require nonempty changedTouches")
                    })?;
                let touches = event
                    .touches
                    .as_ref()
                    .ok_or_else(|| invalid("browser touch events require touches"))?;
                if event.event_type == "touchstart" {
                    let cancel = BrowserEvent {
                        event_type: "touchcancel".into(),
                        target_occurrence_id: target.clone(),
                        detail: Value::Null,
                        time_stamp: event.time_stamp,
                        touches: None,
                        changed_touches: None,
                    };
                    let (cancel_event, _) =
                        resolve_browser_event(&accepted.topology, &batch.key, &cancel)?;
                    for touch in changed {
                        if simulated.insert(touch.identifier, target.clone()).is_some() {
                            return Err(invalid("duplicate active browser contact"));
                        }
                        input.starts.push(BrowserContact {
                            key: batch.key.clone(),
                            target: target.clone(),
                            cancel_event: cancel_event.clone(),
                            scopes: scopes.clone(),
                            latest: touch.clone(),
                            time_stamp: event.time_stamp,
                            receiver_snapshot: receiver_snapshot.clone(),
                        });
                    }
                    if simulated.len() > 1024 {
                        return Err(invalid("active browser contact budget exceeded"));
                    }
                } else {
                    let known = changed
                        .iter()
                        .filter(|touch| simulated.contains_key(&touch.identifier))
                        .count();
                    if known == 0 {
                        input.ignored = true;
                    } else if known != changed.len() {
                        return Err(invalid("mixed known and retired browser contacts"));
                    } else {
                        for touch in changed {
                            if simulated.get(&touch.identifier) != Some(&target) {
                                return Err(invalid(
                                    "browser contact cannot change its captured target",
                                ));
                            }
                            if matches!(event.event_type.as_str(), "touchend" | "touchcancel") {
                                simulated.remove(&touch.identifier);
                                input.ends.push(touch.identifier);
                            }
                        }
                    }
                }
                if !input.ignored {
                    let observed = touches
                        .iter()
                        .map(|touch| touch.identifier)
                        .collect::<BTreeSet<_>>();
                    if observed != simulated.keys().copied().collect() {
                        return Err(invalid(
                            "browser touches do not match active contact ownership",
                        ));
                    }
                    input.updates.extend(touches.iter().cloned());
                    input.updates.extend(changed.iter().cloned());
                }
            }
            resolved.push(input);
        }
        if self.engine_provider_available() {
            self.sync_engine_storage()?;
        }
        let mut messages = Vec::new();
        let mut consumed = 0usize;
        for input in &resolved {
            if let Err(error) = self.ensure_engine_execution_healthy() {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                break;
            }
            if !self.browser_key_is_current(&batch.key) {
                messages.push(self.error_envelope(
                    &stale("browser event batch page changed during dispatch"),
                    String::new(),
                    op::ERROR,
                ));
                break;
            }
            if input.ignored {
                continue;
            }
            for contact in &input.starts {
                self.browser_view
                    .contacts
                    .insert(contact.latest.identifier, contact.clone());
            }
            for touch in &input.updates {
                if let Some(contact) = self.browser_view.contacts.get_mut(&touch.identifier) {
                    contact.latest = touch.clone();
                    contact.time_stamp = input.time_stamp;
                }
            }
            // Terminal callbacks may navigate, hide or rebuild. Remove their
            // leases first so those paths never synthesize a second terminal.
            for id in &input.ends {
                self.browser_view.contacts.remove(id);
            }
            let event = &input.event;
            let pending_checkbox = if event.get("type").and_then(Value::as_str) == Some("tap") {
                event
                    .get("target")
                    .and_then(Value::as_str)
                    .and_then(|target| self.preview_browser_checkbox(target))
            } else {
                None
            };
            let callback_result: Result<(), BridgeError> = {
                #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
                {
                    if event["dispatches"]
                        .as_array()
                        .is_some_and(|items| !items.is_empty())
                        && self.engine_provider_available()
                    {
                        if let Some(expected) = &receiver_snapshot {
                            self.invoke_browser_receiver_event(
                                batch.key.page_id,
                                expected,
                                event,
                                EventHandlerErrorPolicy::Report,
                            )
                            .map(|_| ())
                        } else {
                            self.invoke_page_event(
                                self.event_page_registration_index(&Value::Null),
                                event.clone(),
                            )
                            .map(|_| ())
                        }
                    } else {
                        Ok(())
                    }
                }
                #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
                {
                    let _ = event;
                    Ok(())
                }
            };
            consumed += 1;
            let failed = callback_result.is_err();
            if let Err(error) = callback_result {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
            if let Err(error) = self.ensure_engine_execution_healthy() {
                if !failed {
                    messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                }
                break;
            }
            // Navigation and mutations are queued JS effects. Apply them now,
            // before checking whether the next event still owns this page.
            // Writes before a thrown callback remain authoritative as well.
            if let Err(error) = self.append_engine_effects(&mut messages) {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                break;
            }
            if failed || messages.iter().any(effect_continuation_stopped) {
                break;
            }
            if let Some(target) = event.get("shareTarget") {
                if let Err(error) = self.share_browser_button(
                    &batch.key,
                    receiver_snapshot.as_deref(),
                    target,
                    &mut messages,
                ) {
                    messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                    break;
                }
            }
            if let Some(change) = pending_checkbox {
                if let Err(error) = self.emit_browser_checkbox_change(
                    &batch.key,
                    &receiver_snapshot,
                    change,
                    input.time_stamp,
                    &mut messages,
                ) {
                    messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                    break;
                }
            }
        }
        self.append_browser_retirement_messages(&mut messages);
        self.view.record_event_batch(consumed);
        messages.insert(
            0,
            BridgeEnvelope::event(
                self.config.session_id.clone(),
                "view.events.consumed",
                json!({"key":batch.key,"events":consumed,"dropped":resolved.len()-consumed}),
            ),
        );
        Ok(BridgeBatch::new(messages))
    }

    /// All host transports use this through `dispatch_result`, which supplies
    /// protocol/session/deadline/cancellation validation, storage sync and the
    /// failure-path effect drain shared by the existing AppService bridge.
    pub(super) fn handle_browser_operation(
        &mut self,
        request: &BridgeEnvelope,
    ) -> Result<Vec<BridgeEnvelope>, BridgeError> {
        self.ensure_initialized()?;
        if live::is_live_operation(&request.op) {
            return self.handle_browser_live_operation(request);
        }
        if animation::is_animation_operation(&request.op) {
            let mut messages = self.handle_browser_animation_operation(request)?;
            if request.op == op::VIEW_SAMPLE_PRESENTED {
                self.append_browser_observations(&mut messages);
            }
            return Ok(messages);
        }
        let mut messages = vec![];
        let result = match request.op.as_str() {
            op::VIEW_PREPARE => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase", deny_unknown_fields)]
                struct Prepare {
                    version: String,
                    surface_generation: String,
                    render: Value,
                }
                let payload: Prepare = serde_json::from_value(request.payload.clone())
                    .map_err(|error| invalid(error.to_string()))?;
                if payload.version != VIEW_PRESENTATION_VERSION {
                    return Err(BridgeError::protocol(
                        "unsupported browser presentation version",
                    ));
                }
                let generation: u64 = payload.surface_generation.parse().map_err(|_| {
                    invalid("surfaceGeneration must be a canonical u64 decimal string")
                })?;
                if generation.to_string() != payload.surface_generation {
                    return Err(invalid("surfaceGeneration must be canonical"));
                }
                let submission = self.prepare_browser_view(&payload.render, generation)?;
                // The candidate already owns the root-data clone-boundary
                // snapshot. Never replace it with state sampled after effects
                // or ACK; component hooks can have advanced template input.
                let consumed_input = self.browser_page_input(&submission.key).map(|input| {
                    json!({
                        "pageId": input.page_id.0.to_string(),
                        "routePath": input.route_path,
                        "templateRevision": input.template_revision.to_string(),
                        // Use the same f32-to-f64 boundary as submission's
                        // viewport, preserving exact fractional dimensions.
                        "viewport": {
                            "x": f64::from(input.viewport.x),
                            "y": f64::from(input.viewport.y),
                            "width": f64::from(input.viewport.width),
                            "height": f64::from(input.viewport.height),
                        },
                    })
                });
                let mut scheduling = json!({
                    "version": VIEW_PRESENTATION_VERSION,
                    "key": submission.key,
                    "consumedInput": consumed_input,
                });
                if let Some(consumed) = self
                    .browser_view
                    .pending
                    .as_ref()
                    .and_then(|pending| pending.animations.as_ref())
                    .and_then(|animations| animations.playback.consumed_sample)
                {
                    scheduling["consumedSample"] = json!(consumed);
                }
                let completion = self
                    .ensure_engine_execution_healthy()
                    .and_then(|()| self.append_engine_effects(&mut messages))
                    .and_then(|()| {
                        if messages.iter().any(effect_continuation_stopped) {
                            self.invalidate_browser_candidate();
                            return Err(BridgeError::new(
                                BridgeErrorCode::Timeout,
                                "View preparation effects did not reach quiescence",
                            ));
                        }
                        self.browser_key_is_current(&submission.key)
                            .then_some(())
                            .ok_or_else(|| stale("page changed during View preparation"))
                    });
                if let Err(error) = completion {
                    // Side effects already consumed by this turn must remain
                    // observable even when they retire its prepared document.
                    messages.insert(
                        0,
                        self.error_envelope(&error, request.request_id.clone(), &request.op),
                    );
                    return Ok(messages);
                }
                json!({"ok":true,"submission":submission,"scheduling":scheduling})
            }
            op::VIEW_PREPARE_COMMIT => {
                let geometry = serde_json::from_value(request.payload.clone())
                    .map_err(|error| invalid(format!("invalid browser geometry: {error}")))?;
                json!({"ok":true,"permit":self.prepare_browser_commit(geometry)?})
            }
            op::VIEW_PRESENTED => {
                let permit = serde_json::from_value(request.payload.clone())
                    .map_err(|error| invalid(format!("invalid browser permit: {error}")))?;
                messages.extend(self.acknowledge_browser_presentation(&permit)?.messages);
                let mut result = json!({"ok":true,"key":permit.key,"inputEnabled":self.is_browser_view_presented()});
                if let Some(lifetime) = self.input_lifetime_revision {
                    result["inputLifetimeRevision"] = json!(lifetime.to_string());
                }
                result
            }
            op::VIEW_ABORT => {
                let key = serde_json::from_value(request.payload.clone())
                    .map_err(|error| invalid(format!("invalid browser abort key: {error}")))?;
                self.settle_browser_view(&key)?
            }
            op::VIEW_GEOMETRY => {
                let geometry = serde_json::from_value(request.payload.clone())
                    .map_err(|error| invalid(format!("invalid browser geometry: {error}")))?;
                self.update_browser_geometry(geometry)?;
                if self.observer_observation_pending {
                    self.append_browser_observations(&mut messages);
                }
                json!({"ok":true})
            }
            op::VIEW_EVENTS => {
                messages.extend(
                    self.dispatch_browser_events(request.payload.clone())?
                        .messages,
                );
                json!({"ok":true})
            }
            _ => return Err(invalid("unknown browser presentation operation")),
        };
        messages.insert(0, self.response(request, result));
        Ok(messages)
    }
}

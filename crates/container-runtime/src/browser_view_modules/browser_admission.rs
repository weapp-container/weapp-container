impl Session {
    pub(super) fn resolve_browser_host_component(
        &self,
        node_id: &str,
        event: &str,
    ) -> Result<host_services::NativeComponentTarget, BridgeError> {
        if !self.is_browser_view_presented() {
            return Err(stale("native component awaits browser presentation"));
        }
        let accepted = self
            .browser_view
            .presented
            .as_ref()
            .expect("presented browser component");
        let node = accepted
            .topology
            .node(node_id)
            .ok_or_else(|| invalid("unknown native component occurrence"))?;
        let tag = node
            .tag
            .clone()
            .ok_or_else(|| invalid("native component must be an element occurrence"))?;
        let mut attributes = node.attrs.clone();
        for name in node.typed_attrs.keys() {
            if let Some(value) = crate::view_topology::scalar_attribute(
                node_id,
                &node.attrs,
                &node.typed_attrs,
                name,
            )
            .map_err(|error| invalid(error.to_string()))?
            {
                attributes.insert(name.clone(), value);
            }
        }
        let input = BrowserEvent {
            event_type: event.into(),
            target_occurrence_id: node_id.into(),
            detail: Value::Null,
            time_stamp: None,
            touches: None,
            changed_touches: None,
        };
        let (event, _) =
            resolve_browser_event(&accepted.topology, &accepted.submission.key, &input)?;
        Ok(host_services::NativeComponentTarget {
            page_id: accepted.submission.key.page_id,
            node_id: node_id.into(),
            tag,
            attributes,
            route: host_services::NativeComponentRoute::Browser {
                key: accepted.submission.key.clone(),
                receiver: accepted
                    .receiver_snapshot
                    .as_ref()
                    .map(|value| value.as_ref().clone()),
                event,
            },
        })
    }

    pub(super) fn deliver_browser_host_component(
        &mut self,
        key: &PresentationKey,
        receiver: Option<&Value>,
        event: Value,
    ) -> Result<(), BridgeError> {
        if !self.is_browser_view_presented()
            || !self.browser_key_is_current(key)
            || self
                .browser_view
                .presented
                .as_ref()
                .is_none_or(|accepted| &accepted.submission.key != key)
        {
            return Ok(());
        }
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        if self.engine_provider_available()
            && event["dispatches"]
                .as_array()
                .is_some_and(|dispatches| !dispatches.is_empty())
        {
            if let Some(receiver) = receiver {
                self.invoke_browser_receiver_event(
                    key.page_id,
                    receiver,
                    &event,
                    EventHandlerErrorPolicy::Report,
                )?;
            } else {
                self.invoke_page_event(self.event_page_registration_index(&event), event)?;
            }
        }
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        let _ = (receiver, event);
        self.view.record_event_batch(1);
        Ok(())
    }

    /// A listener task's microtasks can directly retire an instance as well.
    /// Verify with the private, checkpoint-free native capture before keeping
    /// the old document eligible for more input or a future editing grant.
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn verify_browser_event_receivers(
        &mut self,
        page_id: u64,
        expected: &Value,
    ) -> Result<(), BridgeError> {
        let scopes = expected
            .get("scopes")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("accepted native receiver snapshot omitted scopes"))?
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        let verified = match self.live_receiver_snapshot(page_id, &scopes) {
            Ok(actual) if actual == *expected => Ok(()),
            Ok(_) => Err(stale("browser receiver changed during the event task")),
            Err(error) => Err(error),
        };
        if verified.is_err() {
            self.invalidate_browser_presentation();
        }
        verified
    }

    /// Retain the last image/resources for diagnostics, but revoke every
    /// outstanding authorization before changing page, manifest or layout.
    /// A cached page returning with the same PageId cannot revive an old key.
    pub(super) fn invalidate_browser_presentation(&mut self) {
        self.retire_browser_input_lifetime();
        self.invalidate_browser_candidate();
    }

    /// Retire the coordinate lifetime before a developer resize can run old
    /// contact cancellation. Keep those contacts/receiver until its normal
    /// settlement step; only the later candidate invalidation discards them.
    pub(super) fn retire_browser_input_lifetime(&mut self) {
        self.suspend_dev_raster_presentation();
        self.retire_browser_query_waiters("browser input lifetime was retired");
        self.input_lifetime_revision = self
            .input_lifetime_revision
            .and_then(|revision| revision.checked_add(1));
        if self.input_lifetime_revision.is_none() {
            if let Some((_, finals)) = self.browser_live_finals.as_mut() {
                finals.retire();
            }
        }
    }

    /// Revoke coordinate authority before installing a new host environment.
    /// Keep the old contact receiver until cancellation can observe the new
    /// snapshot, but make every previously issued permit unusable immediately.
    pub(super) fn suspend_browser_coordinate_authority(&mut self) {
        self.retire_browser_input_lifetime();
        self.browser_view.retired_through = self.browser_view.sequence;
        self.browser_view.suspended = true;
    }

    /// Pure preparation revokes old presentation authority without starting a
    /// new logical input lifetime. Advancing here would self-invalidate every
    /// ordinary DOM prepare and cause an endless scheduler rebuild loop.
    pub(super) fn invalidate_browser_candidate(&mut self) {
        self.browser_view.development = None;
        self.browser_view.development_abort = None;
        self.retire_browser_queries("browser presentation was retired");
        // These lifecycle/manifest/coordinate boundaries also retire retained
        // external-frame scheduling proof, without discarding diagnostic pixels.
        self.committed_frame_input = None;
        self.pending_native_animations = None;
        self.retained_animation_scene = None;
        self.committed_animation_sample = None;
        self.native_animation_attempt = None;
        // Emergency revocation must not retarget contacts after their graph
        // failed. Normal lifetime boundaries cancel before reaching here.
        if !self.browser_view.contacts.is_empty() {
            let ids = self
                .browser_view
                .contacts
                .keys()
                .copied()
                .collect::<Vec<_>>();
            self.browser_view.contacts.clear();
            let error =
                stale("browser contacts retired after their event receiver became unavailable");
            let diagnostic = self.error_envelope(&error, String::new(), op::ERROR);
            self.browser_view.retirement_messages.push(diagnostic);
            self.browser_view
                .retirement_messages
                .push(BridgeEnvelope::event(
                    self.config.session_id.clone(),
                    "view.contacts.retired",
                    json!({"identifiers":ids,"delivered":false}),
                ));
        }
        self.browser_view.retired_through = self.browser_view.sequence;
        if let Some(pending) = self.browser_view.pending.take() {
            self.browser_view.template_aborted = Some(pending.submission.key);
        }
        animation::retire_pending_sample(self);
        self.browser_view.suspended = true;
    }

    /// Pure hard lifetime token, including boundaries hidden inside one turn.
    /// A new Session starts at zero. Overflow never wraps or revives old keys.
    pub fn input_lifetime_revision(&self) -> Option<u64> {
        self.input_lifetime_revision
    }

    pub(super) fn invalidate_browser_page(&mut self, id: PageId) {
        let current = self
            .app_service
            .pages()
            .current()
            .is_some_and(|page| page.id == id);
        let owns_frame = self
            .committed_frame_input
            .as_ref()
            .is_some_and(|frame| frame.input.page_id == id);
        let owns_browser = self
            .browser_view
            .pending
            .as_ref()
            .is_some_and(|view| view.submission.key.page_id == id.0)
            || self
                .browser_view
                .presented
                .as_ref()
                .is_some_and(|view| view.submission.key.page_id == id.0);
        if current || owns_frame || owns_browser {
            self.invalidate_browser_presentation();
        }
    }
    /// APIs without a batch result retain diagnostics for the next owner
    /// bridge/timer/host observation, rather than silently discarding them.
    pub(super) fn append_browser_retirement_messages(
        &mut self,
        messages: &mut Vec<BridgeEnvelope>,
    ) {
        messages.append(&mut self.browser_view.retirement_messages);
    }

    pub(super) fn queue_browser_retirement_message(&mut self, message: BridgeEnvelope) {
        self.browser_view.retirement_messages.push(message);
    }

    pub(super) fn cancel_browser_contacts_for_page(
        &mut self,
        page: PageId,
        reason: &str,
    ) -> Result<(), BridgeError> {
        let ids = self
            .browser_view
            .contacts
            .iter()
            .filter_map(|(id, contact)| (contact.key.page_id == page.0).then_some(*id))
            .collect::<Vec<_>>();
        self.cancel_browser_contacts(&ids, reason)
    }

    pub(super) fn cancel_browser_contacts_for_scopes(
        &mut self,
        page: PageId,
        scopes: &BTreeSet<String>,
    ) -> Result<(), BridgeError> {
        let ids = self
            .browser_view
            .contacts
            .iter()
            .filter_map(|(id, contact)| {
                (contact.key.page_id == page.0 && !contact.scopes.is_disjoint(scopes))
                    .then_some(*id)
            })
            .collect::<Vec<_>>();
        self.cancel_browser_contacts(&ids, "component-disposed")
    }

    pub(super) fn cancel_all_browser_contacts(&mut self, reason: &str) -> Result<(), BridgeError> {
        self.cancel_all_browser_contacts_with_error_policy(reason, EventHandlerErrorPolicy::Report)
    }

    fn cancel_all_browser_contacts_with_error_policy(
        &mut self,
        reason: &str,
        error_policy: EventHandlerErrorPolicy,
    ) -> Result<(), BridgeError> {
        let ids = self
            .browser_view
            .contacts
            .keys()
            .copied()
            .collect::<Vec<_>>();
        self.cancel_browser_contacts_with_error_policy(&ids, reason, error_policy)
    }

    fn cancel_browser_contacts(&mut self, ids: &[i64], reason: &str) -> Result<(), BridgeError> {
        self.cancel_browser_contacts_with_error_policy(ids, reason, EventHandlerErrorPolicy::Report)
    }

    fn cancel_browser_contacts_with_error_policy(
        &mut self,
        ids: &[i64],
        reason: &str,
        error_policy: EventHandlerErrorPolicy,
    ) -> Result<(), BridgeError> {
        #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
        let _ = error_policy;
        // Consume every matching lease before arbitrary JS. Repeated hide,
        // queued navigation and late native terminal events cannot replay it.
        let contacts = ids
            .iter()
            .filter_map(|id| self.browser_view.contacts.remove(id))
            .collect::<Vec<_>>();
        let mut failure = None;
        for contact in contacts {
            let result = (|| {
                // A previous terminal handler can poison the realm. Leases
                // were consumed above; remaining contacts get diagnostics,
                // never another callback in the interrupted engine.
                self.ensure_engine_execution_healthy()?;
                // Native-held contacts may need their terminal cancellation
                // after coordinate permits are revoked. This does not grant
                // pointer input or permit ACKs: only the consumed private lease
                // and its still-current page/receiver can reach this path.
                if !self.browser_key_has_current_owner(&contact.key) {
                    return Err(stale(
                        "browser contact receiver was retired before cancellation",
                    ));
                }
                let mut event = contact.cancel_event;
                event["detail"] = json!({"reason":reason});
                for dispatch in event["dispatches"].as_array_mut().into_iter().flatten() {
                    dispatch["detail"] = json!({"reason":reason});
                }
                event["touches"] = json!(self
                    .browser_view
                    .contacts
                    .values()
                    .filter(|remaining| remaining.key == contact.key)
                    .map(|remaining| &remaining.latest)
                    .collect::<Vec<_>>());
                event["changedTouches"] = json!([contact.latest]);
                if let Some(time_stamp) = contact.time_stamp {
                    event["timeStamp"] = json!(time_stamp);
                }
                #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
                if self.engine_provider_available()
                    && event["dispatches"]
                        .as_array()
                        .is_some_and(|list| !list.is_empty())
                {
                    let page = self
                        .app_service
                        .pages()
                        .current()
                        .expect("validated browser contact page");
                    let index = self.page_registration_index_for_id(&page.path, page.id);
                    if let Some(expected) = &contact.receiver_snapshot {
                        self.invoke_browser_receiver_event(
                            contact.key.page_id,
                            expected,
                            &event,
                            error_policy,
                        )?;
                    } else {
                        self.invoke_page_event_with_error_policy(index, event, error_policy)?;
                    }
                }
                self.ensure_engine_execution_healthy()?;
                self.view.record_event_batch(1);
                Ok(())
            })();
            self.browser_view.retirement_messages.push(BridgeEnvelope::event(
                self.config.session_id.clone(), "view.contacts.retired",
                json!({"key":contact.key,"identifiers":[contact.latest.identifier],"reason":reason,"delivered":result.is_ok()}),
            ));
            if let Err(error) = result {
                let diagnostic = self.error_envelope(&error, String::new(), op::ERROR);
                self.browser_view.retirement_messages.push(diagnostic);
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    /// Settle cancellation writes before lending mutable state or building a
    /// replacement. The consumed trace survives callback/continuation failure.
    pub(super) fn settle_browser_contact_retirement(
        &mut self,
        reason: &str,
    ) -> Result<(), BridgeError> {
        self.ensure_view_execution_healthy()?;
        self.ensure_engine_execution_healthy()?;
        if self.browser_view.contacts.is_empty() {
            return Ok(());
        }
        let cancelled = self.cancel_all_browser_contacts(reason);
        let mut messages = Vec::new();
        let effects = self
            .ensure_engine_execution_healthy()
            .and_then(|()| self.append_engine_effects(&mut messages));
        let stopped = messages.iter().any(effect_continuation_stopped);
        if let Err(error) = &effects {
            messages.push(self.error_envelope(error, String::new(), op::ERROR));
        }
        self.browser_view.retirement_messages.extend(messages);
        cancelled.and(effects)?;
        if stopped {
            return Err(BridgeError::new(
                BridgeErrorCode::Timeout,
                "browser contact retirement did not reach quiescence",
            ));
        }
        Ok(())
    }

    pub(super) fn retire_browser_contacts_before_host_mutation(&mut self, reason: &str) {
        // This API cannot return a callback error. Preserve it as a structured
        // owner diagnostic and settle writes before the host can replace state.
        if let Err(error) = self.settle_browser_contact_retirement(reason) {
            let diagnostic = self.error_envelope(&error, String::new(), op::ERROR);
            self.browser_view.retirement_messages.push(diagnostic);
        }
        self.invalidate_browser_presentation();
    }

    /// Retire a browser surface lease on the runtime owner thread. Contact
    /// cancellation can execute application code, so storage synchronization,
    /// effect draining and diagnostics belong to this boundary rather than an
    /// unrestricted mutable AppService borrow in a host adapter.
    pub fn retire_browser_preview(&mut self, reason: &str) -> Result<BridgeBatch, BridgeError> {
        // Revocation remains available after interruption, but synchronization
        // and terminal callbacks do not. Keep the trusted fault diagnostic.
        if let Err(error) = self
            .ensure_engine_execution_healthy()
            .and_then(|()| self.ensure_view_execution_healthy())
        {
            if self.view_execution_is_faulted() {
                self.retire_faulted_view_authority();
            } else {
                self.invalidate_browser_presentation();
            }
            let mut messages = vec![self.error_envelope(&error, String::new(), op::ERROR)];
            self.append_browser_retirement_messages(&mut messages);
            return Ok(BridgeBatch::new(messages));
        }
        self.with_engine_batch_turn(None, |session| {
            session.retire_browser_preview_within_turn(reason)
        })
    }

    /// Explicit developer owner-lane retirement across DOM and software/GPU
    /// input. The old browser-only API keeps its historical behavior. Pixels,
    /// page state, offsets and timers remain; no owner or new Session is made.
    /// A callback or outer completion failure is an Err, never a successful
    /// owner-retirement receipt. Already consumed effects stay in diagnostics.
    /// Legacy Raster keeps its historical automatic presentation policy;
    /// exact owner receipts require enable_dev_raster_presentation before init.
    pub fn retire_dev_preview(&mut self, reason: &str) -> Result<BridgeBatch, BridgeError> {
        self.retire_page_presenter(reason)
    }

    /// Retire one page presenter's DOM and Skia input on the runtime owner.
    /// The Session, page stack, storage and business timers remain alive.
    /// Contact cancellation may execute JS; callers must recheck the page and
    /// hard input lifetime after this complete turn before accepting a new
    /// presenter. Failure preserves committed effects in retirement diagnostics.
    /// This operation does not enable a development presentation policy.
    pub fn retire_page_presenter(&mut self, reason: &str) -> Result<BridgeBatch, BridgeError> {
        self.suspend_host_components();
        if self.view_execution_is_faulted() {
            self.retire_faulted_view_authority();
            let mut messages = Vec::new();
            self.append_browser_retirement_messages(&mut messages);
            return Ok(BridgeBatch::new(messages));
        }
        let retained_layout = self.current_skia_frame_authority().cloned();
        self.retire_browser_input_lifetime();
        // Retiring a presenter changes its input owner, not its coordinate
        // system. Carry only previously valid layout into the new lifetime;
        // presentation stays revoked until the next owner's exact ACK.
        self.carry_retained_skia_frame_authority(retained_layout);
        self.presented_revision = None;
        self.pending_presentation = None;
        self.observer_frame_valid = false;
        self.observer_observation_pending = false;
        let mut messages = Vec::new();
        let completion = self.with_engine_host_turn(None, |session| {
            if session.initialized && session.engine_provider_available() {
                session.sync_engine_storage()?;
            }
            // Consume every software contact and its scroll capture BEFORE
            // arbitrary JS can throw, navigate or schedule another turn.
            let ids = session.touch_contacts.keys().copied().collect::<Vec<_>>();
            let software = session.cancel_touch_ids_with_error_policy(
                &ids,
                reason,
                EventHandlerErrorPolicy::Propagate,
            );
            let browser = session.ensure_engine_execution_healthy().and_then(|()| {
                session.cancel_all_browser_contacts_with_error_policy(
                    reason,
                    EventHandlerErrorPolicy::Propagate,
                )
            });
            let effects = session
                .ensure_engine_execution_healthy()
                .and_then(|()| session.append_engine_effects(&mut messages));
            let stopped = messages.iter().any(effect_continuation_stopped);
            software.and(browser).and(effects)?;
            if stopped {
                return Err(BridgeError::new(
                    BridgeErrorCode::Timeout,
                    "developer preview retirement did not reach quiescence",
                ));
            }
            Ok(())
        });
        // Also run after a sticky engine fault/storage/outer-turn failure.
        // This pure cleanup cannot enter a faulted realm or retarget a contact.
        self.touch_contacts.clear();
        self.ended_touch_contacts.clear();
        self.scrolling.retire_touch_positions();
        self.invalidate_browser_candidate();
        // Hooks may have navigated/repainted. Revoke their obsolete owner proof
        // after effects settle as well; only a future accepted presentation can
        // restore authority for the next owner.
        self.suspend_dev_raster_presentation();
        self.committed_frame_input = None;
        self.presented_revision = None;
        self.pending_presentation = None;
        self.observer_frame_valid = false;
        self.observer_observation_pending = false;
        if let Err(error) = &completion {
            messages.push(self.error_envelope(error, String::new(), op::ERROR));
        }
        self.browser_view.retirement_messages.extend(messages);
        completion?;
        let mut messages = Vec::new();
        self.append_browser_retirement_messages(&mut messages);
        Ok(BridgeBatch::new(messages))
    }

    fn retire_browser_preview_within_turn(
        &mut self,
        reason: &str,
    ) -> Result<BridgeBatch, BridgeError> {
        let mut messages = Vec::new();
        if self.initialized && self.engine_provider_available() {
            if let Err(error) = self.sync_engine_storage() {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
                self.invalidate_browser_presentation();
                self.append_browser_retirement_messages(&mut messages);
                return Ok(BridgeBatch::new(messages));
            }
        }
        self.retire_browser_contacts_before_host_mutation(reason);
        self.append_browser_retirement_messages(&mut messages);
        Ok(BridgeBatch::new(messages))
    }

    /// Stage an isolated presentation-only development pack without changing
    /// accepted metadata, component owners or browser input. The exact staged
    /// declaration/resource generation publishes only at its browser ACK.
    /// Host CSS, decoding and adapter failures can abort back to the accepted
    /// document when its owner, surface and input lifetime remain valid.
    pub fn replace_browser_dev_presentation(
        &mut self,
        candidate: &mut Session,
        payload: &Value,
    ) -> Result<BridgeBatch, BridgeError> {
        // Distribution admission precedes the engine turn and any candidate
        // graph refresh; rejection cannot consume live or candidate work.
        self.ensure_dev_presentation_allowed()?;
        let result = self.with_engine_batch_turn(None, |session| {
            session.replace_browser_dev_presentation_within_turn(candidate, payload)
        });
        self.retire_faulted_view_authority();
        result
    }

    fn replace_browser_dev_presentation_within_turn(
        &mut self,
        candidate: &mut Session,
        payload: &Value,
    ) -> Result<BridgeBatch, BridgeError> {
        self.ensure_engine_execution_healthy()?;
        self.ensure_view_execution_healthy()?;
        if !self.config.browser_view_enabled || !self.browser_route_active() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "browser development replacement requires an active browser profile",
            ));
        }
        if !self
            .manifest
            .can_replace_presentation_with(&candidate.manifest)
            || self.config.engine != candidate.config.engine
            || self.config.renderer_override != candidate.config.renderer_override
        {
            return Err(invalid(
                "browser development replacement changes execution or configuration; restart the session",
            ));
        }
        // Pending completed component writes have immutable receipts. Refresh
        // only the candidate graph so rejected preflight cannot publish them.
        candidate.component_pages.clear();
        self.prepare_dev_component_snapshots(candidate)?;
        self.stage_dev_browser_presentation(candidate, payload)?;
        let mut messages = Vec::new();
        self.append_browser_retirement_messages(&mut messages);
        Ok(BridgeBatch::new(messages))
    }

    pub(super) fn browser_route_active(&self) -> bool {
        let profile = self
            .app_service
            .pages()
            .current()
            .map(|page| self.renderer_profile_for_route(&page.path))
            .or(self.config.renderer_override)
            .unwrap_or_else(|| {
                self.manifest
                    .rendering
                    .as_ref()
                    .map(|rendering| rendering.default)
                    .unwrap_or_default()
            });
        profile == RendererProfile::WebView
    }

    pub(super) fn browser_api_unavailable(&self, name: &str) -> bool {
        // Media queries use trusted host logical dimensions before any frame
        // exists. Geometry APIs still require browser query/observer/command
        // adapters; a previous Skia page cannot supply their DOM geometry.
        self.browser_route_active()
            && ((is_selector_query_api(name) && !self.browser_queries_enabled())
                || (name == "wx.createIntersectionObserver"
                    && !(self.browser_intersection_configured() && self.browser_queries_enabled()))
                || (name == "wx.pageScrollTo" && !self.preview_browser_api(name)))
    }

    pub fn is_browser_view_presented(&self) -> bool {
        !self.engine_execution_is_faulted()
            && !self.view_execution_is_faulted()
            && !self.browser_view.suspended
            && self.browser_view.pending.is_none()
            && self.browser_view.sample_pending.is_none()
            && self
                .browser_view
                .presented
                .as_ref()
                .is_some_and(|accepted| self.browser_key_is_current(&accepted.submission.key))
    }

    /// A suspended presentation is only an old picture, not a draw target.
    pub(super) fn presented_browser_key(&self) -> Option<&PresentationKey> {
        if !self.is_browser_view_presented() {
            return None;
        }
        self.browser_view
            .presented
            .as_ref()
            .map(|view| &view.submission.key)
    }

    pub(super) fn browser_query_snapshot(
        &self,
    ) -> Result<(&BrowserViewSubmission, &ViewTopology, &BrowserGeometryBatch), BridgeError> {
        if !self.is_browser_view_presented() {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "DOM query awaits a currently presented document",
            ));
        }
        let presented = self
            .browser_view
            .presented
            .as_ref()
            .expect("presented document checked");
        Ok((
            &presented.submission,
            &presented.topology,
            &presented.geometry,
        ))
    }

    /// Transport caches retain a prepared document until this owner retires
    /// or accepts it. A newer render request alone does not revoke a permit.
    pub fn is_browser_view_pending(&self, key: &PresentationKey) -> bool {
        self.browser_key_is_current(key)
            && self
                .browser_view
                .pending
                .as_ref()
                .is_some_and(|pending| &pending.submission.key == key)
    }

    /// Read input provenance for this exact live candidate/presentation.
    /// A newer data revision does not rewrite what an older document consumed.
    /// Callers must still use the normal permit/ACK path to authorize input;
    /// this snapshot alone does not prove a frame has been presented.
    pub fn browser_page_input(&self, key: &PresentationKey) -> Option<&BrowserPageInput> {
        if !self.browser_key_is_current(key) {
            return None;
        }
        if let Some(candidate) = self.browser_view.pending.as_ref() {
            return (&candidate.submission.key == key)
                .then_some(candidate.page_input.as_ref())
                .flatten();
        }
        if let Some(input) = animation::sample_page_input(self, key) {
            return Some(input);
        }
        self.browser_view
            .presented
            .as_ref()
            .filter(|presented| !self.browser_view.suspended && &presented.submission.key == key)
            .and_then(|presented| presented.page_input.as_ref())
    }

    fn browser_key_is_current(&self, key: &PresentationKey) -> bool {
        self.browser_key_has_current_owner(key)
            && key.presentation_revision > self.browser_view.retired_through
    }

    fn browser_key_has_current_owner(&self, key: &PresentationKey) -> bool {
        !self.engine_execution_is_faulted()
            && !self.view_execution_is_faulted()
            && !self.navigation_blocks_presentation()
            && self.config.browser_view_enabled
            && self.browser_route_active()
            && self.app_service.lifecycle().state() == container_core::LifecycleState::Active
            && key.session_id == self.config.session_id
            && key.profile == RendererProfile::WebView
            && key.surface_generation == self.browser_view.generation
            && self
                .app_service
                .pages()
                .current()
                .is_some_and(|page| page.id.0 == key.page_id)
    }

    /// Evaluate the actual AppService/View document without WXSS cascade,
    /// image decoding, Taffy, Skia page commit, rasterization or pixel readback.
    /// Component preparation may run hooks; a failed candidate therefore
    /// preserves an old *image*, never promises rollback of JavaScript state.
    pub fn prepare_browser_view(
        &mut self,
        payload: &Value,
        surface_generation: u64,
    ) -> Result<BrowserViewSubmission, BridgeError> {
        if self.browser_view.live.enabled {
            return Err(BridgeError::protocol(
                "live document session requires explicitly negotiated v2 operations",
            ));
        }
        let result = self.with_engine_host_turn(None, |session| {
            session.prepare_browser_view_within_turn(payload, surface_generation)
        });
        self.retire_faulted_view_authority();
        result
    }
}

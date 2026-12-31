impl Session {
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn observer_effect_result(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
    ) -> Result<Value, BridgeError> {
        let deadline = payload
            .get("deadlineNs")
            .or_else(|| payload.get("deadline_ns"))
            .map(|value| {
                value.as_u64().ok_or_else(|| {
                    BridgeError::invalid("observer deadlineNs must be an unsigned integer")
                })
            })
            .transpose()?;
        let token = payload
            .get("cancelToken")
            .or_else(|| payload.get("cancel_token"))
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| BridgeError::invalid("observer cancelToken must be a string"))
            })
            .transpose()?;
        // Session media ownership is admitted only by the retained snapshot.
        // Writable diagnostic effects cannot register, revoke or replace it.
        if name == "wx.createMediaQueryObserver" || name == "wx.createIntersectionObserver" {
            return Err(BridgeError::invalid(
                "observer registration requires native owner state",
            ));
        }
        self.observer_api_result(name, payload, deadline, token)
    }

    pub(super) fn observer_api_result(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        deadline_ns: Option<u64>,
        cancel_token: Option<&str>,
    ) -> Result<Value, BridgeError> {
        if self.effective_capability(name) == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                format!("{name} is unsupported on this session"),
            ));
        }
        if deadline_ns.is_some_and(deadline_expired) {
            return Err(BridgeError::new(
                BridgeErrorCode::Timeout,
                "observer request deadline has expired",
            ));
        }
        if cancel_token.is_some_and(|token| self.is_cancelled(token)) {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "observer request was cancelled",
            ));
        }
        let id = required_string(payload, "observerId")?;
        if id.starts_with("media:") || id.starts_with("intersection:") {
            return Err(BridgeError::invalid("native observer identity is reserved"));
        }
        let action = required_string(payload, "action")?;
        if action == "disconnect" {
            self.observers
                .borrow_mut()
                .subscriptions
                .retain(|key, subscription| key.0 != id || subscription.api != name);
            return Ok(json!({"errMsg":format!("{name}.disconnect:ok"),"observerId":id}));
        }
        if action != "observe" {
            return Err(BridgeError::invalid(format!(
                "unsupported observer action {action}"
            )));
        }
        let subscription_id = required_string(payload, "subscriptionId")?;
        let page = if let Some(value) = payload.get("pageId") {
            let id = value
                .as_u64()
                .or_else(|| value.as_str().and_then(|value| value.parse::<u64>().ok()))
                .filter(|id| *id > 0)
                .map(PageId)
                .ok_or_else(|| BridgeError::invalid("observer pageId must identify a live page"))?;
            if self.app_service.pages().get(id).is_none()
                && !self.cached_tabs.values().any(|page| page.id == id)
            {
                return Err(BridgeError::invalid("observer page has been unloaded"));
            }
            Some(id)
        } else {
            self.app_service.pages().current().map(|page| page.id)
        };
        let options = payload
            .get("options")
            .map(object_payload)
            .transpose()?
            .cloned()
            .unwrap_or_default();
        let scope = payload
            .get("scopeId")
            .or_else(|| options.get("scopeId"))
            .map(|value| {
                value
                    .as_str()
                    .filter(|value| !value.trim().is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        BridgeError::invalid("observer scopeId must be a non-empty string")
                    })
            })
            .transpose()?;
        if let Some(scope) = &scope {
            if !self.observer_scope_is_live(page, scope) {
                return Err(BridgeError::invalid(
                    "observer component scope has been detached",
                ));
            }
        }
        let kind = if name == "wx.createIntersectionObserver" {
            Observation::Intersection(Intersection::parse(payload, &options)?)
        } else {
            Observation::Media(MediaQuery::parse(object_payload(
                payload
                    .get("descriptor")
                    .ok_or_else(|| BridgeError::invalid("media observer requires descriptor"))?,
            )?)?)
        };
        let key = (id.to_owned(), subscription_id.to_owned());
        let mut registry = self.observers.borrow_mut();
        if registry.subscriptions.iter().any(|(key, subscription)| {
            key.0 == id
                && (subscription.api != name
                    || subscription.page != page
                    || subscription.scope != scope)
        }) {
            return Err(BridgeError::invalid(
                "observer identity cannot change API or owner",
            ));
        }
        if registry.subscriptions.contains_key(&key) {
            return Err(BridgeError::invalid("observer subscription already exists"));
        }
        registry.subscriptions.insert(
            key,
            Subscription {
                api: name.into(),
                page,
                scope,
                kind,
                media_identity: None,
                intersection_identity: None,
                state: ObservationState::default(),
            },
        );
        self.observer_observation_pending = true;
        Ok(
            json!({"errMsg":format!("{name}:ok"),"observerId":id,"subscriptionId":subscription_id,"registered":true}),
        )
    }

    fn observer_scope_is_live(&self, page: Option<PageId>, scope: &str) -> bool {
        // The component planner also calls this boundary during attached hooks,
        // before the next frame exists. Concrete occurrence ownership is the
        // source of truth; the last frame alone can contain detached nodes.
        page.and_then(|page| self.component_pages.get(&page))
            .is_some_and(|graph| graph.contains_observer_scope(scope))
    }

    /// Reconcile a complete private desired state. A failed public event JSON
    /// conversion cannot consume this snapshot; unchanged revisions are cheap.
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn reconcile_media_queries(&mut self) -> Result<(), BridgeError> {
        if !self.engine_provider_available() {
            return Ok(());
        }
        self.ensure_engine_execution_healthy()?;
        #[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
        self.fail_media_test_boundary(MediaTestBoundary::Capture)?;
        let known = self.observers.borrow().media_revision;
        let state: Value = match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    self.quickjs_engine
                        .as_mut()
                        .ok_or_else(|| {
                            BridgeError::new(
                                BridgeErrorCode::Engine,
                                "QuickJS provider unavailable",
                            )
                        })?
                        .capture_media_query_state(known)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })?
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    return Ok(());
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    self.v8_engine
                        .as_mut()
                        .ok_or_else(|| {
                            BridgeError::new(BridgeErrorCode::Engine, "V8 provider unavailable")
                        })?
                        .capture_media_query_state(known)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })?
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    return Ok(());
                }
            }
        };
        let state: MediaDesiredState = serde_json::from_value(state).map_err(|error| {
            BridgeError::invalid(format!("invalid native media state: {error}"))
        })?;
        let revision = media_sequence(&state.revision, true)?;
        if state.unchanged {
            if known != Some(revision) || state.subscriptions.is_some() {
                return Err(BridgeError::invalid("invalid unchanged native media state"));
            }
            return Ok(());
        }
        if known.is_some_and(|known| revision < known) {
            return Err(BridgeError::invalid(
                "native media revision moved backwards",
            ));
        }
        let subscriptions = state
            .subscriptions
            .ok_or_else(|| BridgeError::invalid("native media state requires subscriptions"))?;
        if subscriptions.len() > 4096 {
            return Err(BridgeError::invalid(
                "native media subscription budget exceeded",
            ));
        }
        if !subscriptions.is_empty()
            && self.effective_capability("wx.createMediaQueryObserver")
                == CapabilitySupport::Unsupported
        {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "wx.createMediaQueryObserver is unsupported on this session",
            ));
        }
        let mut desired = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut owners = BTreeMap::new();
        let mut all_live = true;
        for entry in subscriptions {
            let observer_number = entry
                .observer_id
                .strip_prefix("media:")
                .ok_or_else(|| BridgeError::invalid("invalid native media observer identity"))?;
            media_sequence(observer_number, false)?;
            let subscription_number = entry
                .subscription_id
                .strip_prefix("media-subscription:")
                .ok_or_else(|| {
                    BridgeError::invalid("invalid native media subscription identity")
                })?;
            media_sequence(subscription_number, false)?;
            let page = PageId(media_sequence(&entry.page_id, false)?);
            media_sequence(&entry.owner_token, false)?;
            media_sequence(&entry.page_token, false)?;
            if entry
                .scope_id
                .as_ref()
                .is_some_and(|scope| scope.trim().is_empty())
                || (entry.scope_id.is_none() && entry.owner_token != entry.page_token)
                || entry.descriptor.keys().any(|key| {
                    ![
                        "width",
                        "minWidth",
                        "maxWidth",
                        "height",
                        "minHeight",
                        "maxHeight",
                        "orientation",
                    ]
                    .contains(&key.as_str())
                })
            {
                return Err(BridgeError::invalid(
                    "invalid native media owner or descriptor",
                ));
            }
            let identity = (entry.owner_token, entry.page_token);
            let owner = (page, entry.scope_id.clone(), identity.clone());
            if owners
                .get(&entry.observer_id)
                .is_some_and(|previous| previous != &owner)
            {
                return Err(BridgeError::invalid("native media observer owner changed"));
            }
            owners.insert(entry.observer_id.clone(), owner);
            if owners.len() > 1024 {
                return Err(BridgeError::invalid(
                    "native media observer budget exceeded",
                ));
            }
            let query = MediaQuery::parse(&entry.descriptor)?;
            let key = (entry.observer_id, entry.subscription_id);
            if !seen.insert(key.clone()) {
                return Err(BridgeError::invalid("duplicate native media subscription"));
            }
            // During a structural host commit a concrete JS occurrence can
            // precede publication of its host graph. Retry that same revision
            // on the next turn rather than losing a valid attached observer.
            let page_live = self.app_service.pages().get(page).is_some()
                || self
                    .cached_tabs
                    .values()
                    .any(|candidate| candidate.id == page);
            if !page_live
                || entry
                    .scope_id
                    .as_ref()
                    .is_some_and(|scope| !self.observer_scope_is_live(Some(page), scope))
            {
                all_live = false;
                continue;
            }
            desired.insert(
                key,
                Subscription {
                    api: "wx.createMediaQueryObserver".into(),
                    page: Some(page),
                    scope: entry.scope_id,
                    kind: Observation::Media(query),
                    media_identity: Some(identity),
                    intersection_identity: None,
                    state: ObservationState::default(),
                },
            );
        }
        let mut changed = false;
        let mut registry = self.observers.borrow_mut();
        for (key, candidate) in &mut desired {
            if let Some(previous) = registry.subscriptions.get_mut(key) {
                if previous.page == candidate.page
                    && previous.scope == candidate.scope
                    && previous.media_identity == candidate.media_identity
                    && matches!((&previous.kind, &candidate.kind),
                        (Observation::Media(left), Observation::Media(right)) if left == right)
                {
                    candidate.state = std::mem::take(&mut previous.state);
                } else {
                    changed = true;
                }
            } else {
                changed = true;
            }
        }
        registry.subscriptions.retain(|key, previous| {
            let keep = previous.media_identity.is_none();
            if !keep && !desired.contains_key(key) {
                changed = true;
            }
            keep
        });
        registry.subscriptions.extend(desired);
        registry.media_revision = all_live.then_some(revision);
        if changed {
            self.observer_observation_pending = true;
        }
        Ok(())
    }

    /// Capture private desired state without a guest checkpoint. Revocations
    /// are committed before admitting or validating any new geometry request.
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn reconcile_intersection_queries(&mut self) -> Result<(), BridgeError> {
        let supported = self.effective_capability("wx.createIntersectionObserver")
            != CapabilitySupport::Unsupported;
        if !supported {
            let mut registry = self.observers.borrow_mut();
            registry
                .subscriptions
                .retain(|_, entry| entry.intersection_identity.is_none());
            registry.intersection_revision = None;
        }
        if !self.engine_provider_available() {
            return Ok(());
        }
        self.ensure_engine_execution_healthy()?;
        let known = self.observers.borrow().intersection_revision;
        let state = match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    self.quickjs_engine
                        .as_mut()
                        .ok_or_else(|| {
                            BridgeError::new(
                                BridgeErrorCode::Engine,
                                "QuickJS provider unavailable",
                            )
                        })?
                        .capture_intersection_query_state(known)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })?
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    return Ok(());
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    self.v8_engine
                        .as_mut()
                        .ok_or_else(|| {
                            BridgeError::new(BridgeErrorCode::Engine, "V8 provider unavailable")
                        })?
                        .capture_intersection_query_state(known)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })?
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    return Ok(());
                }
            }
        };
        let state: IntersectionDesiredState = serde_json::from_value(state).map_err(|error| {
            BridgeError::invalid(format!("invalid native intersection state: {error}"))
        })?;
        let revision = media_sequence(&state.revision, true)?;
        if state.unchanged {
            if known != Some(revision) || state.subscriptions.is_some() {
                return Err(BridgeError::invalid(
                    "invalid unchanged native intersection state",
                ));
            }
            return Ok(());
        }
        if known.is_some_and(|known| revision < known) {
            return Err(BridgeError::invalid(
                "native intersection revision moved backwards",
            ));
        }
        let entries = state.subscriptions.ok_or_else(|| {
            BridgeError::invalid("native intersection state requires subscriptions")
        })?;
        if entries.len() > 4096 {
            return Err(BridgeError::invalid(
                "native intersection subscription budget exceeded",
            ));
        }
        let mut present = BTreeSet::new();
        for entry in &entries {
            media_sequence(
                entry
                    .observer_id
                    .strip_prefix("intersection:")
                    .ok_or_else(|| {
                        BridgeError::invalid("invalid native intersection observer identity")
                    })?,
                false,
            )?;
            media_sequence(
                entry
                    .subscription_id
                    .strip_prefix("intersection-subscription:")
                    .ok_or_else(|| {
                        BridgeError::invalid("invalid native intersection subscription identity")
                    })?,
                false,
            )?;
            if !present.insert((entry.observer_id.clone(), entry.subscription_id.clone())) {
                return Err(BridgeError::invalid(
                    "duplicate native intersection subscription",
                ));
            }
        }
        // Only a successfully captured complete private snapshot can remove
        // these records. Public effects/tables never select cleanup targets.
        self.observers
            .borrow_mut()
            .subscriptions
            .retain(|key, entry| {
                entry.intersection_identity.is_none() || (supported && present.contains(key))
            });
        if !supported {
            return Ok(());
        }
        let mut desired = BTreeMap::new();
        let mut owners = BTreeMap::new();
        let mut receivers = BTreeMap::new();
        let mut all_live = true;
        for entry in entries {
            let page = PageId(media_sequence(&entry.page_id, false)?);
            media_sequence(&entry.owner_token, false)?;
            media_sequence(&entry.page_token, false)?;
            if entry
                .owner_scope_id
                .as_ref()
                .is_some_and(|scope| scope.trim().is_empty())
                || (entry.owner_scope_id.is_none() && entry.owner_token != entry.page_token)
                || (entry.scope_id.is_some() && entry.scope_id != entry.owner_scope_id)
                || entry.options.keys().any(|key| {
                    ![
                        "initialRatio",
                        "observeAll",
                        "nativeMode",
                        "thresholds",
                        "relativeRoots",
                    ]
                    .contains(&key.as_str())
                })
            {
                return Err(BridgeError::invalid(
                    "invalid native intersection owner or options",
                ));
            }
            let identity = (entry.owner_token, entry.page_token, entry.owner_scope_id);
            let owner = (page, entry.scope_id.clone(), identity.clone());
            if owners
                .get(&entry.observer_id)
                .is_some_and(|previous| previous != &owner)
            {
                return Err(BridgeError::invalid(
                    "native intersection observer owner changed",
                ));
            }
            owners.insert(entry.observer_id.clone(), owner);
            if owners.len() > 1024 {
                return Err(BridgeError::invalid(
                    "native intersection observer budget exceeded",
                ));
            }
            let page_live = self.app_service.pages().get(page).is_some()
                || self
                    .cached_tabs
                    .values()
                    .any(|candidate| candidate.id == page);
            if !page_live
                || identity
                    .2
                    .as_ref()
                    .is_some_and(|scope| !self.observer_scope_is_live(Some(page), scope))
            {
                all_live = false;
                continue;
            }
            let receiver_key = (page, identity.2.clone());
            if !receivers.contains_key(&receiver_key) {
                let scopes: Vec<String> = identity.2.iter().cloned().collect();
                let captured = self.selector_receiver_snapshot(
                    private_selector::FIRST_PRIVATE_ID,
                    page.0,
                    &scopes,
                )?;
                receivers.insert(receiver_key.clone(), captured);
            }
            let captured = &receivers[&receiver_key];
            if captured["pageToken"].as_str() != Some(identity.1.as_str())
                || identity.2.as_ref().is_some_and(|scope| {
                    captured["scopes"][scope].as_str() != Some(identity.0.as_str())
                })
            {
                all_live = false;
                continue;
            }
            let payload = Map::from_iter([("selector".into(), Value::String(entry.selector))]);
            let options = match Intersection::parse(&payload, &entry.options) {
                Ok(options) => options,
                Err(error) => {
                    // An invalid new selector/root is a terminal admission
                    // result, not perpetual capture debt. Only the retained
                    // transport may consume this exact private subscription.
                    // If rejection delivery fails, propagate that failure and
                    // retain retry debt rather than claiming settlement.
                    #[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
                    if std::mem::take(
                        &mut self.observers.borrow_mut().intersection_test_reject_failure,
                    ) {
                        return Err(BridgeError::new(
                            BridgeErrorCode::Engine,
                            "test intersection rejection transport failed once",
                        ));
                    }
                    if !self.dispatch_lifecycle_notification(
                        "intersectionReject",
                        &json!([{
                            "observerId": entry.observer_id,
                            "subscriptionId": entry.subscription_id,
                            "ownerToken": identity.0,
                            "pageToken": identity.1,
                        }]),
                    )? {
                        return Err(BridgeError::new(
                            BridgeErrorCode::Engine,
                            "native intersection rejection was not accepted",
                        ));
                    }
                    return Err(error);
                }
            };
            desired.insert(
                (entry.observer_id, entry.subscription_id),
                Subscription {
                    api: "wx.createIntersectionObserver".into(),
                    page: Some(page),
                    scope: entry.scope_id,
                    kind: Observation::Intersection(options),
                    media_identity: None,
                    intersection_identity: Some(identity),
                    state: ObservationState::default(),
                },
            );
        }
        let mut changed = false;
        let mut registry = self.observers.borrow_mut();
        for (key, candidate) in &mut desired {
            if let Some(previous) = registry.subscriptions.get_mut(key) {
                if previous.page == candidate.page
                    && previous.scope == candidate.scope
                    && previous.intersection_identity == candidate.intersection_identity
                    && matches!((&previous.kind, &candidate.kind), (Observation::Intersection(left), Observation::Intersection(right)) if left == right)
                {
                    candidate.state = std::mem::take(&mut previous.state);
                } else {
                    changed = true;
                }
            } else {
                changed = true;
            }
        }
        registry
            .subscriptions
            .retain(|_, previous| previous.intersection_identity.is_none());
        registry.subscriptions.extend(desired);
        registry.intersection_revision = all_live.then_some(revision);
        if changed {
            self.observer_observation_pending = true;
        }
        Ok(())
    }

    #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
    pub(super) fn reconcile_intersection_queries(&mut self) -> Result<(), BridgeError> {
        Ok(())
    }

    #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
    pub(super) fn reconcile_media_queries(&mut self) -> Result<(), BridgeError> {
        Ok(())
    }

    // One-shot faults are test-only and private to the runtime unit fixture;
    // no guest global or production fault-injection surface is installed.
    #[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
    fn fail_media_test_boundary(&mut self, boundary: MediaTestBoundary) -> Result<(), BridgeError> {
        let mut registry = self.observers.borrow_mut();
        if registry.media_test_failure == Some(boundary) {
            registry.media_test_failure = None;
            return Err(BridgeError::new(
                BridgeErrorCode::Engine,
                "test media transport failed once",
            ));
        }
        Ok(())
    }

    /// Independent private owners must settle cleanup even when admission or
    /// capture for the other observer family fails on this same host boundary.
    pub(super) fn reconcile_observer_queries(&mut self) -> Result<(), BridgeError> {
        let intersection = self.reconcile_intersection_queries();
        let media = self.reconcile_media_queries();
        intersection?;
        media
    }

    pub(super) fn notify_observers(
        &mut self,
        messages: &mut Vec<BridgeEnvelope>,
    ) -> Result<(), BridgeError> {
        // A new viewport/frame can require observation even when the last
        // subscription revision was settled. Keep that debt across ordinary
        // capture/dispatch failures; only a completed observation clears it.
        self.observer_observation_pending = true;
        self.reconcile_observer_queries()?;
        let current = self.app_service.pages().current().map(|page| page.id);
        // DOM media subscriptions need no presentation, but must never borrow
        // a retained Skia frame for either viewport or intersection geometry.
        let frame = if !self.browser_route_active()
            && self.observer_frame_valid
            && self.observer_frame_page == current
            && self.is_current_frame_presented()
        {
            self.skia_backend.renderer.last_frame()
        } else {
            None
        };
        let viewport = if self.config.host.window_width > 0 && self.config.host.window_height > 0 {
            (
                f64::from(self.config.host.window_width),
                f64::from(self.config.host.window_height),
            )
        } else {
            frame
                .map(|frame| {
                    (
                        f64::from(frame.viewport.width),
                        f64::from(frame.viewport.height),
                    )
                })
                .unwrap_or_default()
        };
        let measurements = {
            let browser = self.browser_observation()?;
            if frame.is_none() && browser.is_none() && (viewport.0 == 0.0 || viewport.1 == 0.0) {
                return Ok(());
            }
            self.observers
                .borrow()
                .measure(frame, browser.as_ref(), current, viewport, unix_now_ns())
        };
        if !measurements.media_notifications.is_empty() {
            #[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
            self.fail_media_test_boundary(MediaTestBoundary::Dispatch)?;
            self.dispatch_lifecycle_notification(
                "mediaQuery",
                &json!(measurements.media_notifications),
            )?;
        }
        // Commit each transport independently: an unrelated public
        // intersection dispatcher failure cannot replay delivered media.
        {
            let mut registry = self.observers.borrow_mut();
            for (key, state) in measurements.media_states {
                if let Some(subscription) = registry.subscriptions.get_mut(&key) {
                    subscription.state = state;
                }
            }
        }
        if !measurements.intersection_notifications.is_empty() {
            self.dispatch_lifecycle_notification(
                "intersectionQuery",
                &json!(measurements.intersection_notifications),
            )?;
        }
        // A later public diagnostic failure cannot replay private delivery.
        {
            let mut registry = self.observers.borrow_mut();
            for (key, state) in measurements.intersection_states {
                if let Some(subscription) = registry.subscriptions.get_mut(&key) {
                    subscription.state = state;
                }
            }
        }
        let mut diagnostic_notifications = measurements.media_notifications;
        diagnostic_notifications.extend(measurements.intersection_notifications);
        diagnostic_notifications.extend(measurements.notifications.iter().cloned());
        if !measurements.notifications.is_empty() && self.engine_provider_available() {
            self.call_engine(
                CallTarget::Global {
                    name: "__container_notify_observers".into(),
                },
                vec![json!(measurements.notifications)],
            )?;
        }
        if !diagnostic_notifications.is_empty() {
            messages.push(BridgeEnvelope::event(
                self.config.session_id.clone(),
                op::EVENT_BATCH,
                json!({"type":"observer.batch","observations":diagnostic_notifications}),
            ));
        }
        let mut registry = self.observers.borrow_mut();
        for (key, state) in measurements.states {
            if let Some(subscription) = registry.subscriptions.get_mut(&key) {
                subscription.state = state;
            }
        }
        drop(registry);
        // A failed engine dispatch has no complete delivery receipt. Preserve
        // pending work until notification and threshold state both commit.
        self.observer_observation_pending = false;
        for error in measurements.errors {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
        }
        Ok(())
    }
}

fn required_string<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, BridgeError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| BridgeError::invalid(format!("observer {key} must be a non-empty string")))
}

fn boolean(object: &Map<String, Value>, key: &str) -> Result<bool, BridgeError> {
    object
        .get(key)
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| BridgeError::invalid(format!("observer {key} must be a boolean")))
        })
        .transpose()
        .map(|value| value.unwrap_or(false))
}

fn number(value: &Value, field: &str) -> Result<f64, BridgeError> {
    value
        .as_f64()
        .filter(|value| value.is_finite())
        .ok_or_else(|| BridgeError::invalid(format!("observer {field} must be a finite number")))
}

fn ratio(value: &Value, field: &str) -> Result<f64, BridgeError> {
    let value = number(value, field)?;
    if !(0.0..=1.0).contains(&value) {
        return Err(BridgeError::invalid(format!(
            "observer {field} must be between 0 and 1"
        )));
    }
    Ok(value)
}

fn validate_selector(selector: &str) -> Result<(), BridgeError> {
    container_core::selector::CompiledSelectorList::parse(selector)
        .map(|_| ())
        .map_err(|error| BridgeError::invalid(error.to_string()))
}

impl RelativeRoot {
    fn parse(kind: &str, object: &Map<String, Value>) -> Result<Self, BridgeError> {
        let selector = match kind {
            "viewport" => None,
            "node" => {
                let selector = required_string(object, "selector")?;
                validate_selector(selector)?;
                Some(selector.to_owned())
            }
            _ => {
                return Err(BridgeError::invalid(
                    "observer root kind must be node or viewport",
                ))
            }
        };
        let mut margins = [0.0; 4];
        if let Some(value) = object.get("margins") {
            let object = object_payload(value)?;
            for (index, key) in ["top", "right", "bottom", "left"].iter().enumerate() {
                if let Some(value) = object.get(*key) {
                    margins[index] = number(value, key)?;
                }
            }
        }
        Ok(Self { selector, margins })
    }
}


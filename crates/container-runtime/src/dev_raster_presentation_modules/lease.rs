struct Lease {
    ticket: DevRasterPresentationTicket,
    page: PageId,
    input_lifetime: u64,
    acknowledged: bool,
}

/// An exclusive, already validated ticket candidate. Header encoding and Web
/// reservation may fail while this is alive; dropping it preserves exact old
/// authority and does not consume an epoch.
#[must_use = "drop discards the ticket without installing authority"]
pub struct PreparedDevRasterPresentation<'a> {
    state: &'a mut DevRasterPresentationState,
    prepared: PreparedRasterLease,
    observation: AcceptedPageObservation<'a>,
}

impl PreparedDevRasterPresentation<'_> {
    pub fn ticket(&self) -> &DevRasterPresentationTicket {
        self.prepared.ticket()
    }

    /// Borrow the same accepted frame/target/pixels validated for this ticket.
    /// The exclusive Session preparation borrow pins this observation until
    /// accept/drop; no snapshot readback, pixel clone or View execution occurs.
    /// This passive view grants no browser presentation acknowledgment.
    pub fn accepted_page_observation(&self) -> AcceptedPageObservation<'_> {
        self.observation
    }

    /// No validation, allocation, engine entry or destructor runs here. Keep
    /// the receipt until the external publication store has been unlocked.
    pub fn accept(self) -> AcceptedDevRasterPresentation {
        self.prepared.install(self.state)
    }
}

/// Retains replaced authority and prepared ticket allocations after the
/// infallible install; it grants no browser presentation acknowledgment.
#[must_use = "retain until outside the joint publication critical section"]
pub struct AcceptedDevRasterPresentation {
    _retired: Option<Lease>,
    _prepared: Option<PreparedRasterLease>,
}

pub(super) struct PreparedRasterLease {
    ticket: DevRasterPresentationTicket,
    replacement: Option<Lease>,
    next_epoch: Option<u64>,
}

impl PreparedRasterLease {
    pub(super) fn ticket(&self) -> &DevRasterPresentationTicket {
        &self.ticket
    }

    pub(super) fn install(
        mut self,
        state: &mut DevRasterPresentationState,
    ) -> AcceptedDevRasterPresentation {
        let retired = if let Some(replacement) = self.replacement.take() {
            let retired = state.lease.replace(replacement);
            state.next_epoch = self.next_epoch;
            retired
        } else {
            None
        };
        AcceptedDevRasterPresentation {
            _retired: retired,
            _prepared: Some(self),
        }
    }
}

/// Private Session-derived authority, captured before borrowing a renderer
/// candidate. No caller can manufacture a picture proof from public geometry.
pub(super) struct DevRasterPublicationContext {
    session_id: String,
    page: PageId,
    input_lifetime: u64,
    logical_width: u32,
    logical_height: u32,
}

impl DevRasterPublicationContext {
    pub(super) fn prepare_page_ticket(
        &self,
        state: &DevRasterPresentationState,
        picture: &container_render_skia::PreparedPageFrame<'_>,
        target: DevRasterPresentationTarget,
    ) -> Result<PreparedRasterLease, BridgeError> {
        let frame = picture.frame();
        let size = picture.target();
        if !state.is_explicit()
            || picture.page_render_mode() != PageRenderMode::Raster
            || target.session_id != self.session_id
            || !valid_publication_identity(&target)
            || target.logical_width != self.logical_width
            || target.logical_height != self.logical_height
            || target.render_revision != picture.render_revision()
            || target.source_frame_id != frame.frame_id
            || frame.viewport.x != 0.0
            || frame.viewport.y != 0.0
            || frame.viewport.width != self.logical_width as f32
            || frame.viewport.height != self.logical_height as f32
            || target.width != size.width
            || target.height != size.height
            || !picture.snapshot().is_some_and(|snapshot| {
                snapshot.width == size.width && snapshot.height == size.height
            })
        {
            return Err(cancelled(
                "developer Raster target does not match the prepared logical picture",
            ));
        }
        state.prepare(target, self.page, self.input_lifetime)
    }

    pub(super) fn prepare_density_ticket(
        &self,
        state: &DevRasterPresentationState,
        picture: &container_render_skia::PreparedDensityRepaint<'_>,
        target: DevRasterPresentationTarget,
    ) -> Result<PreparedRasterLease, BridgeError> {
        let frame = picture.frame();
        let pixels = picture.snapshot();
        let size = picture.target();
        if picture.page_render_mode() != PageRenderMode::Raster
            || target.session_id != self.session_id
            || !valid_publication_identity(&target)
            || target.logical_width != self.logical_width
            || target.logical_height != self.logical_height
            || target.render_revision != picture.render_revision()
            || target.source_frame_id != frame.frame_id
            || frame.viewport.x != 0.0
            || frame.viewport.y != 0.0
            || frame.viewport.width != self.logical_width as f32
            || frame.viewport.height != self.logical_height as f32
            || target.width != size.width
            || target.height != size.height
            || !pixels.is_some_and(|snapshot| {
                snapshot.width == size.width && snapshot.height == size.height
            })
        {
            return Err(cancelled(
                "developer Raster target does not match the prepared density picture",
            ));
        }
        state.prepare(target, self.page, self.input_lifetime)
    }
}

pub(super) struct DevRasterPresentationState {
    policy: RasterPresentationPolicy,
    next_epoch: Option<u64>,
    lease: Option<Lease>,
}

impl Default for DevRasterPresentationState {
    fn default() -> Self {
        Self {
            policy: RasterPresentationPolicy::Synchronous,
            next_epoch: Some(1),
            lease: None,
        }
    }
}

impl DevRasterPresentationState {
    /// Pure bounded revocation. This never enters an engine, invokes resize,
    /// rewrites a renderer, or touches independent Canvas/context resources.
    pub(super) fn suspend(&mut self) {
        self.lease = None;
    }

    pub(super) fn suspend_with_retirement(&mut self) -> AcceptedDevRasterPresentation {
        AcceptedDevRasterPresentation {
            _retired: self.lease.take(),
            _prepared: None,
        }
    }

    pub(super) fn is_explicit(&self) -> bool {
        self.policy == RasterPresentationPolicy::ExplicitDev
    }

    fn prepare(
        &self,
        target: DevRasterPresentationTarget,
        page: PageId,
        input_lifetime: u64,
    ) -> Result<PreparedRasterLease, BridgeError> {
        if let Some(lease) = &self.lease {
            if lease.ticket.target == target
                && lease.page == page
                && lease.input_lifetime == input_lifetime
            {
                return Ok(PreparedRasterLease {
                    ticket: lease.ticket.clone(),
                    replacement: None,
                    next_epoch: self.next_epoch,
                });
            }
        }
        let epoch = self.next_epoch.ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::Render,
                "developer Raster presentation epoch exhausted",
            )
        })?;
        let next_epoch = epoch.checked_add(1);
        let ticket = DevRasterPresentationTicket {
            version: "1.0".into(),
            presentation_epoch: epoch.to_string(),
            target,
        };
        let returned = ticket.clone();
        Ok(PreparedRasterLease {
            ticket: returned,
            replacement: Some(Lease {
                ticket,
                page,
                input_lifetime,
                acknowledged: false,
            }),
            next_epoch,
        })
    }
}

fn valid_publication_identity(target: &DevRasterPresentationTarget) -> bool {
    !target.preview_id.is_empty()
        && target.preview_id.len() <= 128
        && target
            .preview_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        && target.preview_generation != 0
        && target.frame_id != 0
        && target.config_generation != 0
        && target.render_revision != 0
}

fn cancelled(message: &'static str) -> BridgeError {
    BridgeError::new(BridgeErrorCode::Cancelled, message)
}

impl Session {
    /// Enable exact developer Raster receipts before app.init, page creation
    /// or any page renderer initialization. A live/default session cannot be
    /// upgraded after its synchronous ready hooks have already run. Disabling
    /// this policy requires a new Session; there is no fallback to old ACKs.
    pub fn enable_dev_raster_presentation(&mut self) -> Result<(), BridgeError> {
        if self.dev_raster_presentation.policy == RasterPresentationPolicy::ExplicitDev {
            return Ok(());
        }
        if self.initialized
            || !self.app_service.pages().is_empty()
            || self.skia_backend.renderer.peek().is_some()
        {
            return Err(BridgeError::new(
                BridgeErrorCode::InvalidRequest,
                "developer Raster presentation must be enabled before initialization",
            ));
        }
        if self.config.page_render_mode != PageRenderMode::Raster {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "developer Raster receipts require Raster page rendering",
            ));
        }
        self.dev_raster_presentation.policy = RasterPresentationPolicy::ExplicitDev;
        Ok(())
    }

    pub fn raster_presentation_policy(&self) -> RasterPresentationPolicy {
        self.dev_raster_presentation.policy
    }

    pub(super) fn dev_raster_presentation_required(&self) -> bool {
        self.dev_raster_presentation.policy == RasterPresentationPolicy::ExplicitDev
    }

    /// Retire authority on owner disconnect, resize/reload abort or presenter
    /// loss, while retaining the accepted pixels for diagnostics. Timers are
    /// unaffected. Calling this in the legacy policy changes no public facts.
    pub fn suspend_dev_raster_presentation(&mut self) {
        self.dev_raster_presentation.suspend();
    }

    /// The logical candidate has its own source fence. It may be the first
    /// picture at this viewport, so an old accepted-scene proof is irrelevant.
    pub(super) fn dev_raster_logical_publication_context(
        &self,
    ) -> Option<DevRasterPublicationContext> {
        if !self.dev_raster_presentation_required()
            || self.skia_backend.renderer.page_render_mode() != PageRenderMode::Raster
            || self.engine_execution_is_faulted()
            || self.view_execution_is_faulted()
            || self.app_service.lifecycle().state() != container_core::LifecycleState::Active
        {
            return None;
        }
        Some(DevRasterPublicationContext {
            session_id: self.config.session_id.clone(),
            page: self.app_service.pages().current()?.id,
            input_lifetime: self.input_lifetime_revision?,
            logical_width: self.config.host.window_width,
            logical_height: self.config.host.window_height,
        })
    }

    pub(super) fn dev_raster_publication_context(&self) -> Option<DevRasterPublicationContext> {
        if !self.dev_raster_presentation_required()
            || self.skia_backend.renderer.page_render_mode() != PageRenderMode::Raster
            || self.engine_execution_is_faulted()
            || self.view_execution_is_faulted()
            || self.app_service.lifecycle().state() != container_core::LifecycleState::Active
            || !self.has_current_skia_scene()
            || self.current_skia_frame_authority().is_none()
        {
            return None;
        }
        let page = self.app_service.pages().current()?.id;
        if self.observer_frame_page != Some(page) {
            return None;
        }
        Some(DevRasterPublicationContext {
            session_id: self.config.session_id.clone(),
            page,
            input_lifetime: self.input_lifetime_revision?,
            logical_width: self.config.host.window_width,
            logical_height: self.config.host.window_height,
        })
    }

    fn dev_raster_target_is_current(&self, target: &DevRasterPresentationTarget) -> bool {
        if !self.dev_raster_presentation_required()
            || self.skia_backend.renderer.page_render_mode() != PageRenderMode::Raster
            || self.engine_execution_is_faulted()
            || self.view_execution_is_faulted()
            || self.app_service.lifecycle().state() != container_core::LifecycleState::Active
            || target.session_id != self.config.session_id
            || !valid_publication_identity(target)
            || target.render_revision != self.render_revision()
            || target.logical_width != self.config.host.window_width
            || target.logical_height != self.config.host.window_height
            || !self.has_current_skia_scene()
            || self.current_skia_frame_authority().is_none()
        {
            return false;
        }
        let Some(page) = self.app_service.pages().current() else {
            return false;
        };
        if self.observer_frame_page != Some(page.id) {
            return false;
        }
        self.accepted_page_observation().is_some_and(|observation| {
            observation.frame.frame_id == target.source_frame_id
                && observation.frame.viewport.x == 0.0
                && observation.frame.viewport.y == 0.0
                && observation.frame.viewport.width == target.logical_width as f32
                && observation.frame.viewport.height == target.logical_height as f32
                && observation.target.width == target.width
                && observation.target.height == target.height
                && observation.snapshot.is_some_and(|snapshot| {
                    snapshot.width == target.width && snapshot.height == target.height
                })
        })
    }

    fn dev_raster_lease_is_current(&self, lease: &Lease) -> bool {
        self.input_lifetime_revision == Some(lease.input_lifetime)
            && self.app_service.pages().current().map(|page| page.id) == Some(lease.page)
            && self.dev_raster_target_is_current(&lease.ticket.target)
    }

    /// Borrow the actual issued pending or acknowledged ticket while its page,
    /// input lifetime and accepted Raster picture are still current. This is a
    /// passive observation, not an input permit or presentation acknowledgment;
    /// a transport must independently recheck its live preview owner.
    pub fn current_dev_raster_presentation_ticket(&self) -> Option<&DevRasterPresentationTicket> {
        self.dev_raster_presentation
            .lease
            .as_ref()
            .filter(|lease| self.dev_raster_lease_is_current(lease))
            .map(|lease| &lease.ticket)
    }

    pub(super) fn dev_raster_is_currently_presented(&self) -> bool {
        self.dev_raster_presentation
            .lease
            .as_ref()
            .is_some_and(|lease| lease.acknowledged && self.dev_raster_lease_is_current(lease))
    }

    /// Arm an immutable publication only after the surface owner has bound its
    /// live preview lease. This is no-VM preparation and grants no ready, input,
    /// selector or observer authority. A duplicate live target is idempotent;
    /// a previously suspended target receives a fresh epoch on re-arming.
    pub fn arm_dev_raster_presentation(
        &mut self,
        target: DevRasterPresentationTarget,
    ) -> Result<DevRasterPresentationTicket, BridgeError> {
        let prepared = self.prepare_dev_raster_presentation(target)?;
        let ticket = prepared.ticket().clone();
        drop(prepared.accept());
        Ok(ticket)
    }

    /// Prepare authority for an already accepted exact picture without
    /// changing the live lease. This is suitable for fallible header work;
    /// use the candidate's `accept` only in the final no-fail publication step.
    pub fn prepare_dev_raster_presentation(
        &mut self,
        target: DevRasterPresentationTarget,
    ) -> Result<PreparedDevRasterPresentation<'_>, BridgeError> {
        if !self.dev_raster_presentation_required() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "exact developer Raster presentation is not enabled",
            ));
        }
        if !self.dev_raster_target_is_current(&target) {
            return Err(cancelled(
                "developer Raster target is not the current accepted page publication",
            ));
        }
        let input_lifetime = self
            .input_lifetime_revision
            .ok_or_else(|| cancelled("developer Raster input lifetime exhausted"))?;
        let page = self
            .app_service
            .pages()
            .current()
            .expect("current target checked")
            .id;
        // Split only the existing renderer and presentation-state borrows.
        // Calling the public Session observation method here would borrow all
        // of Session across the mutable lease-state borrow below.
        let observation = self
            .skia_backend
            .renderer
            .peek()
            .and_then(AcceptedPageObservation::from_renderer)
            .ok_or_else(|| cancelled("accepted Raster observation unavailable"))?;
        let prepared = self
            .dev_raster_presentation
            .prepare(target, page, input_lifetime)?;
        Ok(PreparedDevRasterPresentation {
            state: &mut self.dev_raster_presentation,
            prepared,
            observation,
        })
    }

    /// Consume the exact owner-issued ticket on the runtime lane after a
    /// browser RAF draw receipt. The transport must recheck its preview lease
    /// and generation before calling; an HTTP 202 does not call this method.
    pub fn acknowledge_dev_raster_presentation(
        &mut self,
        ticket: &DevRasterPresentationTicket,
    ) -> Result<BridgeBatch, BridgeError> {
        self.with_engine_batch_turn(None, |session| {
            session.ensure_view_execution_healthy()?;
            let lease = session
                .dev_raster_presentation
                .lease
                .as_ref()
                .ok_or_else(|| cancelled("developer Raster presentation is suspended"))?;
            if &lease.ticket != ticket || !session.dev_raster_lease_is_current(lease) {
                return Err(cancelled("stale developer Raster presentation ticket"));
            }
            session.validate_presentation_revision(ticket.target.render_revision)?;
            if lease.acknowledged {
                return Ok(BridgeBatch::new(Vec::new()));
            }
            let revision = ticket.target.render_revision;
            session
                .dev_raster_presentation
                .lease
                .as_mut()
                .expect("checked lease")
                .acknowledged = true;
            // Exact validation precedes publication effects. Ready may navigate,
            // throw or queue writes; those effects remain committed, and normal
            // invalidation can retire the just-accepted lease during the hook.
            // A newly accepted lease completes once even for a previously
            // presented renderer revision. Only this exact lease's duplicate
            // ACK is a no-op; the legacy revision dedupe is a different domain.
            session.complete_accepted_presentation_within_turn(revision)
        })
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "../dev_raster_presentation_tests.rs"]
mod tests;


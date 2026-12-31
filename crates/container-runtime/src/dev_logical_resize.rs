//! Logical developer resize: irreversible application work, then C2 picture
//! preparation, then an infallible joint-publication handoff. No callback is
//! invoked by acceptance or abort.
use super::*;
use container_render_skia::PreparedPageFrame;
use host_environment::{LogicalGeometryAbort, LogicalGeometryUndo, OwnedWindowGeometry};
use render_backend::{AcceptedSkiaPageRetirement, PreparedSkiaPage, PreparedSkiaSettings};

/// Effects already consumed by the runtime survive every later preparation,
/// engine-turn completion or publication failure. No candidate was accepted.
#[derive(Debug)]
pub struct DevLogicalResizeFailure {
    pub error: BridgeError,
    pub effects: BridgeBatch,
}

impl fmt::Display for DevLogicalResizeFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.error)
    }
}

impl std::error::Error for DevLogicalResizeFailure {}

struct LogicalResizeSource {
    session_id: String,
    page_id: PageId,
    route: String,
    profile: container_ir::RendererProfile,
    manifest_root: String,
    resources: RenderResources,
    lifecycle_sequence: u64,
}

/// Captured inside metrics installation, before contact/resize/component work.
/// In particular this is the lifetime *after* the intentional owner retirement.
pub(super) struct LogicalResizeFence {
    source: LogicalResizeSource,
    input_lifetime: u64,
    geometry_epoch: u64,
}

impl LogicalResizeSource {
    fn capture(session: &mut Session) -> Result<Self, BridgeError> {
        session.ensure_initialized()?;
        session.ensure_engine_execution_healthy()?;
        if session.app_service.lifecycle().state() != container_core::LifecycleState::Active {
            return Err(cancelled("logical resize requires an active application"));
        }
        let page = session
            .app_service
            .pages()
            .current()
            .ok_or_else(|| cancelled("logical resize requires a current page"))?;
        let profile = session.renderer_profile_for_route(&page.path);
        if profile.layout_authority() != container_ir::LayoutAuthority::Rust {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "logical Skia resize cannot prepare a WebView page",
            ));
        }
        Ok(Self {
            session_id: session.config.session_id.clone(),
            page_id: page.id,
            route: page.path.clone(),
            profile,
            manifest_root: session.manifest.integrity.root.clone(),
            resources: Arc::clone(&session.render_blobs),
            lifecycle_sequence: session.app_service.lifecycle().sequence(),
        })
    }

    fn validate(&self, session: &mut Session) -> Result<(), BridgeError> {
        session.ensure_engine_execution_healthy()?;
        if session.config.session_id != self.session_id
            || session.app_service.lifecycle().state() != container_core::LifecycleState::Active
            || session.app_service.lifecycle().sequence() != self.lifecycle_sequence
            || session.manifest.integrity.root != self.manifest_root
            || !Arc::ptr_eq(&session.render_blobs, &self.resources)
            || !session.render_resources_verified
            || !session.app_service.pages().current().is_some_and(|page| {
                page.id == self.page_id
                    && page.path == self.route
                    && session.renderer_profile_for_route(&page.path) == self.profile
            })
        {
            return Err(cancelled(
                "logical resize source was retired during application work",
            ));
        }
        Ok(())
    }
}

impl LogicalResizeFence {
    fn capture(session: &mut Session, source: LogicalResizeSource) -> Result<Self, BridgeError> {
        source.validate(session)?;
        Ok(Self {
            source,
            input_lifetime: session
                .input_lifetime_revision
                .ok_or_else(|| cancelled("logical resize input lifetime is exhausted"))?,
            geometry_epoch: session.logical_geometry_epoch(),
        })
    }

    pub(super) fn validate(&self, session: &mut Session) -> Result<(), BridgeError> {
        self.source.validate(session)?;
        if session.input_lifetime_revision != Some(self.input_lifetime)
            || session.logical_geometry_epoch() != self.geometry_epoch
        {
            return Err(cancelled(
                "logical resize authority changed during application work",
            ));
        }
        Ok(())
    }
}

fn cancelled(message: &str) -> BridgeError {
    BridgeError::new(BridgeErrorCode::Cancelled, message)
}

struct LogicalResizeWork {
    // None is chosen from the initial scene state, before any hooks. It must
    // remain settings-only even if application work dirties/changes the page.
    page: Option<(PreparedSkiaFrame, scrolling::ScrollRegistry)>,
    fence: LogicalResizeFence,
}

// One exclusive, transient candidate per resize, never a collection per node.
// Keep the alternatives inline so final publication only moves prepared fields.
#[expect(
    clippy::large_enum_variant,
    reason = "single exclusive resize transaction avoids heap allocation/deallocation during final joint publication"
)]
enum PreparedLogicalPage<'a> {
    Picture {
        page: PreparedSkiaPage<'a>,
        scrolling: scrolling::ScrollRegistry,
    },
    Settings(PreparedSkiaSettings<'a>),
}

struct PublicationSlots<'a> {
    owned_canvases: &'a mut owned_canvas::OwnedCanvasState,
    input: &'a mut Option<frame_input::CommittedFrameInput>,
    authority: &'a mut Option<SkiaFrameAuthority>,
    scrolling: &'a mut scrolling::ScrollRegistry,
    document: &'a mut Option<container_ir::ViewDocument>,
    scene: &'a mut bool,
    resources: &'a mut RenderResources,
    resources_verified: &'a mut bool,
    last_frame_id: &'a mut Option<u64>,
    observer_page: &'a mut Option<PageId>,
    observer_valid: &'a mut bool,
    presented: &'a mut Option<u64>,
    pending: &'a mut Option<(Option<PageId>, u64, bool)>,
    observation_pending: &'a mut bool,
    raster: &'a mut dev_raster_presentation::DevRasterPresentationState,
    native_animations: &'a mut Option<(u64, PreparedAnimations)>,
    animation_scene: &'a mut Option<render_backend::RetainedAnimationScene>,
    animation_sample: &'a mut Option<(u64, animation_protocol::ConsumedSample)>,
    animation_attempt: &'a mut Option<(u64, u64)>,
}

/// Holds the runtime owner until accepted or dropped. A present C2 picture
/// already contains Raster pixels or the exact External/NativeGpu export. A
/// missing current scene yields settings only; its first View stays with the
/// ordinary owner pump.
#[must_use = "drop aborts owned geometry without accepting the picture"]
pub struct PreparedDevLogicalResize<'a> {
    page: PreparedLogicalPage<'a>,
    prepared_authority: Option<SkiaFrameAuthority>,
    canvas_bindings: Option<owned_canvas::PreparedCanvasBindings>,
    geometry: LogicalGeometryAbort<'a>,
    slots: PublicationSlots<'a>,
    page_id: PageId,
    consumed: Option<BrowserPageInput>,
    effects: BridgeBatch,
    publication_context: Option<dev_raster_presentation::DevRasterPublicationContext>,
    presentation: Option<dev_raster_presentation::PreparedRasterLease>,
}

/// Former page allocations stay alive through the Web publication critical
/// section. Take effects only after unlocking; this receipt runs no hooks.
#[must_use = "retain until outside the joint publication critical section"]
pub struct AcceptedDevLogicalResize {
    page: Option<AcceptedSkiaPageRetirement>,
    _canvas_bindings: Option<owned_canvas::RetiredCanvasBindings>,
    _input: Option<frame_input::CommittedFrameInput>,
    _authority: Option<SkiaFrameAuthority>,
    _scrolling: Option<scrolling::ScrollRegistry>,
    _document: Option<container_ir::ViewDocument>,
    _resources: Option<RenderResources>,
    _native_animations: Option<(u64, PreparedAnimations)>,
    _animation_scene: Option<render_backend::RetainedAnimationScene>,
    _geometry: Option<LogicalGeometryUndo>,
    _presentation: Option<AcceptedDevRasterPresentation>,
    _context: Option<dev_raster_presentation::DevRasterPublicationContext>,
    consumed: Option<BrowserPageInput>,
    effects: BridgeBatch,
    exact_raster_presentation: bool,
}

impl AcceptedDevLogicalResize {
    pub fn render_revision(&self) -> Option<u64> {
        self.page
            .as_ref()
            .map(|page| page.picture.render_revision())
    }

    pub fn requires_exact_raster_presentation(&self) -> bool {
        self.exact_raster_presentation
    }

    pub fn consumed_page_input(&self) -> Option<&BrowserPageInput> {
        self.consumed.as_ref()
    }

    pub fn take_effects(&mut self) -> BridgeBatch {
        std::mem::replace(&mut self.effects, BridgeBatch::new(Vec::new()))
    }
}

impl PreparedDevLogicalResize<'_> {
    /// None means only validated settings are staged, with no View evaluation
    /// or page renderer creation. Do not ACK or advance rendered-state then.
    pub fn picture(&self) -> Option<&PreparedPageFrame<'_>> {
        match &self.page {
            PreparedLogicalPage::Picture { page, .. } => Some(page.picture()),
            PreparedLogicalPage::Settings(_) => None,
        }
    }

    pub fn consumed_page_input(&self) -> Option<&BrowserPageInput> {
        self.consumed.as_ref()
    }

    pub fn requires_exact_raster_presentation(&self) -> bool {
        self.picture()
            .is_some_and(|picture| picture.page_render_mode() == PageRenderMode::Raster)
            && self.slots.raster.is_explicit()
    }

    pub fn effects(&self) -> &BridgeBatch {
        &self.effects
    }

    /// A rejected external reservation must still deliver effects consumed by
    /// resize/View work. Take them before dropping this candidate, after unlock.
    pub fn take_effects(&mut self) -> BridgeBatch {
        std::mem::replace(&mut self.effects, BridgeBatch::new(Vec::new()))
    }

    pub fn prepare_raster_presentation(
        &mut self,
        target: DevRasterPresentationTarget,
    ) -> Result<&DevRasterPresentationTicket, BridgeError> {
        let context = self.publication_context.as_ref().ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "exact developer Raster presentation is not enabled for this candidate",
            )
        })?;
        let page = match &self.page {
            PreparedLogicalPage::Picture { page, .. } => page,
            PreparedLogicalPage::Settings(_) => {
                return Err(cancelled(
                    "settings-only resize has no Raster picture to present",
                ));
            }
        };
        self.presentation =
            Some(context.prepare_page_ticket(self.slots.raster, page.picture(), target)?);
        Ok(self.presentation_ticket().expect("prepared above"))
    }

    pub fn presentation_ticket(&self) -> Option<&DevRasterPresentationTicket> {
        self.presentation.as_ref().map(|prepared| prepared.ticket())
    }

    /// All validation, JS, layout, allocation, image decode, paint and optional
    /// readback have finished. Only prepared field moves occur here. The owner
    /// must complete presentation/ready on its lane after the Web unlock.
    pub fn accept_with_retirement(self) -> AcceptedDevLogicalResize {
        let exact_raster_presentation = self.requires_exact_raster_presentation();
        let mut retired_canvas_bindings = None;
        // Keep prior animation allocations in the retirement receipt until
        // after the caller leaves its publication critical section.
        let retired_native_animations = self.slots.native_animations.take();
        let retired_animation_scene = self.slots.animation_scene.take();
        *self.slots.animation_sample = None;
        *self.slots.animation_attempt = None;
        let (page, input, authority, scrolling, document, resources, presentation) = match self.page
        {
            PreparedLogicalPage::Settings(settings) => {
                settings.accept();
                // Do not relabel an old-route scene, input proof, resources,
                // pending ready or render revision as belonging to this page.
                let authority = self.slots.authority.take();
                (None, None, authority, None, None, None, None)
            }
            PreparedLogicalPage::Picture { page, scrolling } => {
                let revision = page.picture().render_revision();
                let (frame_id, manifest, page) = page.accept();
                *self.slots.animation_sample = manifest
                    .animations
                    .as_ref()
                    .and_then(|animations| animations.playback.consumed_sample)
                    .map(|sample| (revision, sample));
                *self.slots.native_animations =
                    manifest.animations.map(|animations| (revision, animations));
                *self.slots.animation_scene = manifest.retained_animation_scene;
                if let Some(bindings) = self.canvas_bindings {
                    retired_canvas_bindings =
                        Some(self.slots.owned_canvases.accept_bindings(bindings));
                }
                let input = manifest
                    .page_input
                    .map(|input| frame_input::CommittedFrameInput { revision, input });
                let input = std::mem::replace(self.slots.input, input);
                // The new layout is authoritative only after its prepared
                // picture has actually been accepted. This move is infallible
                // and runs no Session callbacks inside joint publication.
                let authority = std::mem::replace(self.slots.authority, self.prepared_authority);
                let scrolling = std::mem::replace(self.slots.scrolling, scrolling);
                let document = self.slots.document.replace(manifest.document);
                let resources = std::mem::replace(self.slots.resources, manifest.resources);
                *self.slots.scene = true;
                *self.slots.resources_verified = true;
                *self.slots.last_frame_id = Some(frame_id);
                *self.slots.observer_page = Some(self.page_id);
                *self.slots.observer_valid = false;
                *self.slots.presented = None;
                *self.slots.pending = Some((Some(self.page_id), frame_id, true));
                *self.slots.observation_pending = false;
                let presentation = match self.presentation {
                    Some(prepared) => prepared.install(self.slots.raster),
                    None => self.slots.raster.suspend_with_retirement(),
                };
                (
                    Some(page),
                    input,
                    authority,
                    Some(scrolling),
                    document,
                    Some(resources),
                    Some(presentation),
                )
            }
        };
        AcceptedDevLogicalResize {
            _canvas_bindings: retired_canvas_bindings,
            page,
            _input: input,
            _authority: authority,
            _scrolling: scrolling,
            _document: document,
            _resources: resources,
            _native_animations: retired_native_animations,
            _animation_scene: retired_animation_scene,
            _geometry: self.geometry.accept(),
            _presentation: presentation,
            _context: self.publication_context,
            consumed: self.consumed,
            effects: self.effects,
            exact_raster_presentation,
        }
    }
}

impl Session {
    /// Prepare a logical-size generation without changing accepted pixels.
    /// Failed preparation retains irreversible hooks/effects, restores only
    /// still-owned geometry, and leaves old coordinate-system input retired.
    pub fn prepare_dev_logical_resize(
        &mut self,
        viewport: Rect,
        scale: f64,
    ) -> Result<PreparedDevLogicalResize<'_>, DevLogicalResizeFailure> {
        let mut effects = BridgeBatch::new(Vec::new());
        let preflight = (|| {
            self.validate_skia_render_target(viewport, scale)
                .map_err(render_bridge_error)?;
            if viewport.x != 0.0
                || viewport.y != 0.0
                || viewport.width <= 0.0
                || viewport.height <= 0.0
                || viewport.width.fract() != 0.0
                || viewport.height.fract() != 0.0
            {
                return Err(BridgeError::new(
                    BridgeErrorCode::Render,
                    "developer logical viewport must have a zero origin and positive integral dimensions",
                ));
            }
            let source = LogicalResizeSource::capture(self)?;
            source.validate(self)?;
            let materialize = self.has_current_skia_scene();
            let frame_id = if materialize {
                self.render_revision()
                    .checked_add(1)
                    .ok_or_else(|| cancelled("logical resize render revision is exhausted"))?;
                self.view
                    .last_frame_id
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or_else(|| cancelled("logical resize frame identity is exhausted"))?
            } else {
                0
            };
            let changed = self.config.host.window_width != viewport.width as u32
                || self.config.host.window_height != viewport.height as u32;
            if changed
                && self
                    .input_lifetime_revision
                    .and_then(|value| value.checked_add(1))
                    .is_none()
            {
                return Err(cancelled("logical resize input lifetime is exhausted"));
            }
            let template_id = if materialize {
                self.manifest
                    .templates
                    .iter()
                    .find(|template| {
                        template
                            .id
                            .strip_prefix("template:")
                            .unwrap_or(&template.id)
                            .strip_suffix(".wxml")
                            .unwrap_or(&template.id)
                            == source.route
                    })
                    .map(|template| template.id.clone())
                    .ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorCode::Render,
                            "current page has no manifest template",
                        )
                    })?
            } else {
                String::new()
            };
            Ok((source, frame_id, changed, template_id, materialize))
        })();
        let (source, frame_id, changed, template_id, materialize) =
            preflight.map_err(|error| DevLogicalResizeFailure {
                error,
                effects: BridgeBatch::new(Vec::new()),
            })?;
        let mut undo = None;
        let mut output = None;
        let completion = self.with_engine_host_turn(None, |session| {
            output = Some((|| {
                source.validate(session)?;
                if changed {
                    let previous = OwnedWindowGeometry::capture(&session.config.host);
                    session.mark_engine_host_environment_dirty()?;
                    session.config.host.window_width = viewport.width as u32;
                    session.config.host.window_height = viewport.height as u32;
                    undo = Some(session.capture_logical_geometry_undo(previous));
                    // This is a pure owner retirement; no contact callback or
                    // pending application job may precede the fence below.
                    session.retire_browser_input_lifetime();
                    session.observer_frame_valid = false;
                    session.presented_revision = None;
                    session.pending_presentation = None;
                    session.observer_observation_pending = false;
                }
                let fence = LogicalResizeFence::capture(session, source)?;
                if changed {
                    session.prepare_engine_environment()?;
                    let contacts = session.settle_browser_contact_retirement("viewport-resized");
                    session.invalidate_browser_candidate();
                    contacts?;
                    fence.validate(session)?;
                    if session.engine_provider_available() {
                        session.sync_engine_capabilities()?;
                    }
                    session.deliver_window_resize_hooks_with_fence(
                        viewport.width as u32,
                        viewport.height as u32,
                        Some(&fence),
                        &mut effects.messages,
                    )?;
                    fence.validate(session)?;
                }
                if !materialize {
                    // The ordinary owner pump owns the first View/render of
                    // this PageId. Settings must not evaluate the previous
                    // scene or allocate a lazy renderer to manufacture one.
                    fence.validate(session)?;
                    return Ok(LogicalResizeWork { page: None, fence });
                }
                let payload = json!({
                    "templateId": template_id,
                    "frameId": frame_id,
                    "viewport": viewport,
                    "useSessionResources": true,
                });
                let mut frame = session.build_manifest_frame_with_preview(
                    payload.as_object().expect("object literal"),
                    None,
                )?;
                // Component hooks may have produced effects after the root
                // data clone. Retain them without refreshing its input proof.
                session.append_engine_effects(&mut effects.messages)?;
                fence.validate(session)?;
                let mut scrolling = session.scrolling.clone();
                scrolling.reconcile(Some(fence.source.page_id), frame.frame_mut(), true)?;
                Ok(LogicalResizeWork {
                    page: Some((frame, scrolling)),
                    fence,
                })
            })());
            Ok(())
        });
        let work = match (completion, output) {
            (Err(error), _) => return Err(self.fail_dev_logical_resize(error, effects, undo)),
            (Ok(()), Some(Err(error))) => {
                return Err(self.fail_dev_logical_resize(error, effects, undo))
            }
            (Ok(()), Some(Ok(work))) => work,
            (Ok(()), None) => unreachable!("host turn did not invoke resize work"),
        };
        if let Err(error) = work.fence.validate(self) {
            return Err(self.fail_dev_logical_resize(error, effects, undo));
        }
        self.append_browser_retirement_messages(&mut effects.messages);
        let consumed = work
            .page
            .as_ref()
            .and_then(|(frame, _)| frame.page_input())
            .cloned();
        let page_id = work.fence.source.page_id;
        let publication_context = work
            .page
            .as_ref()
            .and_then(|_| self.dev_raster_logical_publication_context());
        let input_lifetime = Some(work.fence.input_lifetime);
        let host_width = self.config.host.window_width;
        let host_height = self.config.host.window_height;
        let mut canvas_bindings = match work.page.as_ref() {
            Some((frame, _)) => match self.prepare_owned_canvas_bindings(frame.frame(), true) {
                Ok(bindings) => Some(bindings),
                Err(error) => return Err(self.fail_dev_logical_resize(error, effects, undo)),
            },
            None => None,
        };
        let canvas_presentation = canvas_bindings
            .as_mut()
            .map(|bindings| std::mem::take(&mut bindings.presentation))
            .unwrap_or_default();
        if let Some(animations) = work.page.as_ref().and_then(|(frame, _)| frame.animations()) {
            if let Err(error) = self.validate_prepared_animations(animations) {
                return Err(self.fail_dev_logical_resize(error, effects, undo));
            }
        }
        // Construct the pure abort guard before C2, so all raster/readback
        // failures take the same owned-geometry abort path via normal Drop.
        let geometry = LogicalGeometryAbort::new(
            &mut self.config.host,
            &mut self.engine_host_environment,
            undo,
        );
        let prepared_page = match work.page {
            Some((frame, scrolling)) => self
                .skia_backend
                .prepare_dev_page(frame, scale, canvas_presentation)
                .map(|page| PreparedLogicalPage::Picture { page, scrolling }),
            None => self
                .skia_backend
                .prepare_dev_settings(viewport, scale)
                .map(PreparedLogicalPage::Settings),
        };
        let page = match prepared_page {
            Ok(page) => page,
            Err(error) => return Err(DevLogicalResizeFailure { error, effects }),
        };
        // Prepare the scalar authority candidate outside joint publication.
        // Settings alone never certify retained pixels as a newly laid out
        // page, even when an old renderer still has a scene to inspect.
        let prepared_authority = match &page {
            PreparedLogicalPage::Picture { page, .. } => SkiaFrameAuthority::from_accepted_frame(
                page.picture().render_revision(),
                Some(page_id),
                input_lifetime,
                host_width,
                host_height,
                page.picture().frame().viewport,
            ),
            PreparedLogicalPage::Settings(_) => None,
        };
        Ok(PreparedDevLogicalResize {
            page,
            prepared_authority,
            canvas_bindings,
            geometry,
            slots: PublicationSlots {
                owned_canvases: &mut self.owned_canvases,
                input: &mut self.committed_frame_input,
                authority: &mut self.skia_frame_authority,
                scrolling: &mut self.scrolling,
                document: &mut self.accepted_view_document,
                scene: &mut self.accepted_skia_scene,
                resources: &mut self.render_blobs,
                resources_verified: &mut self.render_resources_verified,
                last_frame_id: &mut self.view.last_frame_id,
                observer_page: &mut self.observer_frame_page,
                observer_valid: &mut self.observer_frame_valid,
                presented: &mut self.presented_revision,
                pending: &mut self.pending_presentation,
                observation_pending: &mut self.observer_observation_pending,
                raster: &mut self.dev_raster_presentation,
                native_animations: &mut self.pending_native_animations,
                animation_scene: &mut self.retained_animation_scene,
                animation_sample: &mut self.committed_animation_sample,
                animation_attempt: &mut self.native_animation_attempt,
            },
            page_id,
            consumed,
            effects,
            publication_context,
            presentation: None,
        })
    }

    fn fail_dev_logical_resize(
        &mut self,
        error: BridgeError,
        mut effects: BridgeBatch,
        undo: Option<LogicalGeometryUndo>,
    ) -> DevLogicalResizeFailure {
        if let Some(undo) = undo {
            undo.restore(&mut self.config.host, &mut self.engine_host_environment);
        }
        self.append_browser_retirement_messages(&mut effects.messages);
        DevLogicalResizeFailure { error, effects }
    }
}

#[cfg(test)]
#[path = "dev_logical_resize_tests.rs"]
mod tests;

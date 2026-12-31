impl LazySkiaRenderer {
    fn new(mode: PageRenderMode) -> Result<Self, SessionError> {
        let mode = ValidatedPageRenderMode::new(mode)
            .map_err(|error| SessionError::UnsupportedCapability(error.to_string()))?;
        let canvas = CanvasService::default();
        #[cfg(all(
            feature = "restricted-showcase",
            feature = "skia-backend",
            not(target_arch = "wasm32")
        ))]
        let canvas = {
            let mut canvas = canvas;
            canvas
                .install_native_fonts_only(&[super::distribution::showcase_native_font()])
                .map_err(|error| SessionError::Config(error.to_string()))?;
            canvas
        };
        Ok(Self {
            mode,
            pre_page_canvas: Cell::new(canvas),
            pending_target: Cell::new(None),
            renderer: OnceCell::new(),
        })
    }

    pub(super) fn peek(&self) -> Option<&SkiaRenderer> {
        self.renderer.get()
    }

    pub(super) fn peek_mut(&mut self) -> Option<&mut SkiaRenderer> {
        self.renderer.get_mut()
    }

    /// Explicit legacy/drawing boundary. Passive callers have no automatic
    /// dereference path that could accidentally construct a page renderer.
    pub(super) fn ensure(&self) -> &SkiaRenderer {
        self.renderer.get_or_init(|| {
            // Nothing fallible or external may run after taking the unique
            // owner: the validated constructor only moves inert fields.
            match self.pending_target.get() {
                Some(target) => SkiaRenderer::new_with_validated_target_and_canvas(
                    target,
                    self.pre_page_canvas.take(),
                ),
                None => SkiaRenderer::new_with_validated_mode_and_canvas(
                    self.mode,
                    self.pre_page_canvas.take(),
                ),
            }
        })
    }

    pub(super) fn ensure_mut(&mut self) -> &mut SkiaRenderer {
        self.ensure();
        // ensure initialized this private cell; exclusive access and no
        // intervening callbacks/take keep it populated until get_mut.
        self.renderer
            .get_mut()
            .expect("Skia renderer initialized by ensure")
    }

    pub(super) fn page_render_mode(&self) -> PageRenderMode {
        self.peek()
            .map_or(self.mode.mode(), SkiaRenderer::page_render_mode)
    }

    pub(super) fn render_scale(&self) -> f64 {
        self.peek().map_or_else(
            || {
                self.pending_target
                    .get()
                    .map_or(1.0, ValidatedPageRenderTarget::scale)
            },
            SkiaRenderer::render_scale,
        )
    }

    pub(super) fn validate_render_target(
        &self,
        viewport: Rect,
        scale: f64,
    ) -> Result<RenderTargetSize, RenderError> {
        ValidatedPageRenderTarget::new(self.page_render_mode(), viewport, scale)
            .map(ValidatedPageRenderTarget::size)
    }

    pub(super) fn stage_render_target(
        &mut self,
        viewport: Rect,
        scale: f64,
    ) -> Result<RenderTargetSize, RenderError> {
        let target = ValidatedPageRenderTarget::new(self.page_render_mode(), viewport, scale)?;
        if let Some(renderer) = self.peek_mut() {
            // A legacy whole replacement owns its own mode and configuration;
            // never reapply the pre-page target to an initialized replacement.
            renderer.configure_render_target(viewport, scale)
        } else {
            self.pending_target.set(Some(target));
            Ok(target.size())
        }
    }

    pub(super) fn last_frame(&self) -> Option<&RenderFrame> {
        self.peek().and_then(Renderer::last_frame)
    }

    pub(super) fn snapshot_revision(&self) -> u64 {
        self.peek().map_or(0, SkiaRenderer::snapshot_revision)
    }

    #[cfg(test)]
    pub(super) fn snapshot_ref(&self) -> Option<&RenderSnapshot> {
        self.peek().and_then(SkiaRenderer::snapshot_ref)
    }

    pub(super) fn backend_name(&self) -> &'static str {
        self.peek().map_or_else(
            || SkiaRenderer::configured_backend_name(self.mode.mode()),
            Renderer::backend_name,
        )
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn offscreen_text_provider(
        &mut self,
    ) -> Option<container_core::offscreen_text::Provider> {
        // Session construction precedes any page initialization or host hook.
        debug_assert!(self.renderer.get().is_none());
        self.pre_page_canvas.get_mut().offscreen_text_provider()
    }

    pub(super) fn commit_canvas(
        &mut self,
        frame: CanvasFrame,
    ) -> Result<RenderSnapshot, RenderError> {
        match self.renderer.get_mut() {
            Some(renderer) => renderer.commit_canvas(frame),
            None => self.pre_page_canvas.get_mut().commit(frame),
        }
    }

    pub(super) fn install_portable_text_font(
        &mut self,
        font: container_render_skia::PortableFontData,
    ) -> Result<container_render_skia::PortableFontIdentity, RenderError> {
        match self.renderer.get_mut() {
            Some(renderer) => renderer.install_portable_text_font(font),
            None => self
                .pre_page_canvas
                .get_mut()
                .install_portable_text_font(font),
        }
    }

    pub(super) fn canvas_snapshot(&self, id: &str) -> Option<RenderSnapshot> {
        if let Some(renderer) = self.peek() {
            return renderer.canvas_snapshot(id);
        }
        // Only the established snapshot clone occurs during this short move;
        // there are no callbacks, fallible early returns or external code.
        let canvas = self.pre_page_canvas.take();
        let snapshot = canvas.snapshot(id);
        self.pre_page_canvas.set(canvas);
        snapshot
    }
}

/// Page layout, retained repaint and host GPU contexts retain the concrete
/// renderer. Independent Canvas operations do not initialize that page object.
pub(super) struct SkiaPageBackend {
    pub(super) renderer: LazySkiaRenderer,
    pub(super) text_controls: crate::text_controls::TextControls,
    image_cache: images::ImageCache,
}

/// Native style validation completed before the session enters View/hooks.
/// Keep the exact immutable resource/target identity so an unrelated evaluated
/// document cannot accidentally consume another preflight's resolved styles.
pub(super) struct SkiaStylePreflight {
    styles: WxssIr,
    frame_id: u64,
    template_id: String,
    viewport: Rect,
    resources: RenderResources,
}

/// Original declaration-derived scene before inheritance, layout, transforms or
/// sampled overlays. Retained samples rerun the same resolver from these inputs.
#[derive(Clone, Debug)]
pub(super) struct RetainedAnimationScene {
    root: RenderNode,
    viewport: Rect,
    frame_id: u64,
    page_input: Option<BrowserPageInput>,
    resources: RenderResources,
    document: ViewDocument,
    buffer_urls: Arc<container_core::BufferUrlStore>,
}

struct PreparedManifestFrame {
    input_sites: Option<crate::text_controls::InputSites>,
    page_input: Option<BrowserPageInput>,
    resources: RenderResources,
    image_cache: images::ImageCache,
    document: ViewDocument,
    animations: Option<PreparedAnimations>,
    retained_animation_scene: Option<RetainedAnimationScene>,
}

/// Layout/resource candidate only. It grants no ready/input/geometry authority.
pub(super) struct PreparedSkiaFrame {
    frame: RenderFrame,
    manifest: Option<PreparedManifestFrame>,
}

impl PreparedSkiaFrame {
    pub(super) fn explicit(frame: RenderFrame) -> Self {
        Self {
            frame,
            manifest: None,
        }
    }

    pub(super) fn page_input(&self) -> Option<&BrowserPageInput> {
        self.manifest
            .as_ref()
            .and_then(|manifest| manifest.page_input.as_ref())
    }

    pub(super) fn set_page_input(&mut self, input: Option<BrowserPageInput>) {
        if let Some(manifest) = &mut self.manifest {
            manifest.page_input = input;
        }
    }

    pub(super) fn animations(&self) -> Option<&PreparedAnimations> {
        self.manifest
            .as_ref()
            .and_then(|manifest| manifest.animations.as_ref())
    }

    pub(super) fn frame(&self) -> &RenderFrame {
        &self.frame
    }

    /// The session's scroll coordinator may reconcile a candidate before
    /// acceptance; this never exposes a mutable accepted renderer frame.
    pub(super) fn frame_mut(&mut self) -> &mut RenderFrame {
        &mut self.frame
    }
}

pub(super) struct AcceptedManifestFrame {
    pub(super) page_input: Option<BrowserPageInput>,
    pub(super) resources: RenderResources,
    pub(super) document: ViewDocument,
    pub(super) animations: Option<PreparedAnimations>,
    pub(super) retained_animation_scene: Option<RetainedAnimationScene>,
}

/// The renderer accepted the exact prepared frame and its decoded cache.
/// This is not a presentation receipt; the session still owns proof publication
/// and the separate raster/external/native presentation/ready policy.
pub(super) struct AcceptedSkiaFrame {
    pub(super) frame_id: u64,
    pub(super) manifest: Option<AcceptedManifestFrame>,
    pub(super) retired_page: AcceptedPageFrame,
}

/// Settings-only branch for a page whose first ordinary scene is still
/// pending. Neither variant creates a page renderer or accepts an old scene.
pub(super) enum PreparedSkiaSettings<'a> {
    Initialized(PreparedRenderTarget<'a>),
    Lazy {
        slot: &'a mut Option<ValidatedPageRenderTarget>,
        target: ValidatedPageRenderTarget,
    },
}

impl PreparedSkiaSettings<'_> {
    pub(super) fn accept(self) {
        match self {
            Self::Initialized(target) => target.accept(),
            Self::Lazy { slot, target } => *slot = Some(target),
        }
    }
}

/// A genuine C2 page candidate with a disjoint decoded-cache install slot.
/// Its renderer mode determines whether pixels exist; export/GPU never force
/// a diagnostic CPU readback at this boundary.
pub(super) struct PreparedSkiaPage<'a> {
    picture: PreparedPageFrame<'a>,
    image_cache: &'a mut images::ImageCache,
    text_controls: &'a mut crate::text_controls::TextControls,
    manifest: PreparedManifestFrame,
}

pub(super) struct AcceptedSkiaPageRetirement {
    pub(super) picture: AcceptedPageFrame,
    _image_cache: Option<images::ImageCache>,
}

impl PreparedSkiaPage<'_> {
    pub(super) fn picture(&self) -> &PreparedPageFrame<'_> {
        &self.picture
    }

    pub(super) fn accept(self) -> (u64, AcceptedManifestFrame, AcceptedSkiaPageRetirement) {
        let frame_id = self.picture.frame().frame_id;
        let picture = self.picture.accept();
        let candidate = self.manifest;
        let old_cache = std::mem::replace(self.image_cache, candidate.image_cache);
        if let Some(sites) = candidate.input_sites {
            self.text_controls.accept_sites(sites);
        }
        let manifest = AcceptedManifestFrame {
            page_input: candidate.page_input,
            resources: candidate.resources,
            document: candidate.document,
            animations: candidate.animations,
            retained_animation_scene: candidate.retained_animation_scene,
        };
        (
            frame_id,
            manifest,
            AcceptedSkiaPageRetirement {
                picture,
                _image_cache: Some(old_cache),
            },
        )
    }
}

impl SkiaPageBackend {
    pub(super) fn prepare_dev_settings(
        &mut self,
        viewport: Rect,
        scale: f64,
    ) -> Result<PreparedSkiaSettings<'_>, BridgeError> {
        let mode = self.renderer.page_render_mode();
        if let Some(renderer) = self.renderer.renderer.get_mut() {
            renderer
                .prepare_render_target(viewport, scale)
                .map(PreparedSkiaSettings::Initialized)
                .map_err(render_bridge_error)
        } else {
            let target = ValidatedPageRenderTarget::new(mode, viewport, scale)
                .map_err(render_bridge_error)?;
            Ok(PreparedSkiaSettings::Lazy {
                slot: self.renderer.pending_target.get_mut(),
                target,
            })
        }
    }

    pub(super) fn prepare_dev_page(
        &mut self,
        prepared: PreparedSkiaFrame,
        scale: f64,
        canvas_bindings: CanvasPresentation,
    ) -> Result<PreparedSkiaPage<'_>, BridgeError> {
        let PreparedSkiaFrame { frame, manifest } = prepared;
        let manifest = manifest.ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::Render,
                "developer logical resize requires a manifest scene",
            )
        })?;
        let picture = canvas_bindings
            .prepare(
                self.renderer.ensure_mut(),
                frame,
                PageFrameTargetPolicy::Development { scale },
            )
            .map_err(render_bridge_error)?;
        Ok(PreparedSkiaPage {
            picture,
            image_cache: &mut self.image_cache,
            text_controls: &mut self.text_controls,
            manifest,
        })
    }

    pub(super) fn new(mode: PageRenderMode) -> Result<Self, SessionError> {
        Ok(Self {
            renderer: LazySkiaRenderer::new(mode)?,
            text_controls: Default::default(),
            image_cache: images::ImageCache::default(),
        })
    }

    pub(super) fn reset_manifest_resources(&mut self) {
        // Accepted frames retain their own Arcs; this only retires reusable
        // decodes for a manifest whose authorization has just been replaced.
        self.image_cache = images::ImageCache::default();
        self.text_controls = Default::default();
    }

    pub(super) fn preflight(
        manifest: &ContainerManifestV1,
        input: &ViewRenderInputs,
    ) -> Result<SkiaStylePreflight, BridgeError> {
        Ok(SkiaStylePreflight {
            styles: styles::resolve_render_styles(
                manifest,
                &input.style_roots,
                &input.resources,
                input.viewport,
            )?,
            frame_id: input.frame_id,
            template_id: input.template_id.clone(),
            viewport: input.viewport,
            resources: Arc::clone(&input.resources),
        })
    }

    pub(super) fn materialize(
        &mut self,
        manifest: &ContainerManifestV1,
        prepared: PreparedViewDocument,
        preflight: SkiaStylePreflight,
        scroll_enabled: bool,
    ) -> Result<PreparedSkiaFrame, BridgeError> {
        if prepared.input.frame_id != preflight.frame_id
            || prepared.input.template_id != preflight.template_id
            || prepared.input.viewport != preflight.viewport
            || !Arc::ptr_eq(&prepared.input.resources, &preflight.resources)
        {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "Skia document does not match its style/resource preflight",
            ));
        }
        let styles = &preflight.styles;
        let PreparedViewDocument {
            input,
            input_sites,
            document,
            buffer_urls,
            mut animations,
        } = prepared;
        let page_input = input.page_input;
        let viewport = input.viewport;
        let frame_id = input.frame_id;
        let blobs = input.resources;
        let template_id = input.template_id.as_str();
        // `page` is a real WXSS target even though it has no WXML source
        // element. Resolve it through the same cascade and paint boundary as
        // descendants, then supply the host viewport as its default extent.
        // Keeping the page out of WXML paths preserves event/key identities.
        let page_selector = WxssSelectorNode {
            tag: Some("page".into()),
            ..WxssSelectorNode::default()
        };
        let page_declarations =
            resolve_wxss_style_for_node_with_inline(styles, &page_selector, &[], &[]);
        let mut root = RenderNode::new(format!("page:{template_id}"), viewport);
        root.tag = Some("page".into());
        root.scroll_container = scroll_enabled;
        apply_render_declarations(&mut root, page_declarations, viewport);
        let root_style = root.style.as_mut().expect("resolved page layout");
        // The host supplies the default page border box. CSS content-box
        // dimensions must exclude its padding/borders; explicit page sizes
        // still follow the same box model as every other styled node.
        let default_content = root_style.content_box(viewport);
        let (default_width, default_height) = match root_style.box_sizing {
            BoxSizing::ContentBox => (default_content.width, default_content.height),
            BoxSizing::BorderBox => (viewport.width, viewport.height),
        };
        root_style.width.get_or_insert(default_width);
        root_style.height.get_or_insert(default_height);
        root.children = document::materialize_nodes(
            &document.nodes,
            styles,
            viewport,
            &[page_selector],
            &self.text_controls,
            &input_sites,
            page_input.as_ref().map(|input| input.page_id.0),
        )?;
        let raw_root = animations.as_ref().map(|_| root.clone());
        if let Some(animations) = &animations {
            // Retained sampled parent properties are the inheritance context
            // for newly requested child baselines. Keep the declaration scene
            // above pristine so later samples resolve that inheritance again.
            animation::overlay(&mut root, &animations.playback.styles)?;
        }
        let mut image_cache = self.image_cache.clone();
        let mut frame = self.resolve_scene(
            manifest,
            root,
            viewport,
            frame_id,
            &blobs,
            &document,
            &buffer_urls,
            &mut image_cache,
        )?;
        if let Some(animations) = &mut animations {
            let observations =
                animation::baselines(&frame.root, &animations.playback.baseline_requests)?;
            animations.playback.bind_baselines(&observations)?;
            let mut sampled_root = raw_root.as_ref().expect("animation raw scene").clone();
            animation::overlay(&mut sampled_root, &animations.playback.styles)?;
            frame = self.resolve_scene(
                manifest,
                sampled_root,
                viewport,
                frame_id,
                &blobs,
                &document,
                &buffer_urls,
                &mut image_cache,
            )?;
        }
        let retained_animation_scene = animations
            .as_ref()
            .filter(|animations| !animations.playback.styles.is_empty())
            .map(|_| RetainedAnimationScene {
                root: raw_root.expect("animation raw scene"),
                viewport,
                frame_id,
                page_input: page_input.clone(),
                resources: Arc::clone(&blobs),
                document: document.clone(),
                buffer_urls,
            });
        Ok(PreparedSkiaFrame {
            frame,
            manifest: Some(PreparedManifestFrame {
                input_sites: Some(input_sites),
                page_input,
                resources: blobs,
                image_cache,
                document,
                animations,
                retained_animation_scene,
            }),
        })
    }

    /// Prepare a numeric overlay against the exact retained declaration scene.
    /// No View inputs, expressions, component hooks or public styles are rebuilt.
    pub(super) fn prepare_animation_sample(
        &mut self,
        manifest: &ContainerManifestV1,
        retained: &RetainedAnimationScene,
        playback: crate::animation_playback::PreparedPlayback,
    ) -> Result<PreparedSkiaFrame, BridgeError> {
        if !playback.baseline_requests.is_empty() {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "retained animation samples cannot request new CSS baselines",
            ));
        }
        let mut root = retained.root.clone();
        animation::overlay(&mut root, &playback.styles)?;
        let mut image_cache = self.image_cache.clone();
        let frame = self.resolve_scene(
            manifest,
            root,
            retained.viewport,
            retained.frame_id,
            &retained.resources,
            &retained.document,
            &retained.buffer_urls,
            &mut image_cache,
        )?;
        Ok(PreparedSkiaFrame {
            frame,
            manifest: Some(PreparedManifestFrame {
                input_sites: None, // same retained declaration tree
                page_input: retained.page_input.clone(),
                resources: Arc::clone(&retained.resources),
                image_cache,
                document: retained.document.clone(),
                retained_animation_scene: Some(retained.clone()),
                animations: Some(PreparedAnimations {
                    bindings: None,
                    playback,
                }),
            }),
        })
    }

    /// The single CSS/layout/image pipeline for initial and retained scenes.
    /// ImageCache::prepare rechecks every lease even on an already decoded hit.
    #[allow(clippy::too_many_arguments)]
    fn resolve_scene(
        &mut self,
        manifest: &ContainerManifestV1,
        mut root: RenderNode,
        viewport: Rect,
        frame_id: u64,
        blobs: &RenderResources,
        document: &ViewDocument,
        buffer_urls: &container_core::BufferUrlStore,
        image_cache: &mut images::ImageCache,
    ) -> Result<RenderFrame, BridgeError> {
        resolve_render_color_inheritance(&mut root, None);
        style_compositing::resolve_tree(&mut root)?;
        style_visibility::resolve_tree(&mut root)?;
        style_text::resolve_tree(&mut root, viewport)?;
        style_flex::resolve_tree(&mut root, viewport)?;
        style_stacking::apply_tree(&mut root)?;
        let images = image_cache.prepare(manifest, blobs, &mut root, document, buffer_urls)?;
        let transforms = style_transforms::prepare_tree(&mut root, viewport)?;
        self.renderer
            .ensure_mut()
            .layout_tree(&mut root, viewport)
            .map_err(render_bridge_error)?;
        style_transforms::finish_tree(&mut root, transforms)?;
        Ok(RenderFrame {
            frame_id,
            viewport,
            root,
            images,
        })
    }

    pub(super) fn accept(
        &mut self,
        prepared: PreparedSkiaFrame,
    ) -> Result<AcceptedSkiaFrame, BridgeError> {
        self.accept_with_canvas_bindings(prepared, CanvasPresentation::default())
    }

    pub(super) fn accept_with_canvas_bindings(
        &mut self,
        prepared: PreparedSkiaFrame,
        bindings: CanvasPresentation,
    ) -> Result<AcceptedSkiaFrame, BridgeError> {
        let PreparedSkiaFrame { frame, manifest } = prepared;
        let frame_id = frame.frame_id;
        let retired_page = bindings
            .prepare(self.renderer.ensure_mut(), frame, PageFrameTargetPolicy::Legacy)
            .map_err(render_bridge_error)?
            .accept();
        // There is no fallible operation or user code between acceptance and
        // cache publication. Failed commit drops the entire cache candidate.
        if manifest.is_none() {
            self.text_controls.accept_sites(Default::default());
        }
        let manifest = manifest.map(|candidate| {
            if let Some(sites) = candidate.input_sites {
                self.text_controls.accept_sites(sites);
            }
            self.image_cache = candidate.image_cache;
            AcceptedManifestFrame {
                page_input: candidate.page_input,
                resources: candidate.resources,
                document: candidate.document,
                animations: candidate.animations,
                retained_animation_scene: candidate.retained_animation_scene,
            }
        });
        Ok(AcceptedSkiaFrame {
            frame_id,
            manifest,
            retired_page,
        })
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "../render_backend_tests.rs"]
mod tests;


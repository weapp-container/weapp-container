//! WebGL 属于微信原生层，普通视图的 z-index 不遮挡它。与另一画布交叠
//! 或需要祖先裁剪时才把原生像素交给 Skia；布局恢复后回到直接合成。
use super::*;
use container_render_skia::RenderNodeGeometry;

#[derive(Clone, Copy, PartialEq)]
enum Placement {
    Direct,
    Hidden,
    Bitmap,
}

#[derive(Clone, Copy)]
pub(super) struct GpuLayer {
    placement: Placement,
    area: Rect,
    initial_hidden: bool,
    background: u64,
    published: u64,
}

fn layout(
    nodes: &[RenderNodeGeometry<'_>],
    owner: &CanvasOwnerKey,
    layer: &mut GpuLayer,
) -> Option<Placement> {
    let i = nodes.iter().position(|n| {
        n.node.event_identity.as_deref() == Some(&owner.node_identity)
            && n.node.event_owner_scope_id == owner.scope_id
            && n.node.tag.as_deref() == Some("canvas")
    })?;
    let item = &nodes[i];
    let area = item.bounds;
    layer.area = area;
    // 显式 display 保留布局。首次挂载按实际可见尺寸创建原生表面；挂载后切换
    // hidden 只开关表面，不挤走相邻节点。非显式 display 的隐藏节点没有尺寸。
    let hidden = item
        .node
        .attributes
        .get("hidden")
        .is_some_and(|v| v.is_empty() || v.eq_ignore_ascii_case("true"));
    layer.initial_hidden &= hidden && item.displayed;
    if !item.displayed || (hidden && !layer.initial_hidden) || area.width <= 0. || area.height <= 0.
    {
        return Some(Placement::Hidden);
    }
    let mut parent = Some(i);
    while let Some(index) = parent {
        let p = &nodes[index];
        if p.node.visibility != container_render_skia::Visibility::Visible {
            return Some(Placement::Hidden);
        }
        if p.world_transform != Transform2D::IDENTITY
            || (index != i && p.node.opacity != 1.)
            || (p.node.scroll_container && p.parent.is_some())
            || (index != i
                && p.node
                    .style
                    .as_ref()
                    .is_some_and(|s| s.border_radius != [CornerRadius::ZERO; 4]))
            || p.node
                .computed_style
                .get("overflow")
                .is_some_and(|s| s != "visible")
        {
            return Some(Placement::Bitmap);
        }
        parent = p.parent;
    }
    // WebGL2 的页面观察者需要已物化的后备图像，不能把它提升到直通槽。
    if canvas_node_kind(item.node) == Some("webgl2") || !item.node.children.is_empty() {
        return Some(Placement::Bitmap);
    }
    for (index, n) in nodes.iter().enumerate() {
        if index == i || n.node.tag.as_deref() != Some("canvas") {
            continue;
        }
        // 同页多个 WebGL 接收器不能竞争唯一的直接合成位置，即使暂时隐藏。
        let b = n.bounds;
        if matches!(canvas_node_kind(n.node), Some("webgl" | "webgl2"))
            || (n.displayed
                && b.x < area.x + area.width
                && b.x + b.width > area.x
                && b.y < area.y + area.height
                && b.y + b.height > area.y)
        {
            return Some(Placement::Bitmap);
        }
    }
    Some(Placement::Direct)
}

impl GpuLayer {
    fn resolve(
        mut self,
        nodes: &[RenderNodeGeometry<'_>],
        owner: &CanvasOwnerKey,
    ) -> Result<Self, BridgeError> {
        self.placement =
            layout(nodes, owner, &mut self).ok_or_else(|| cancelled("missing GPU node"))?;
        Ok(self)
    }

    fn transition(
        self,
        context: &Context,
        nodes: &[RenderNodeGeometry<'_>],
        frame_id: u64,
        owner: &CanvasOwnerKey,
        changes: &mut Vec<(CanvasOwnerKey, Option<RenderSnapshot>)>,
    ) -> Result<Self, BridgeError> {
        let next = self.resolve(nodes, owner)?;
        if (self.placement == Placement::Bitmap) != (next.placement == Placement::Bitmap) {
            let pixels = (next.placement == Placement::Bitmap)
                .then(|| bitmap(context, frame_id))
                .transpose()?;
            changes.push((owner.clone(), pixels));
        }
        Ok(next)
    }
}

fn bitmap(context: &Context, frame_id: u64) -> Result<RenderSnapshot, BridgeError> {
    let (width, height, pixels) = context
        .native
        .as_ref()
        .ok_or_else(|| cancelled("retired GPU canvas"))?
        .read_page_bitmap()
        .map_err(BridgeError::invalid)?;
    Ok(RenderSnapshot {
        frame_id,
        width,
        height,
        stride: width * 4,
        format: "rgba8-premultiplied".into(),
        pixels,
    })
}

impl PreparedCanvasBindings {
    // 所有同页接收器共用一次几何投影。过渡在候选绑定中完成，失败不改动已发布状态。
    pub(super) fn with_layers(mut self, frame: &RenderFrame) -> Result<Self, BridgeError> {
        let mut nodes = None;
        for context in self.contexts.values_mut() {
            let (Some(owner), Some(layer)) = (&context.binding, context.layer) else {
                continue;
            };
            if self.presentation.keys.contains(owner) {
                let projected = nodes.get_or_insert_with(|| frame.node_geometries());
                context.layer = Some(layer.transition(
                    context,
                    projected,
                    frame.frame_id,
                    owner,
                    &mut self.presentation.transitions,
                )?);
            }
        }
        Ok(self)
    }
}

impl OwnedCanvasState {
    pub(super) fn retire_replaced_gpu_layer(&mut self, owner: &CanvasOwnerKey) {
        for context in self.contexts.values_mut() {
            if context.layer.is_some() && context.binding.as_ref() == Some(owner) {
                context.layer = None;
            }
        }
    }
}

impl Session {
    // 每个接收器独立持有原生表面。能否占用唯一的直通槽由当前布局决定。
    pub(super) fn gpu_layer_enabled(&self, declaration: &Declaration) -> bool {
        let supported_engine = match self.config.engine {
            EngineKind::Quickjs => true,
            EngineKind::V8 => cfg!(feature = "v8-native"),
        };
        matches!(declaration.node_kind, Some("webgl" | "webgl2"))
            && declaration.browser.is_none()
            && !self.manifest.is_game()
            && !MetalPreview::active()
            && supported_engine
            && container_core::native_webgl::env_gpu_enabled()
            && container_core::native_webgl::env_composite_enabled()
            && self.page_render_mode() == PageRenderMode::Raster
            && !self.dev_raster_presentation_required()
            && self.has_current_skia_scene()
            && self
                .app_service
                .pages()
                .current()
                .is_some_and(|p| p.id.0 == declaration.key.page_id)
            && self
                .renderer_if_initialized()
                .and_then(SkiaRenderer::snapshot_ref)
                .is_some()
    }

    pub(crate) fn commit_scrolled_canvas_frame(
        &mut self,
        frame: RenderFrame,
    ) -> Result<(), BridgeError> {
        let page = self.app_service.pages().current().map(|p| p.id.0);
        let mut nodes = None;
        let mut placements = Vec::new();
        let mut changes = Vec::new();
        for ctx in self.owned_canvases.contexts.values_mut() {
            let (Some(owner), Some(layer)) = (&ctx.binding, ctx.layer) else {
                continue;
            };
            if Some(owner.page_id) == page {
                let projected = nodes.get_or_insert_with(|| frame.node_geometries());
                let next = layer.transition(ctx, projected, frame.frame_id, owner, &mut changes)?;
                placements.push((&mut ctx.layer, next));
            }
        }
        let renderer = self.skia_backend.renderer.ensure_mut();
        let retired = if changes.is_empty() {
            renderer
                .commit_retained_page_frame(frame)
                .map_err(render_bridge_error)?;
            None
        } else {
            Some(
                renderer
                    .prepare_retained_webgl_layers(frame, changes)
                    .map_err(render_bridge_error)?
                    .accept(),
            )
        };
        for (slot, next) in placements {
            *slot = Some(next);
        }
        drop(retired);
        Ok(())
    }

    fn compose_layer(
        &self,
        id: u64,
        area: Rect,
        base: &RenderSnapshot,
        revision: u64,
        capture: bool,
    ) -> Result<Option<Vec<u8>>, BridgeError> {
        let viewport = self
            .renderer_if_initialized()
            .and_then(SkiaRenderer::last_frame)
            .ok_or_else(|| cancelled("missing GPU layout"))?
            .viewport;
        let sx = base.width as f32 / viewport.width;
        let sy = base.height as f32 / viewport.height;
        let rect = [
            (area.x - viewport.x) * sx,
            (area.y - viewport.y) * sy,
            area.width * sx,
            area.height * sy,
            0.,
            0.,
        ];
        match self.config.engine {
            EngineKind::Quickjs => self
                .quickjs_engine
                .as_ref()
                .ok_or_else(|| cancelled("retired GPU engine"))?
                .compose_webgl(
                    id,
                    [base.width, base.height],
                    &base.pixels,
                    revision,
                    rect,
                    capture,
                )
                .map_err(BridgeError::invalid),
            #[cfg(feature = "v8-native")]
            EngineKind::V8 => self
                .v8_engine
                .as_ref()
                .ok_or_else(|| cancelled("retired GPU engine"))?
                .compose_webgl(
                    id,
                    [base.width, base.height],
                    &base.pixels,
                    revision,
                    rect,
                    capture,
                )
                .map_err(BridgeError::invalid),
            #[cfg(not(feature = "v8-native"))]
            EngineKind::V8 => Err(cancelled("unsupported GPU engine")),
        }
    }
    pub(super) fn submit_gpu_layer(
        &mut self,
        id: u64,
        owner: &CanvasOwnerKey,
        payload: &Map<String, Value>,
    ) -> Result<(u32, u32, Option<container_render_skia::AcceptedPageFrame>), BridgeError> {
        if payload.get("reserve") != Some(&Value::Bool(false))
            || !payload
                .get("commands")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
            || payload.contains_key("bitmaps")
        {
            return Err(BridgeError::invalid(
                "expected a GPU layer frame without bitmap commands",
            ));
        }
        let dimension = |field: &str| {
            payload
                .get(field)
                .and_then(Value::as_u64)
                .filter(|v| (1..=2048).contains(v))
                .map(|v| v as u32)
                .ok_or_else(|| BridgeError::invalid("invalid GPU extent"))
        };
        let width = dimension("width")?;
        let height = dimension("height")?;
        let revision = self.render_revision();
        let context = self
            .owned_canvases
            .contexts
            .get(&id)
            .ok_or_else(|| cancelled("retired GPU canvas"))?;
        let frame = self
            .renderer_if_initialized()
            .and_then(SkiaRenderer::last_frame)
            .ok_or_else(|| cancelled("missing GPU layout"))?;
        let layer = match context.layer {
            Some(layer) => layer,
            None => GpuLayer {
                placement: Placement::Hidden,
                area: frame.viewport,
                initial_hidden: true,
                background: 0,
                published: 0,
            }
            .resolve(&frame.node_geometries(), owner)?,
        };
        let placement = layer.placement;
        let background = context
            .layer
            .filter(|old| old.placement == Placement::Direct && old.published == revision)
            .map_or(revision, |old| old.background);
        let retired = if placement == Placement::Bitmap {
            let pixels = bitmap(context, frame.frame_id)?;
            Some(
                self.skia_backend
                    .renderer
                    .ensure_mut()
                    .prepare_webgl_layer_repaint(owner, pixels)
                    .map_err(render_bridge_error)?
                    .accept(),
            )
        } else {
            if placement == Placement::Direct {
                let base = self
                    .renderer_if_initialized()
                    .and_then(SkiaRenderer::snapshot_ref)
                    .ok_or_else(|| cancelled("missing page underlay"))?;
                self.compose_layer(id, layer.area, base, background, false)?;
            }
            self.skia_backend
                .renderer
                .ensure_mut()
                .publish_canvas_layer(owner)
                .map_err(render_bridge_error)?;
            None
        };
        let published = self.render_revision();
        self.owned_canvases
            .contexts
            .get_mut(&id)
            .expect("validated context")
            .layer = Some(GpuLayer {
            background,
            published,
            ..layer
        });
        Ok((width, height, retired))
    }

    fn active_layer(&self) -> Option<(u64, GpuLayer)> {
        let page = self.app_service.pages().current()?.id.0;
        self.owned_canvases
            .contexts
            .iter()
            .find_map(|(&id, context)| {
                let key = context.binding.as_ref()?;
                let layer = context.layer?;
                (key.page_id == page
                    && layer.placement == Placement::Direct
                    && self.has_current_skia_scene())
                .then_some((id, layer))
            })
    }
    pub(crate) fn has_gpu_layer(&self) -> bool {
        self.active_layer().is_some()
    }
    pub(crate) fn capture_gpu_layer(&self) -> Option<RenderSnapshot> {
        let base = self.renderer_if_initialized()?.snapshot_ref()?;
        self.composite_snapshot(base).ok()
    }

    pub(crate) fn composite_snapshot(
        &self,
        base: &RenderSnapshot,
    ) -> Result<RenderSnapshot, container_render_skia::RenderError> {
        use container_render_skia::RenderError;
        let (id, layer) = self
            .active_layer()
            .ok_or(RenderError::Unsupported("missing GPU layer"))?;
        let revision = self.render_revision();
        let background = if layer.published == revision {
            layer.background
        } else {
            revision
        };
        let pixels = self
            .compose_layer(id, layer.area, base, background, true)
            .map_err(|error| RenderError::InvalidCanvas(error.message))?
            .ok_or(RenderError::Unsupported("GPU layer capture failed"))?;
        Ok(RenderSnapshot {
            frame_id: base.frame_id,
            width: base.width,
            height: base.height,
            stride: base.stride,
            format: base.format.clone(),
            pixels,
        })
    }
}

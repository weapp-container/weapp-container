//! 仅为单个不受遮挡的矩形或统一圆角画布开启纹理合成；其他布局保留位图回放。
use super::*;

pub(super) struct GpuLayer {
    owner: CanvasOwnerKey,
    id: u64,
    background: u64,
    published: u64,
}

impl OwnedCanvasState {
    pub(super) fn take_retired_gpu_layer(&mut self) -> Option<GpuLayer> {
        self.gpu_layer.take_if(|layer| {
            self.contexts
                .get(&layer.id)
                .and_then(|ctx| ctx.binding.as_ref())
                != Some(&layer.owner)
        })
    }

    pub(super) fn retire_replaced_gpu_layer(&mut self, owner: &CanvasOwnerKey) {
        if self
            .gpu_layer
            .as_ref()
            .is_some_and(|layer| layer.owner == *owner)
        {
            self.gpu_layer = None;
        }
    }
}

impl Session {
    pub(super) fn gpu_layer_enabled(&self, declaration: &Declaration) -> bool {
        declaration.node_kind == Some("webgl")
            && declaration.browser.is_none()
            && !self.manifest.is_game()
            && !MetalPreview::active()
            && container_core::native_webgl::env_gpu_enabled()
            && container_core::native_webgl::env_composite_enabled()
    }

    pub(super) fn gpu_layer_rect(&self, owner: &CanvasOwnerKey) -> Option<[f32; 6]> {
        let supported_engine = match self.config.engine {
            EngineKind::Quickjs => true,
            #[cfg(feature = "v8-native")]
            EngineKind::V8 => true,
            #[cfg(not(feature = "v8-native"))]
            EngineKind::V8 => false,
        };
        if self.page_render_mode() != PageRenderMode::Raster
            || self.dev_raster_presentation_required()
            || !supported_engine
            || !self.has_current_skia_scene()
            || self.app_service.pages().current()?.id.0 != owner.page_id
        {
            return None;
        }
        let renderer = self.renderer_if_initialized()?;
        let frame = renderer.last_frame()?;
        let base = renderer.snapshot_ref()?;
        let nodes = frame.node_geometries();
        let i = nodes
            .iter()
            .position(|n| n.node.event_identity.as_deref() == Some(&owner.node_identity))?;
        let item = &nodes[i];
        let area = item.bounds;
        let radius = item
            .node
            .style
            .as_ref()
            .map_or(CornerRadius::ZERO, |s| s.border_radius[0]);
        if !item.displayed
            || area.width <= 0.
            || area.height <= 0.
            || !item.node.children.is_empty()
            || item.node.image.is_some()
            || !radius.x.is_finite()
            || !radius.y.is_finite()
            || radius.x < 0.
            || radius.y < 0.
        {
            return None;
        }
        let mut parent = Some(i);
        while let Some(index) = parent {
            let p = &nodes[index];
            let allowed = if index == i {
                radius
            } else {
                CornerRadius::ZERO
            };
            if p.world_transform != container_render_skia::Transform2D::IDENTITY
                || p.node.opacity != 1.0
                || p.node.visibility != container_render_skia::Visibility::Visible
                || (p.node.scroll_container && p.parent.is_some())
                || p.node
                    .style
                    .as_ref()
                    .is_some_and(|s| s.border_radius != [allowed; 4])
                || p.node
                    .computed_style
                    .get("overflow")
                    .is_some_and(|s| s != "visible")
            {
                return None;
            }
            parent = p.parent;
        }
        for (index, n) in nodes.iter().enumerate() {
            if index == i || !n.displayed {
                continue;
            }
            if n.node.tag.as_deref() == Some("canvas") {
                return None;
            }
            let b = n.bounds;
            if (index > i || n.node.z_index > 0)
                && b.x < area.x + area.width
                && b.x + b.width > area.x
                && b.y < area.y + area.height
                && b.y + b.height > area.y
            {
                return None;
            }
        }
        let sx = base.width as f32 / frame.viewport.width;
        let sy = base.height as f32 / frame.viewport.height;
        // 与 Skia 一致：相邻圆角重叠时两轴按同一比例缩小，再映射到页面像素。
        let (rx, ry) = if radius.x > 0. && radius.y > 0. {
            let x = f64::from(radius.x);
            let y = f64::from(radius.y);
            let scale = 1.0_f64
                .min(f64::from(area.width) / (2. * x))
                .min(f64::from(area.height) / (2. * y));
            ((x * scale) as f32 * sx, (y * scale) as f32 * sy)
        } else {
            (0., 0.)
        };
        Some([
            (area.x - frame.viewport.x) * sx,
            (area.y - frame.viewport.y) * sy,
            area.width * sx,
            area.height * sy,
            rx,
            ry,
        ])
    }
    fn compose_layer(
        &self,
        id: u64,
        key: &CanvasOwnerKey,
        revision: u64,
        capture: bool,
    ) -> Result<Option<Vec<u8>>, BridgeError> {
        let rect = self
            .gpu_layer_rect(key)
            .ok_or_else(|| cancelled("unsupported GPU layer layout"))?;
        let base = self
            .renderer_if_initialized()
            .and_then(SkiaRenderer::snapshot_ref)
            .ok_or_else(|| cancelled("missing page underlay"))?;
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
        owner: CanvasOwnerKey,
        payload: &Map<String, Value>,
    ) -> Result<(u32, u32), BridgeError> {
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
        let background = self
            .owned_canvases
            .gpu_layer
            .as_ref()
            .filter(|old| old.id == id && old.published == revision)
            .map_or(revision, |old| old.background);
        self.compose_layer(id, &owner, background, false)?;
        self.skia_backend
            .renderer
            .ensure_mut()
            .publish_canvas_layer(&owner)
            .map_err(render_bridge_error)?;
        self.owned_canvases.gpu_layer = Some(GpuLayer {
            owner,
            id,
            background,
            published: self.render_revision(),
        });
        Ok((width, height))
    }
    fn active_layer(&self) -> Option<&GpuLayer> {
        let layer = self.owned_canvases.gpu_layer.as_ref()?;
        let current = self
            .owned_canvases
            .contexts
            .get(&layer.id)?
            .binding
            .as_ref()?;
        (current == &layer.owner
            && self.app_service.pages().current()?.id.0 == current.page_id
            && self.has_current_skia_scene())
        .then_some(layer)
    }
    pub(crate) fn has_gpu_layer(&self) -> bool {
        self.active_layer().is_some()
    }
    pub(crate) fn capture_gpu_layer(&self) -> Option<RenderSnapshot> {
        let layer = self.active_layer()?;
        let revision = self.render_revision();
        let background = if layer.published == revision {
            layer.background
        } else {
            revision
        };
        let base = self.renderer_if_initialized()?.snapshot_ref()?;
        let pixels = self
            .compose_layer(layer.id, &layer.owner, background, true)
            .ok()??;
        Some(RenderSnapshot {
            frame_id: base.frame_id,
            width: base.width,
            height: base.height,
            stride: base.stride,
            format: base.format.clone(),
            pixels,
        })
    }
}

//! Trusted Canvas owners publish immutable resources through ordinary image paint.
//! Ownership keys are supplied by the runtime, never decoded from a RenderFrame.
use super::*;
use std::collections::BTreeSet;

const PREFIX: &str = "weapp-owned-canvas:";
pub const MAX_OWNED_CANVASES: usize = 256;
pub const MAX_OWNED_CANVAS_BYTES: usize = 64 * 1024 * 1024;
const MAX_OWNER_ID_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CanvasOwnerKey {
    pub page_id: u64,
    pub page_incarnation: u64,
    pub scope_id: Option<String>,
    pub scope_incarnation: Option<u64>,
    pub node_identity: String,
    pub node_generation: u64,
}

impl CanvasOwnerKey {
    pub(super) fn validate(&self) -> Result<(), RenderError> {
        if self.page_id == 0
            || self.page_incarnation == 0
            || self.node_generation == 0
            || self.node_identity.is_empty()
            || self.node_identity.len() > MAX_OWNER_ID_BYTES
            || self.scope_id.is_some() != self.scope_incarnation.is_some()
            || self.scope_incarnation == Some(0)
            || self
                .scope_id
                .as_ref()
                .is_some_and(|scope| scope.is_empty() || scope.len() > MAX_OWNER_ID_BYTES)
        {
            return Err(RenderError::InvalidCanvas(
                "invalid owned canvas key".into(),
            ));
        }
        Ok(())
    }
}

pub(super) struct OwnedCanvasSurface {
    pub(super) history: Vec<CanvasCommand>,
    pub(super) bitmaps: BTreeMap<u32, Arc<canvas_image::DecodedBitmap>>,
    pub(super) batch_starts: Vec<usize>,
    pub(super) snapshot: RenderSnapshot,
    pub(super) image: Option<Arc<ImageResource>>,
    pub(super) retained_bytes: usize,
}

impl OwnedCanvasSurface {
    pub(super) fn redraw_history(&self, frame: &CanvasFrame) -> Option<Vec<CanvasCommand>> {
        let start = self.batch_starts.last().copied().unwrap_or(0);
        redraw_history(
            &self.history[start..],
            &frame.commands,
            frame.width,
            frame.height,
        )
    }
}

fn full_clear(command: &CanvasCommand, width: u32, height: u32) -> bool {
    command.op == "clearRect" && exact_args(command, [0., 0., f64::from(width), f64::from(height)])
}

fn redraw_history(
    history: &[CanvasCommand],
    next: &[CanvasCommand],
    width: u32,
    height: u32,
) -> Option<Vec<CanvasCommand>> {
    let mut commands = next.iter();
    let mut resets_path = false;
    loop {
        let command = commands.next()?;
        match command.op.as_str() {
            "save" | "restore" => {}
            "beginPath" => resets_path = true,
            "setTransform" if exact_args(command, [1., 0., 0., 1., 0., 0.]) => {}
            _ if full_clear(command, width, height) => break,
            _ => return None,
        }
    }
    // Pixel writes (including drawImage) vanish after a full clear. Unscoped
    // paint settings and the current path survive, even across save/restore.
    // Do not compact when an inherited transform or clip may limit the clear.
    let mut paint = BTreeMap::new();
    let mut depth = 0usize;
    let mut path_start = 0;
    let mut path_end = 0;
    for (index, command) in history.iter().enumerate() {
        match command.op.as_str() {
            "save" => depth += 1,
            "restore" => depth = depth.saturating_sub(1),
            "beginPath" => {
                path_start = index;
                path_end = 0;
            }
            op if changes_path(op) => path_end = index + 1,
            _ if depth != 0 => {}
            "clearRect" | "fillRect" | "strokeRect" | "fillText" | "strokeText" | "fill"
            | "stroke" | "drawImage" => {}
            "setTransform" if exact_args(command, [1., 0., 0., 1., 0., 0.]) => {}
            op if op.starts_with("set") && op != "setTransform" && is_path_independent(op) => {
                paint.insert(op, command);
            }
            _ => return None,
        }
    }
    if depth != 0 {
        return None;
    }
    let mut path: Vec<_> = paint.into_values().cloned().collect();
    if path_end == 0
        || resets_path
        || commands
            .find(|command| !is_path_independent(&command.op))
            .is_some_and(|command| command.op == "beginPath")
    {
        return Some(path);
    }
    // Retain the transforms that construct this path, but not any discarded
    // pixels, styling or clipping. Restore saves open at its last vertex.
    for (index, command) in history[..path_end].iter().enumerate() {
        let keep = match command.op.as_str() {
            "save" => {
                depth += 1;
                true
            }
            "restore" => {
                depth = depth.saturating_sub(1);
                true
            }
            "setTransform" | "transform" | "translate" | "scale" | "rotate" => true,
            op => index >= path_start && (op == "beginPath" || changes_path(op)),
        };
        if keep {
            path.push(command.clone());
        }
    }
    path.extend((0..depth).map(|_| CanvasCommand {
        op: "restore".into(),
        args: Vec::new(),
    }));
    Some(path)
}

fn changes_path(op: &str) -> bool {
    matches!(
        op,
        "closePath"
            | "moveTo"
            | "lineTo"
            | "quadraticCurveTo"
            | "bezierCurveTo"
            | "arc"
            | "arcTo"
            | "rect"
    )
}

fn exact_args<const N: usize>(command: &CanvasCommand, expected: [f64; N]) -> bool {
    command.args.len() == N
        && command
            .args
            .iter()
            .zip(expected)
            .all(|(arg, value)| arg.as_f64() == Some(value))
}

// An explicit allowlist: an unfamiliar command may observe or alter the path.
fn is_path_independent(op: &str) -> bool {
    matches!(
        op,
        "save"
            | "restore"
            | "setTransform"
            | "transform"
            | "translate"
            | "scale"
            | "rotate"
            | "setFillStyle"
            | "setStrokeStyle"
            | "setLineWidth"
            | "setLineDash"
            | "setLineCap"
            | "setLineJoin"
            | "setMiterLimit"
            | "setGlobalAlpha"
            | "setGlobalCompositeOperation"
            | "setImageSmoothing"
            | "setFontSize"
            | "setTextAlign"
            | "setTextBaseline"
            | "drawImage"
            | "fillRect"
            | "strokeRect"
            | "clearRect"
            | "fillText"
            | "strokeText"
    )
}

pub(super) type OwnedCanvasSurfaces = BTreeMap<CanvasOwnerKey, Arc<OwnedCanvasSurface>>;

/// Owns complete replacement maps so accept only moves fields and never
/// allocates a BTreeMap node or drops the former surface in a joint publisher.
pub(super) struct PreparedOwnedCanvasUpdate {
    // 只有单条客体绘制请求需要回送对应表面的快照。
    pub(super) owner: Option<CanvasOwnerKey>,
    pub(super) surfaces: OwnedCanvasSurfaces,
}
impl PreparedOwnedCanvasUpdate {
    pub(super) fn snapshot(&self) -> Option<&RenderSnapshot> {
        self.surfaces.get(self.owner.as_ref()?).map(|s| &s.snapshot)
    }
}

/// Bound retained pixel and replay allocations, including JSON container
/// storage. The command-wire budget alone undercounts small JSON values.
pub(super) fn retained_bytes(
    owner: &CanvasOwnerKey,
    history: &[CanvasCommand],
    history_capacity: usize,
    boundaries_capacity: usize,
    pixel_bytes: usize,
) -> Result<usize, RenderError> {
    fn add(total: &mut usize, bytes: usize) -> Result<(), RenderError> {
        *total = total
            .checked_add(bytes)
            .ok_or(RenderError::PixelBufferOverflow)?;
        Ok(())
    }
    fn values(total: &mut usize, value: &Value) -> Result<(), RenderError> {
        match value {
            Value::String(text) => add(total, text.capacity())?,
            Value::Array(items) => {
                add(
                    total,
                    items
                        .capacity()
                        .checked_mul(std::mem::size_of::<Value>())
                        .ok_or(RenderError::PixelBufferOverflow)?,
                )?;
                for item in items {
                    values(total, item)?;
                }
            }
            Value::Object(items) => {
                // A conservative per-entry charge also covers partially full
                // BTreeMap nodes, their pointers and allocator metadata.
                add(
                    total,
                    items
                        .len()
                        .checked_mul(1024)
                        .ok_or(RenderError::PixelBufferOverflow)?,
                )?;
                for (key, value) in items {
                    add(total, key.capacity())?;
                    values(total, value)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut total = pixel_bytes
        .checked_mul(2)
        .ok_or(RenderError::PixelBufferOverflow)?;
    add(
        &mut total,
        std::mem::size_of::<OwnedCanvasSurface>() + std::mem::size_of::<CanvasOwnerKey>() + 1024,
    )?;
    add(&mut total, owner.node_identity.capacity())?;
    if let Some(scope) = &owner.scope_id {
        add(&mut total, scope.capacity())?;
    }
    add(
        &mut total,
        history_capacity
            .checked_mul(std::mem::size_of::<CanvasCommand>())
            .ok_or(RenderError::PixelBufferOverflow)?,
    )?;
    add(
        &mut total,
        boundaries_capacity
            .checked_mul(std::mem::size_of::<usize>())
            .ok_or(RenderError::PixelBufferOverflow)?,
    )?;
    for command in history {
        add(&mut total, command.op.capacity())?;
        add(
            &mut total,
            command
                .args
                .capacity()
                .checked_mul(std::mem::size_of::<Value>())
                .ok_or(RenderError::PixelBufferOverflow)?,
        )?;
        for value in &command.args {
            values(&mut total, value)?;
        }
    }
    Ok(total)
}

pub(super) fn image_from_snapshot(
    snapshot: &RenderSnapshot,
) -> Result<Option<Arc<ImageResource>>, RenderError> {
    if snapshot.width == 0 || snapshot.height == 0 {
        return Ok(None);
    }
    if snapshot.format != "rgba8-premultiplied"
        || snapshot.stride
            != snapshot
                .width
                .checked_mul(4)
                .ok_or(RenderError::PixelBufferOverflow)?
    {
        return Err(RenderError::InvalidCanvas(
            "owned canvas snapshot must be tightly packed premultiplied RGBA8".into(),
        ));
    }
    let mut pixels = snapshot.pixels.clone();
    for rgba in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(rgba[3]);
        for channel in &mut rgba[..3] {
            *channel = (u32::from(*channel) * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
    let image = ImageResource {
        width: snapshot.width,
        height: snapshot.height,
        pixels,
    };
    image.validate()?;
    Ok(Some(Arc::new(image)))
}

fn remove_attached(node: &mut RenderNode) {
    if node
        .image
        .as_ref()
        .is_some_and(|image| image.resource.starts_with(PREFIX))
    {
        node.image = None;
    }
    for child in &mut node.children {
        remove_attached(child);
    }
}

pub(super) fn attach(
    frame: &mut RenderFrame,
    bindings: &[CanvasOwnerKey],
    surfaces: &OwnedCanvasSurfaces,
) -> Result<(), RenderError> {
    if bindings.len() > MAX_OWNED_CANVASES {
        return Err(RenderError::InvalidCanvas(
            "owned canvas binding count exceeded".into(),
        ));
    }
    let mut identities = BTreeSet::new();
    for binding in bindings {
        binding.validate()?;
        if !identities.insert(binding.node_identity.as_str()) {
            return Err(RenderError::InvalidCanvas(
                "duplicate owned canvas node binding".into(),
            ));
        }
    }
    remove_attached(&mut frame.root);
    frame.images.retain(|id, _| !id.starts_with(PREFIX));
    fn visit(
        node: &mut RenderNode,
        bindings: &[CanvasOwnerKey],
        surfaces: &OwnedCanvasSurfaces,
        images: &mut BTreeMap<String, Arc<ImageResource>>,
        found: &mut BTreeSet<String>,
    ) -> Result<(), RenderError> {
        if let Some(binding) = bindings
            .iter()
            .find(|binding| node.event_identity.as_deref() == Some(binding.node_identity.as_str()))
        {
            if node.tag.as_deref() != Some("canvas")
                || node.event_owner_scope_id != binding.scope_id
                || !found.insert(binding.node_identity.clone())
            {
                return Err(RenderError::InvalidCanvas(
                    "owned canvas binding does not match exact canvas node and scope".into(),
                ));
            }
            // Canvas content never inherits a caller-supplied image reference.
            node.image = None;
            if let Some(image) = surfaces
                .get(binding)
                .and_then(|surface| surface.image.as_ref())
            {
                let resource = format!("{PREFIX}{}", found.len());
                node.image = Some(RenderImage {
                    resource: resource.clone(),
                    mode: ImageMode::ScaleToFill,
                });
                images.insert(resource, image.clone());
            }
        }
        for child in &mut node.children {
            visit(child, bindings, surfaces, images, found)?;
        }
        Ok(())
    }
    let mut found = BTreeSet::new();
    visit(
        &mut frame.root,
        bindings,
        surfaces,
        &mut frame.images,
        &mut found,
    )?;
    if found.len() != bindings.len() {
        return Err(RenderError::InvalidCanvas(
            "owned canvas binding target missing".into(),
        ));
    }
    Ok(())
}

impl SkiaRenderer {
    /// 原生图层沿用当前页面背景；外部纹理提交成功后才推进呈现版本。
    pub fn publish_canvas_layer(&mut self, owner: &CanvasOwnerKey) -> Result<(), RenderError> {
        if !self.canvas_bindings.contains(owner) || self.snapshot_ref().is_none() {
            return Err(RenderError::InvalidCanvas("retired GPU canvas".into()));
        }
        self.software_fallback.snapshot_revision = self
            .snapshot_revision()
            .checked_add(1)
            .ok_or_else(|| RenderError::InvalidCanvas("GPU revision overflow".into()))?;
        Ok(())
    }

    /// 布局变更可同时卸下和挂回多个 WebGL 表面。先移除所有被替换的旧表面，
    /// 再按最终保留量计费；任何失败都不会发布中间状态。
    pub fn prepare_page_with_webgl_layers(
        &mut self,
        frame: RenderFrame,
        policy: PageFrameTargetPolicy,
        bindings: Vec<CanvasOwnerKey>,
        updates: impl AsRef<[(CanvasOwnerKey, Option<RenderSnapshot>)]>
            + IntoIterator<Item = (CanvasOwnerKey, Option<RenderSnapshot>)>,
    ) -> Result<PreparedPageFrame<'_>, RenderError> {
        let changes = updates.as_ref();
        if changes.is_empty() {
            return self.prepare_page_frame_with_canvas_bindings(frame, policy, bindings);
        }
        let mut surfaces = self.canvas.owned.clone();
        for (index, (owner, _)) in changes.iter().enumerate() {
            owner.validate()?;
            if !bindings.contains(owner)
                || changes[..index].iter().any(|(earlier, _)| earlier == owner)
            {
                return Err(RenderError::InvalidCanvas(
                    "invalid WebGL layer binding".into(),
                ));
            }
            surfaces.remove(owner);
        }
        let mut bytes = surfaces.values().map(|s| s.retained_bytes).sum::<usize>();
        for (owner, pixels) in updates {
            let Some(snapshot) = pixels else { continue };
            let retained_bytes = retained_bytes(&owner, &[], 0, 0, snapshot.pixels.capacity())?;
            bytes = bytes
                .checked_add(retained_bytes)
                .filter(|n| *n <= MAX_OWNED_CANVAS_BYTES)
                .ok_or_else(|| {
                    RenderError::InvalidCanvas("owned canvas total byte budget exceeded".into())
                })?;
            let image = image_from_snapshot(&snapshot)?;
            surfaces.insert(
                owner,
                Arc::new(OwnedCanvasSurface {
                    history: Vec::new(),
                    bitmaps: BTreeMap::new(),
                    batch_starts: Vec::new(),
                    snapshot,
                    image,
                    retained_bytes,
                }),
            );
        }
        self.prepare_page_frame_with_owned_update(
            frame,
            policy,
            bindings,
            Some(PreparedOwnedCanvasUpdate {
                owner: None,
                surfaces,
            }),
        )
    }

    /// WebGL 位图重绘不重建页面绑定；单画布提交复用同一个事务。
    pub fn prepare_webgl_layer_repaint(
        &mut self,
        owner: &CanvasOwnerKey,
        snapshot: RenderSnapshot,
    ) -> Result<PreparedPageFrame<'_>, RenderError> {
        let frame = self
            .last_frame()
            .cloned()
            .ok_or(RenderError::Unsupported("owned-canvas-without-page"))?;
        self.prepare_retained_webgl_layers(frame, [(owner.clone(), Some(snapshot))])
    }

    /// 滚动只改变几何，不重新申请页面绑定，也不采用新的组件数据。
    pub fn prepare_retained_webgl_layers(
        &mut self,
        frame: RenderFrame,
        updates: impl AsRef<[(CanvasOwnerKey, Option<RenderSnapshot>)]>
            + IntoIterator<Item = (CanvasOwnerKey, Option<RenderSnapshot>)>,
    ) -> Result<PreparedPageFrame<'_>, RenderError> {
        self.prepare_page_with_webgl_layers(
            frame,
            PageFrameTargetPolicy::Legacy,
            self.canvas_bindings.clone(),
            updates,
        )
    }

    pub fn commit_retained_page_frame(&mut self, frame: RenderFrame) -> Result<(), RenderError> {
        let bindings = self.canvas_bindings.clone();
        drop(
            self.prepare_page_frame_with_canvas_bindings(
                frame,
                PageFrameTargetPolicy::Legacy,
                bindings,
            )?
            .accept(),
        );
        Ok(())
    }

    pub fn owned_canvas_snapshot(&self, owner: &CanvasOwnerKey) -> Option<RenderSnapshot> {
        self.canvas
            .owned
            .get(owner)
            .map(|surface| surface.snapshot.clone())
    }

    pub fn prepare_owned_canvas_draw(
        &mut self,
        owner: &CanvasOwnerKey,
        frame: CanvasFrame,
    ) -> Result<PreparedPageFrame<'_>, RenderError> {
        self.prepare_owned_canvas_draw_with(owner, frame, CanvasService::prepare_owned_update)
    }

    /// 提交页面节点的 Canvas2D 绘图；保留模式会延续上次提交的像素和上下文。
    /// 设置画布像素尺寸时使用 `reserve=false`，重置像素、路径和绘图状态。
    /// 节点绘图当前不接受图像源。
    pub fn prepare_owned_canvas_node_draw(
        &mut self,
        owner: &CanvasOwnerKey,
        frame: CanvasFrame,
    ) -> Result<PreparedPageFrame<'_>, RenderError> {
        self.prepare_owned_canvas_draw_with(owner, frame, CanvasService::prepare_owned_node_update)
    }

    /// 提交页面 WebGL 颜色缓冲区，只允许当前帧随附的位图，不查找其他画布。
    pub fn prepare_owned_canvas_webgl_draw(
        &mut self,
        owner: &CanvasOwnerKey,
        frame: CanvasFrame,
    ) -> Result<PreparedPageFrame<'_>, RenderError> {
        self.prepare_owned_canvas_draw_with(owner, frame, CanvasService::prepare_owned_webgl_update)
    }

    fn prepare_owned_canvas_draw_with(
        &mut self,
        owner: &CanvasOwnerKey,
        frame: CanvasFrame,
        prepare: fn(
            &mut CanvasService,
            &CanvasOwnerKey,
            CanvasFrame,
        ) -> Result<PreparedOwnedCanvasUpdate, RenderError>,
    ) -> Result<PreparedPageFrame<'_>, RenderError> {
        if !self.canvas_bindings.contains(owner) {
            return Err(RenderError::InvalidCanvas(
                "owned canvas binding is retired or not accepted".into(),
            ));
        }
        let retained = self
            .last_frame()
            .cloned()
            .ok_or(RenderError::Unsupported("owned-canvas-without-page"))?;
        let update = prepare(&mut self.canvas, owner, frame)?;
        let bindings = self.canvas_bindings.clone();
        self.prepare_page_frame_with_owned_update(
            retained,
            PageFrameTargetPolicy::Legacy,
            bindings,
            Some(update),
        )
    }

    /// Retire authorization and future attachment by exact runtime-owned keys.
    /// Previously captured frames retain their immutable resource allocations.
    pub fn retire_owned_canvases(&mut self, active: &BTreeSet<CanvasOwnerKey>) {
        self.canvas.owned.retain(|owner, _| active.contains(owner));
        self.canvas_bindings.retain(|owner| active.contains(owner));
    }
}

#[cfg(test)]
#[path = "owned_canvas_tests.rs"]
mod tests;

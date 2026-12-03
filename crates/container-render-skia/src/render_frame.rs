#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RenderFrame {
    pub frame_id: u64,
    pub viewport: Rect,
    pub root: RenderNode,
    /// One decoded resource per id, shared by all references and frame clones.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<String, Arc<ImageResource>>,
}

// The paint plan is derived from the accepted tree, never trusted from an
// incoming frame. Keeping it on the wire binds every presenter to the same
// phases without duplicating CSS context sorting in JavaScript.
impl Serialize for RenderFrame {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.serialize_frame(serializer, true)
    }
}

impl RenderFrame {
    /// Frame metadata with byte ranges into a separate tightly packed image lane.
    /// Pixel bytes never become JSON numbers or per-byte JavaScript properties.
    pub fn binary_metadata_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        struct Metadata<'a>(&'a RenderFrame);
        impl Serialize for Metadata<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.serialize_frame(serializer, false)
            }
        }
        serde_json::to_vec(&Metadata(self))
    }

    fn serialize_frame<S: serde::Serializer>(
        &self,
        serializer: S,
        pixels: bool,
    ) -> Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap, SerializeStruct};
        struct ImageRanges<'a>(&'a BTreeMap<String, Arc<ImageResource>>);
        impl Serialize for ImageRanges<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(self.0.len()))?;
                let mut offset = 0usize;
                for (id, image) in self.0 {
                    #[derive(Serialize)]
                    struct Range {
                        width: u32,
                        height: u32,
                        offset: usize,
                        length: usize,
                    }
                    map.serialize_entry(
                        id,
                        &Range {
                            width: image.width,
                            height: image.height,
                            offset,
                            length: image.pixels.len(),
                        },
                    )?;
                    offset += image.pixels.len();
                }
                map.end()
            }
        }
        paint::validate_budget(&self.root).map_err(serde::ser::Error::custom)?;
        paint::validate_mode(&self.root).map_err(serde::ser::Error::custom)?;
        let css = self.root.style.is_some_and(|style| style.flow.is_some());
        let fields = 3 + usize::from(!self.images.is_empty()) + usize::from(css);
        let mut frame = serializer.serialize_struct("RenderFrame", fields)?;
        frame.serialize_field("frame_id", &self.frame_id)?;
        frame.serialize_field("viewport", &self.viewport)?;
        frame.serialize_field("root", &self.root)?;
        if !self.images.is_empty() {
            if pixels {
                frame.serialize_field("images", &self.images)?;
            } else {
                frame.serialize_field("images", &ImageRanges(&self.images))?;
            }
        }
        if css {
            frame.serialize_field(
                "paintPlan",
                &paint::PaintPlan::new_validated(&self.root).wire(),
            )?;
        }
        frame.end()
    }
}

/// A node's geometry in the committed frame's viewport coordinate space.
///
/// Entries borrow the frame and retain document order. The parent index lets
/// consumers choose their own ancestor clipping rules without repeating the
/// transform walk. `displayed` accounts for inherited `display: none`, while
/// transparent nodes still have layout geometry.
#[derive(Debug, Clone, Copy)]
pub struct RenderNodeGeometry<'a> {
    pub node: &'a RenderNode,
    pub bounds: Rect,
    /// Paint-space matrix, including ancestor scroll translations but excluding
    /// this node's descendant scroll translation. Also resolves input vectors.
    pub world_transform: Transform2D,
    pub parent: Option<usize>,
    pub displayed: bool,
}

/// Exact paint-space clipping metadata for an embedded native component.
/// The host must apply the axis/radius mask in this local coordinate space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeComponentClip {
    pub bounds: Rect,
    pub transform: Transform2D,
    pub radii: [CornerRadius; 4],
    pub clip_x: bool,
    pub clip_y: bool,
}

#[derive(Debug)]
pub struct NativeComponentPresentation<'a> {
    pub node: &'a RenderNode,
    pub world_bounds: Rect,
    pub transform: Transform2D,
    pub clips: Vec<NativeComponentClip>,
    pub paint_order: usize,
    pub opacity: f32,
    pub visible: bool,
}

/// A host-consumable image produced by the last committed frame.
///
/// Pixels are tightly packed, premultiplied RGBA8 in row-major order.  The
/// snapshot is deliberately independent of a platform surface handle so the
/// same batch can be consumed by CanvasKit, a desktop window, or a mobile
/// surface bridge without crossing the FFI boundary per node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderSnapshot {
    pub frame_id: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: String,
    pub pixels: Vec<u8>,
}

/// Physical page raster target, independent from logical layout and device DPR.
/// The development presenter keeps one RGBA frame within a 16 MiB budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderTargetSize {
    pub width: u32,
    pub height: u32,
}

impl RenderTargetSize {
    pub const MAX_SIDE: u32 = 4096;
    pub const MAX_BYTES: usize = 16 * 1024 * 1024;

    pub fn for_viewport(viewport: Rect, scale: f64) -> Result<Self, RenderError> {
        viewport_surface_layout(viewport, i32::MAX as u32)?;
        if !scale.is_finite() || scale <= 0.0 {
            return Err(RenderError::InvalidRenderTarget);
        }
        let width = (f64::from(viewport.width) * scale).ceil();
        let height = (f64::from(viewport.height) * scale).ceil();
        if width > f64::from(Self::MAX_SIDE) || height > f64::from(Self::MAX_SIDE) {
            return Err(RenderError::RenderTargetBudgetExceeded);
        }
        let target = Self {
            width: width as u32,
            height: height as u32,
        };
        let (_, bytes) = rgba_buffer_layout(target.width, target.height)?;
        if bytes > Self::MAX_BYTES {
            return Err(RenderError::RenderTargetBudgetExceeded);
        }
        Ok(target)
    }
}

/// One batched `CanvasRenderingContext2D` submission.
///
/// A canvas draw is deliberately kept separate from the page `RenderFrame`:
/// canvas has its own persistent bitmap and the `reserve` flag controls
/// whether the previous command history is retained.  Hosts consume the
/// resulting [`RenderSnapshot`] through the same RGBA8 handoff used by page
/// frames, so no FFI boundary is crossed per canvas command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasFrame {
    pub frame_id: u64,
    pub canvas_id: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub reserve: bool,
    pub commands: Vec<CanvasCommand>,
    /// Straight RGBA bitmaps referenced by `drawImage` commands in this batch.
    /// Empty for vector-only frames. Ids stay valid for later `reserve` replays
    /// once the canvas service has accepted the batch.
    #[serde(default)]
    pub(crate) bitmaps: Vec<canvas_image::DecodedBitmap>,
}

/// JSON representation of one 2D command emitted by the JS facade.  Keeping
/// arguments as JSON preserves the bridge wire format while the renderer
/// validates numeric arity and finite values before replaying the command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanvasCommand {
    pub op: String,
    #[serde(default)]
    pub args: Vec<Value>,
}

const DEFAULT_CANVAS_WIDTH: u32 = 300;
const DEFAULT_CANVAS_HEIGHT: u32 = 150;

impl CanvasFrame {
    /// Decode the payload produced by `wx.canvas.draw`.  Width and height are
    /// optional in the bridge because a WXML canvas normally obtains them from
    /// layout; callers pass the dimensions of an existing surface as the
    /// fallback.  A fresh canvas follows the HTML/微信 default of 300x150.
    pub fn from_payload(
        payload: &Map<String, Value>,
        frame_id: u64,
        fallback_size: Option<(u32, u32)>,
    ) -> Result<Self, RenderError> {
        let canvas_id = payload
            .get("canvasId")
            .or_else(|| payload.get("canvas_id"))
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| RenderError::InvalidCanvas("canvasId is required".into()))?
            .to_owned();
        let (fallback_width, fallback_height) =
            fallback_size.unwrap_or((DEFAULT_CANVAS_WIDTH, DEFAULT_CANVAS_HEIGHT));
        let width = canvas_dimension(payload, "width", "canvasWidth", fallback_width)?;
        let height = canvas_dimension(payload, "height", "canvasHeight", fallback_height)?;
        let commands = payload
            .get("commands")
            .and_then(Value::as_array)
            .ok_or_else(|| RenderError::InvalidCanvas("commands must be an array".into()))?
            .iter()
            .map(CanvasCommand::from_value)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            frame_id,
            canvas_id,
            width,
            height,
            reserve: payload
                .get("reserve")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            commands,
            bitmaps: canvas_image::parse_bitmap_list(payload.get("bitmaps"))?,
        })
    }
}

impl CanvasCommand {
    pub fn from_value(value: &Value) -> Result<Self, RenderError> {
        let object = value
            .as_object()
            .ok_or_else(|| RenderError::InvalidCanvas("canvas command must be an object".into()))?;
        let op = object
            .get("op")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| RenderError::InvalidCanvas("canvas command requires op".into()))?
            .to_owned();
        let args = object
            .get("args")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                RenderError::InvalidCanvas(format!("canvas command {op} requires args"))
            })?
            .clone();
        if !canvas_command_is_known(&op) {
            return Err(RenderError::UnsupportedCanvasCommand(op));
        }
        if !canvas_command_is_supported(&op) {
            return Err(RenderError::UnsupportedCanvasCommand(op));
        }
        Ok(Self { op, args })
    }
}

/// Commands accepted by the JS facade.  This is intentionally shared by the
/// renderer and host/provider validation so a newly added command cannot be
/// reported as successful before it has a replay implementation.
pub fn canvas_command_is_known(op: &str) -> bool {
    matches!(
        op,
        "setFillStyle"
            | "setStrokeStyle"
            | "setLineWidth"
            | "setGlobalAlpha"
            | "setFontSize"
            | "setLineDash"
            | "setLineCap"
            | "setLineJoin"
            | "setMiterLimit"
            | "setShadow"
            | "setTextAlign"
            | "setTextBaseline"
            | "fillRect"
            | "strokeRect"
            | "clearRect"
            | "beginPath"
            | "closePath"
            | "moveTo"
            | "lineTo"
            | "arc"
            | "arcTo"
            | "rect"
            | "fill"
            | "stroke"
            | "fillText"
            | "strokeText"
            | "drawImage"
            | "setGlobalCompositeOperation"
            | "setImageSmoothing"
            | "save"
            | "restore"
            | "translate"
            | "rotate"
            | "scale"
            | "setTransform"
            | "transform"
            | "clip"
            | "quadraticCurveTo"
            | "bezierCurveTo"
    )
}

/// Commands for which the portable software replay has deterministic
/// semantics.  Known-but-unimplemented commands remain in the protocol list so
/// the JS facade can preserve the command stream, but submission fails
/// explicitly instead of silently dropping pixels.
pub fn canvas_command_is_supported(op: &str) -> bool {
    matches!(
        op,
        "setFillStyle"
            | "setStrokeStyle"
            | "setLineWidth"
            | "setGlobalAlpha"
            | "setFontSize"
            | "setLineDash"
            | "setLineCap"
            | "setLineJoin"
            | "setMiterLimit"
            | "setTextAlign"
            | "setTextBaseline"
            | "fillRect"
            | "strokeRect"
            | "clearRect"
            | "beginPath"
            | "closePath"
            | "moveTo"
            | "lineTo"
            | "arc"
            | "arcTo"
            | "rect"
            | "fill"
            | "stroke"
            | "fillText"
            | "strokeText"
            | "drawImage"
            | "setGlobalCompositeOperation"
            | "setImageSmoothing"
            | "save"
            | "restore"
            | "translate"
            | "rotate"
            | "scale"
            | "setTransform"
            | "transform"
            | "clip"
            | "quadraticCurveTo"
            | "bezierCurveTo"
    )
}

fn canvas_dimension(
    payload: &Map<String, Value>,
    key: &str,
    alias: &str,
    fallback: u32,
) -> Result<u32, RenderError> {
    let value = payload.get(key).or_else(|| payload.get(alias));
    let Some(value) = value else {
        return Ok(fallback);
    };
    let value = value.as_f64().ok_or_else(|| {
        RenderError::InvalidCanvas(format!("canvas {key} must be a finite number"))
    })?;
    if !value.is_finite() || value < 0.0 || value > f64::from(u32::MAX) {
        return Err(RenderError::InvalidCanvas(format!(
            "canvas {key} must be between 0 and {}",
            u32::MAX
        )));
    }
    Ok(value.ceil() as u32)
}

impl RenderFrame {
    /// Project native-layer metadata from the accepted paint plan. This shares
    /// clipping and stacking with rasterization rather than approximating them
    /// through an independent host traversal of CSS fields.
    pub fn native_component_presentations(&self) -> Vec<NativeComponentPresentation<'_>> {
        let plan = paint::PaintPlan::new(&self.root);
        let mut order = vec![0; plan.nodes.len()];
        for (position, command) in plan.commands.iter().enumerate() {
            if command.op == paint::Op::Content {
                order[command.node] = position;
            }
        }
        plan.nodes
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let node = entry.node;
                if !matches!(
                    node.tag.as_deref(),
                    Some("camera" | "video" | "audio" | "map" | "live-player" | "live-pusher")
                ) && !(node.tag.as_deref() == Some("button")
                    && node.attributes.get("open-type").map(String::as_str)
                        == Some("getPhoneNumber"))
                {
                    return None;
                }
                let corners = [
                    (node.bounds.x, node.bounds.y),
                    (node.bounds.x + node.bounds.width, node.bounds.y),
                    (node.bounds.x, node.bounds.y + node.bounds.height),
                    (
                        node.bounds.x + node.bounds.width,
                        node.bounds.y + node.bounds.height,
                    ),
                ]
                .map(|point| entry.transform.apply(point));
                let left = corners
                    .iter()
                    .map(|point| point.0)
                    .fold(f32::INFINITY, f32::min);
                let top = corners
                    .iter()
                    .map(|point| point.1)
                    .fold(f32::INFINITY, f32::min);
                let right = corners
                    .iter()
                    .map(|point| point.0)
                    .fold(f32::NEG_INFINITY, f32::max);
                let bottom = corners
                    .iter()
                    .map(|point| point.1)
                    .fold(f32::NEG_INFINITY, f32::max);
                let mut opacity = node.opacity;
                let mut parent = entry.parent;
                while let Some(index) = parent {
                    opacity *= plan.nodes[index].node.opacity;
                    parent = plan.nodes[index].parent;
                }
                let mut clips = vec![NativeComponentClip {
                    bounds: self.viewport,
                    transform: Transform2D::IDENTITY,
                    radii: [CornerRadius::ZERO; 4],
                    clip_x: true,
                    clip_y: true,
                }];
                clips.extend(plan.clips(index).map(|world| NativeComponentClip {
                    bounds: world.clip.bounds,
                    transform: world.transform,
                    radii: world.clip.radii,
                    clip_x: world.clip.clip_x,
                    clip_y: world.clip.clip_y,
                }));
                Some(NativeComponentPresentation {
                    node,
                    world_bounds: Rect {
                        x: left,
                        y: top,
                        width: right - left,
                        height: bottom - top,
                    },
                    transform: entry.transform,
                    clips,
                    paint_order: order[index],
                    opacity,
                    visible: entry.displayed
                        && entry.paint_active
                        && opacity > 0.0
                        && node.visibility == Visibility::Visible,
                })
            })
            .collect()
    }

    /// Capture every node's world-space axis-aligned bounding rectangle in one
    /// preorder walk, using the same transform origins and matrix composition
    /// as painting and hit testing. Rectangles are intentionally not clipped
    /// against the viewport or ancestors: non-native intersection observers
    /// can use direct rectangle intersections, while native observers may
    /// follow `parent` to apply their ancestor rules. Explicit scroll containers
    /// translate descendants using the same fixed viewport as paint and hits.
    pub fn node_geometries(&self) -> Vec<RenderNodeGeometry<'_>> {
        let typed_layout = self.root.style.is_some_and(|style| style.flow.is_some());
        paint::PaintPlan::spatial(&self.root)
            .nodes
            .into_iter()
            .map(|entry| {
                let node = entry.node;
                let transform = entry.transform;
                let displayed = entry.displayed;
                let corners = [
                    (node.bounds.x, node.bounds.y),
                    (node.bounds.x + node.bounds.width, node.bounds.y),
                    (node.bounds.x, node.bounds.y + node.bounds.height),
                    (
                        node.bounds.x + node.bounds.width,
                        node.bounds.y + node.bounds.height,
                    ),
                ]
                .map(|point| transform.apply(point));
                let left = corners
                    .iter()
                    .map(|point| point.0)
                    .fold(f32::INFINITY, f32::min);
                let right = corners
                    .iter()
                    .map(|point| point.0)
                    .fold(f32::NEG_INFINITY, f32::max);
                let top = corners
                    .iter()
                    .map(|point| point.1)
                    .fold(f32::INFINITY, f32::min);
                let bottom = corners
                    .iter()
                    .map(|point| point.1)
                    .fold(f32::NEG_INFINITY, f32::max);
                RenderNodeGeometry {
                    node,
                    bounds: if typed_layout && !displayed {
                        Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 0.0,
                            height: 0.0,
                        }
                    } else {
                        Rect {
                            x: left,
                            y: top,
                            width: right - left,
                            height: bottom - top,
                        }
                    },
                    world_transform: transform,
                    parent: entry.parent,
                    displayed,
                }
            })
            .collect()
    }

    /// Query the committed frame in tree order. `all = false` returns at most
    /// one node, matching `SelectorQuery.select`; `all = true` mirrors
    /// `selectAll`.  Geometry is read from the same frame submitted to the
    /// renderer, so the result cannot observe a half-applied view update.
    pub fn query<'a>(
        &'a self,
        selector: &str,
        all: bool,
    ) -> Result<Vec<&'a RenderNode>, SelectorError> {
        self.query_scoped(selector, all, None)
    }

    /// Query a concrete component host scope (or a legacy synthetic
    /// `data-sim-scope` root). Managed scopes respect declaration ownership,
    /// including slot content and nested component boundaries.
    pub fn query_scoped<'a>(
        &'a self,
        selector: &str,
        all: bool,
        scope_id: Option<&str>,
    ) -> Result<Vec<&'a RenderNode>, SelectorError> {
        let selector = CompiledSelectorList::parse(selector)?;
        Ok(query_selector(
            &RenderSelectorTree { root: &self.root },
            &selector,
            all,
            scope_id,
        ))
    }
}


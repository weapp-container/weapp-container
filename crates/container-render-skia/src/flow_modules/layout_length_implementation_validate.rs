impl LayoutLength {
    fn validate(self, auto: bool, negative: bool) -> Result<(), RenderError> {
        match self {
            Self::Auto if auto => Ok(()),
            Self::Px(value) | Self::Percent(value)
                if value.is_finite() && (negative || value >= 0.0) =>
            {
                Ok(())
            }
            _ => Err(RenderError::InvalidFlowStyle),
        }
    }

    fn dimension(self) -> ts::Dimension {
        match self {
            Self::Auto => ts::Dimension::AUTO,
            Self::Px(value) => ts::Dimension::length(value),
            Self::Percent(value) => ts::Dimension::percent(value),
        }
    }

    fn optional(self) -> ts::LengthPercentageAuto {
        match self {
            Self::Auto => ts::LengthPercentageAuto::AUTO,
            Self::Px(value) => ts::LengthPercentageAuto::length(value),
            Self::Percent(value) => ts::LengthPercentageAuto::percent(value),
        }
    }

    fn required(self) -> ts::LengthPercentage {
        match self {
            Self::Px(value) => ts::LengthPercentage::length(value),
            Self::Percent(value) => ts::LengthPercentage::percent(value),
            Self::Auto => unreachable!("flow validation rejects auto padding/gaps"),
        }
    }

    fn resolve(self, reference: f32) -> Option<f32> {
        match self {
            Self::Auto => None,
            Self::Px(value) => Some(value),
            Self::Percent(value) => Some(value * reference),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlowEdges {
    pub top: LayoutLength,
    pub right: LayoutLength,
    pub bottom: LayoutLength,
    pub left: LayoutLength,
}

impl FlowEdges {
    pub const ZERO: Self = Self {
        top: LayoutLength::Px(0.0),
        right: LayoutLength::Px(0.0),
        bottom: LayoutLength::Px(0.0),
        left: LayoutLength::Px(0.0),
    };
    pub const AUTO: Self = Self {
        top: LayoutLength::Auto,
        right: LayoutLength::Auto,
        bottom: LayoutLength::Auto,
        left: LayoutLength::Auto,
    };

    fn validate(self, auto: bool, negative: bool) -> Result<(), RenderError> {
        for length in [self.top, self.right, self.bottom, self.left] {
            length.validate(auto, negative)?;
        }
        Ok(())
    }

    fn optional(self) -> tg::Rect<ts::LengthPercentageAuto> {
        tg::Rect {
            top: self.top.optional(),
            right: self.right.optional(),
            bottom: self.bottom.optional(),
            left: self.left.optional(),
        }
    }

    fn required(self) -> tg::Rect<ts::LengthPercentage> {
        tg::Rect {
            top: self.top.required(),
            right: self.right.required(),
            bottom: self.bottom.required(),
            left: self.left.required(),
        }
    }
}

impl Default for FlowEdges {
    fn default() -> Self {
        Self::ZERO
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum FlexWrap {
    #[default]
    NoWrap,
    Wrap,
    WrapReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlignItems {
    Normal,
    Start,
    End,
    FlexStart,
    FlexEnd,
    SelfStart,
    SelfEnd,
    Center,
    Baseline,
    Stretch,
}

impl AlignItems {
    fn taffy(self) -> ts::AlignItems {
        match self {
            Self::Normal => ts::AlignItems::NORMAL,
            Self::Start => ts::AlignItems::START,
            Self::End => ts::AlignItems::END,
            Self::FlexStart => ts::AlignItems::FLEX_START,
            Self::FlexEnd => ts::AlignItems::FLEX_END,
            Self::SelfStart => ts::AlignItems::SELF_START,
            Self::SelfEnd => ts::AlignItems::SELF_END,
            Self::Center => ts::AlignItems::CENTER,
            Self::Baseline => ts::AlignItems::BASELINE,
            Self::Stretch => ts::AlignItems::STRETCH,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlignContent {
    Normal,
    Start,
    End,
    FlexStart,
    FlexEnd,
    Center,
    Stretch,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

impl AlignContent {
    fn taffy(self) -> ts::AlignContent {
        match self {
            Self::Normal => ts::AlignContent::NORMAL,
            Self::Start => ts::AlignContent::START,
            Self::End => ts::AlignContent::END,
            Self::FlexStart => ts::AlignContent::FLEX_START,
            Self::FlexEnd => ts::AlignContent::FLEX_END,
            Self::Center => ts::AlignContent::CENTER,
            Self::Stretch => ts::AlignContent::STRETCH,
            Self::SpaceBetween => ts::AlignContent::SPACE_BETWEEN,
            Self::SpaceAround => ts::AlignContent::SPACE_AROUND,
            Self::SpaceEvenly => ts::AlignContent::SPACE_EVENLY,
        }
    }
}

pub type JustifyContent = AlignContent;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FlowStyle {
    pub context: FormattingContext,
    /// Ordinal group for a direct in-flow child of a Flex formatting context.
    /// It changes solver and paint order, never document/event tree identity.
    #[serde(default, skip_serializing_if = "is_zero_order")]
    pub order: i32,
    pub width: LayoutLength,
    pub height: LayoutLength,
    /// Intrinsic content width / height. The solver applies this only to an
    /// automatic axis, after percentages and Flex allocation are resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<f32>,
    pub min_width: LayoutLength,
    pub min_height: LayoutLength,
    pub max_width: LayoutLength,
    pub max_height: LayoutLength,
    pub margin: FlowEdges,
    pub padding: FlowEdges,
    pub inset: FlowEdges,
    pub row_gap: LayoutLength,
    pub column_gap: LayoutLength,
    pub flex_basis: LayoutLength,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub wrap: FlexWrap,
    pub justify_content: Option<JustifyContent>,
    pub align_items: Option<AlignItems>,
    pub align_self: Option<AlignItems>,
    pub align_content: Option<AlignContent>,
}

fn is_zero_order(value: &i32) -> bool {
    *value == 0
}

impl Default for FlowStyle {
    fn default() -> Self {
        Self {
            context: FormattingContext::Block,
            order: 0,
            width: LayoutLength::Auto,
            height: LayoutLength::Auto,
            aspect_ratio: None,
            min_width: LayoutLength::Auto,
            min_height: LayoutLength::Auto,
            max_width: LayoutLength::Auto,
            max_height: LayoutLength::Auto,
            margin: FlowEdges::ZERO,
            padding: FlowEdges::ZERO,
            inset: FlowEdges::AUTO,
            row_gap: LayoutLength::Px(0.0),
            column_gap: LayoutLength::Px(0.0),
            flex_basis: LayoutLength::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            wrap: FlexWrap::NoWrap,
            justify_content: None,
            align_items: None,
            align_self: None,
            align_content: None,
        }
    }
}

impl FlowStyle {
    pub fn validate(self) -> Result<(), RenderError> {
        for length in [
            self.width,
            self.height,
            self.min_width,
            self.min_height,
            self.max_width,
            self.max_height,
            self.flex_basis,
        ] {
            length.validate(true, false)?;
        }
        self.margin.validate(true, true)?;
        self.padding.validate(false, false)?;
        self.inset.validate(true, true)?;
        self.row_gap.validate(false, false)?;
        self.column_gap.validate(false, false)?;
        if ![self.flex_grow, self.flex_shrink]
            .into_iter()
            .all(|value| value.is_finite() && value >= 0.0)
        {
            return Err(RenderError::InvalidFlowStyle);
        }
        if self
            .aspect_ratio
            .is_some_and(|ratio| !ratio.is_finite() || ratio <= 0.0)
        {
            return Err(RenderError::InvalidFlowStyle);
        }
        Ok(())
    }
}

struct TextContext {
    text: String,
    style: TextStyle,
    font: crate::text::PageFont,
    replaced_image: Option<ReplacedImageContext>,
}

/// Replaced content derives its automatic axis from the content-box axis
/// actually allocated by the parent. Generic preferred aspect-ratio transfer
/// eagerly freezes that axis from authored dimensions before Flex allocation.
#[derive(Clone, Copy)]
enum ReplacedImageContext {
    WidthFix(f32),
    HeightFix(f32),
}

impl ReplacedImageContext {
    fn new(node: &RenderNode, flow: FlowStyle) -> Option<Self> {
        let ratio = flow.aspect_ratio?;
        match node.image.as_ref()?.mode {
            crate::ImageMode::WidthFix if flow.height == LayoutLength::Auto => {
                Some(Self::WidthFix(ratio))
            }
            crate::ImageMode::HeightFix if flow.width == LayoutLength::Auto => {
                Some(Self::HeightFix(ratio))
            }
            _ => None,
        }
    }

    fn measure(self, available: tg::Size<ts::AvailableSpace>) -> tg::Size<f32> {
        let definite = |space| match space {
            ts::AvailableSpace::Definite(value) => value.max(0.0),
            _ => 0.0,
        };
        // compute_leaf_layout has already removed padding and borders from
        // available space. Applying the ratio to known_dimensions instead
        // would incorrectly include those insets for border-box producers.
        match self {
            Self::WidthFix(ratio) => {
                let width = definite(available.width);
                tg::Size {
                    width,
                    height: width / ratio,
                }
            }
            Self::HeightFix(ratio) => {
                let height = definite(available.height);
                tg::Size {
                    width: height * ratio,
                    height,
                }
            }
        }
    }
}

struct BuiltNode {
    id: NodeId,
    children: Vec<BuiltNode>,
    /// A frame producer can put text and child boxes on the same node. Such
    /// text gets a private anonymous solver box without altering render/event
    /// identity or public child order.
    text_box: Option<NodeId>,
}

fn taffy_error(error: taffy::TaffyError) -> RenderError {
    RenderError::FlowLayout(error.to_string())
}

fn overflow(node: &RenderNode, axis: &str) -> ts::Overflow {
    let value = node
        .computed_style
        .get(&format!("overflow-{axis}"))
        .or_else(|| node.computed_style.get("overflow"))
        .map(String::as_str)
        .unwrap_or("visible");
    match value {
        "hidden" => ts::Overflow::Hidden,
        "clip" => ts::Overflow::Clip,
        // Taffy models auto and scroll identically for sizing; whether a
        // scrollbar is actually painted remains a host/surface decision.
        "scroll" | "auto" => ts::Overflow::Scroll,
        _ => ts::Overflow::Visible,
    }
}

fn solver_style(node: &RenderNode, root: bool, viewport: Rect) -> ts::Style {
    let old = node.style.unwrap_or_default();
    let flow = old.flow.unwrap_or_else(|| FlowStyle {
        width: old
            .width
            .map(LayoutLength::Px)
            .unwrap_or(LayoutLength::Auto),
        height: old
            .height
            .map(LayoutLength::Px)
            .unwrap_or(LayoutLength::Auto),
        ..FlowStyle::default()
    });
    let border = old.border_insets();
    let mut style = ts::Style {
        item_is_replaced: node.image.is_some(),
        display: if old.display == DisplayMode::None {
            ts::Display::None
        } else {
            match flow.context {
                FormattingContext::Block => ts::Display::Block,
                FormattingContext::Flex => ts::Display::Flex,
            }
        },
        box_sizing: match old.box_sizing {
            BoxSizing::ContentBox => ts::BoxSizing::ContentBox,
            BoxSizing::BorderBox => ts::BoxSizing::BorderBox,
        },
        position: match old.position {
            // Taffy's positioned nodes establish absolute containing blocks.
            // A CSS transform does so independently of position:static. Use
            // relative only inside the solver, with zero offsets below, and
            // retain the authored Static mode in the shared render tree.
            PositionMode::Static if old.transform.is_some() => ts::Position::Relative,
            PositionMode::Static => ts::Position::Static,
            PositionMode::Relative => ts::Position::Relative,
            PositionMode::Absolute => ts::Position::Absolute,
            PositionMode::Fixed => ts::Position::Fixed,
        },
        inset: if old.position == PositionMode::Static && old.transform.is_some() {
            FlowEdges::ZERO.optional()
        } else {
            flow.inset.optional()
        },
        size: tg::Size {
            width: flow.width.dimension(),
            height: flow.height.dimension(),
        },
        aspect_ratio: if ReplacedImageContext::new(node, flow).is_some() {
            None
        } else {
            flow.aspect_ratio
        },
        min_size: tg::Size {
            width: flow.min_width.optional(),
            height: flow.min_height.optional(),
        },
        max_size: tg::Size {
            width: flow.max_width.optional(),
            height: flow.max_height.optional(),
        },
        margin: flow.margin.optional(),
        padding: flow.padding.required(),
        border: tg::Rect {
            top: ts::LengthPercentage::length(border.top),
            right: ts::LengthPercentage::length(border.right),
            bottom: ts::LengthPercentage::length(border.bottom),
            left: ts::LengthPercentage::length(border.left),
        },
        overflow: tg::Point {
            x: overflow(node, "x"),
            y: overflow(node, "y"),
        },
        flex_direction: match old.direction {
            FlexDirection::Row => ts::FlexDirection::Row,
            FlexDirection::RowReverse => ts::FlexDirection::RowReverse,
            FlexDirection::Column => ts::FlexDirection::Column,
            FlexDirection::ColumnReverse => ts::FlexDirection::ColumnReverse,
        },
        flex_wrap: match flow.wrap {
            FlexWrap::NoWrap => ts::FlexWrap::NoWrap,
            FlexWrap::Wrap => ts::FlexWrap::Wrap,
            FlexWrap::WrapReverse => ts::FlexWrap::WrapReverse,
        },
        flex_grow: flow.flex_grow,
        flex_shrink: flow.flex_shrink,
        flex_basis: flow.flex_basis.dimension(),
        gap: tg::Size {
            width: flow.column_gap.required(),
            height: flow.row_gap.required(),
        },
        align_self: flow.align_self.map(AlignItems::taffy),
        ..ts::Style::default()
    };
    if let Some(value) = flow.align_items {
        style.align_items = value.taffy();
    }
    if let Some(value) = flow.align_content {
        style.align_content = value.taffy();
    }
    if let Some(value) = flow.justify_content {
        style.justify_content = value.taffy();
    }
    if root {
        // The virtual page/root has a host-supplied default border box. An
        // explicit CSS dimension still overrides that default.
        // The root's implicit host extent is a border box. Resolve its
        // authored padding here instead of using compatibility px fields
        // computed before final font-relative/percentage lowering.
        let insets = EdgeInsets {
            top: flow.padding.top.resolve(viewport.width).unwrap_or(0.0) + border.top,
            right: flow.padding.right.resolve(viewport.width).unwrap_or(0.0) + border.right,
            bottom: flow.padding.bottom.resolve(viewport.width).unwrap_or(0.0) + border.bottom,
            left: flow.padding.left.resolve(viewport.width).unwrap_or(0.0) + border.left,
        };
        if flow.width == LayoutLength::Auto {
            style.size.width = ts::Dimension::length(match old.box_sizing {
                BoxSizing::BorderBox => viewport.width,
                BoxSizing::ContentBox => (viewport.width - insets.horizontal()).max(0.0),
            });
        }
        if flow.height == LayoutLength::Auto {
            style.size.height = ts::Dimension::length(match old.box_sizing {
                BoxSizing::BorderBox => viewport.height,
                BoxSizing::ContentBox => (viewport.height - insets.vertical()).max(0.0),
            });
        }
    }
    style
}

fn build(
    node: &RenderNode,
    tree: &mut TaffyTree<TextContext>,
    root: bool,
    viewport: Rect,
) -> Result<BuiltNode, RenderError> {
    node.validate_anonymous_flex_order()?;
    if let Some(flow) = node.style.and_then(|style| style.flow) {
        flow.validate()?;
    }
    let children: Vec<_> = node
        .children
        .iter()
        .map(|child| build(child, tree, false, viewport))
        .collect::<Result<_, _>>()?;
    let style = solver_style(node, root, viewport);
    let context = || TextContext {
        text: node.text.clone().unwrap_or_default(),
        style: node.text_style.unwrap_or_default(),
        font: node.page_font(),
        replaced_image: node
            .style
            .and_then(|style| style.flow)
            .and_then(|flow| ReplacedImageContext::new(node, flow)),
    };
    let (id, text_box) = if children.is_empty() {
        let id = tree
            .new_leaf_with_context(style, context())
            .map_err(taffy_error)?;
        (id, None)
    } else {
        let mut ordered = Vec::with_capacity(children.len() + usize::from(node.text.is_some()));
        let text_box = if node.text.is_some() {
            let id = tree
                .new_leaf_with_context(ts::Style::default(), context())
                .map_err(taffy_error)?;
            // Anonymous text is an unstyleable Flex item in ordinal group 0.
            ordered.push((0, 0, id));
            Some(id)
        } else {
            None
        };
        ordered.extend(
            children
                .iter()
                .enumerate()
                .map(|(index, child)| (node.child_flow_order(index), index + 1, child.id)),
        );
        ordered.sort_by_key(|(order, index, _)| (*order, *index));
        let ids: Vec<_> = ordered.into_iter().map(|(_, _, id)| id).collect();
        (
            tree.new_with_children(style, &ids).map_err(taffy_error)?,
            text_box,
        )
    };
    Ok(BuiltNode {
        id,
        children,
        text_box,
    })
}

fn apply(
    node: &mut RenderNode,
    built: &BuiltNode,
    tree: &TaffyTree<TextContext>,
    origins: &HashMap<NodeId, (f32, f32)>,
    containing: Rect,
    viewport: Rect,
    measurer: &mut dyn TextMeasurer,
) -> Result<(), RenderError> {
    let layout = tree.layout(built.id).map_err(taffy_error)?;
    let origin = origins.get(&built.id).ok_or_else(|| {
        RenderError::FlowLayout("solver node has no containing-block origin".into())
    })?;
    node.bounds = Rect {
        x: origin.0,
        y: origin.1,
        width: layout.size.width,
        height: layout.size.height,
    };
    if ![
        node.bounds.x,
        node.bounds.y,
        node.bounds.width,
        node.bounds.height,
    ]
    .into_iter()
    .all(f32::is_finite)
        || node.bounds.width < 0.0
        || node.bounds.height < 0.0
    {
        return Err(RenderError::InvalidFlowStyle);
    }
    if let Some(style) = node.style.as_mut() {
        style.margin = EdgeInsets {
            top: layout.margin.top,
            right: layout.margin.right,
            bottom: layout.margin.bottom,
            left: layout.margin.left,
        };
        style.padding = EdgeInsets {
            top: layout.padding.top,
            right: layout.padding.right,
            bottom: layout.padding.bottom,
            left: layout.padding.left,
        };
        let content = style.content_box(node.bounds);
        style.width = Some(match style.box_sizing {
            BoxSizing::BorderBox => node.bounds.width,
            BoxSizing::ContentBox => content.width,
        });
        style.height = Some(match style.box_sizing {
            BoxSizing::BorderBox => node.bounds.height,
            BoxSizing::ContentBox => content.height,
        });
        if let Some(flow) = style.flow {
            let reference = if style.position == PositionMode::Fixed {
                viewport
            } else {
                containing
            };
            style.top = flow.inset.top.resolve(reference.height);
            style.bottom = flow.inset.bottom.resolve(reference.height);
            style.left = flow.inset.left.resolve(reference.width);
            style.right = flow.inset.right.resolve(reference.width);
        }
    }
    let style = node.style.unwrap_or_default();
    if node.text.is_some() {
        node.text_style.get_or_insert_with(TextStyle::default);
    }
    if let Some(text) = node.text.as_deref() {
        let content = style.content_box(node.bounds);
        let text_box = built
            .text_box
            .map(|id| tree.layout(id).map_err(taffy_error))
            .transpose()?;
        measurer.select_page_font(node.page_font());
        let mut plan = layout_text(
            text,
            node.text_style.unwrap_or_default(),
            Some(text_box.map_or(content.width, |layout| layout.size.width)),
            measurer,
        );
        if let Some(text_box) = text_box {
            let dx = node.bounds.x + text_box.location.x - content.x;
            let dy = node.bounds.y + text_box.location.y - content.y;
            plan.translate(dx, dy);
        }
        node.text_layout = Some(plan);
    }
    let positioned = if style.position != PositionMode::Static || style.transform.is_some() {
        style.padding_box(node.bounds)
    } else {
        containing
    };
    for (child, child_built) in node.children.iter_mut().zip(&built.children) {
        apply(
            child,
            child_built,
            tree,
            origins,
            positioned,
            viewport,
            measurer,
        )?;
    }
    Ok(())
}

/// Taffy hoists out-of-flow boxes to their containing block. Their location
/// is relative to that solver parent, which can differ from the WXML/paint
/// parent. Resolve the solver graph once instead of adding DOM-parent
/// offsets to absolute/fixed boxes a second time.
fn collect_origins(
    tree: &TaffyTree<TextContext>,
    id: NodeId,
    parent_origin: (f32, f32),
    hidden: bool,
    origins: &mut HashMap<NodeId, (f32, f32)>,
) -> Result<(), RenderError> {
    let layout = tree.layout(id).map_err(taffy_error)?;
    let hidden = hidden || tree.style(id).map_err(taffy_error)?.display == ts::Display::None;
    let origin = if hidden {
        (0.0, 0.0)
    } else {
        (
            parent_origin.0 + layout.location.x,
            parent_origin.1 + layout.location.y,
        )
    };
    origins.insert(id, origin);
    for child in tree.children(id).map_err(taffy_error)? {
        let style = tree.style(child).map_err(taffy_error)?;
        if hidden || style.display == ts::Display::None || !style.position.is_out_of_flow() {
            collect_origins(tree, child, origin, hidden, origins)?;
        }
    }
    for &child in tree.hoisted_children(id).map_err(taffy_error)? {
        collect_origins(tree, child, origin, hidden, origins)?;
    }
    Ok(())
}

pub(super) fn layout(
    root: &mut RenderNode,
    viewport: Rect,
    measurer: &mut dyn TextMeasurer,
) -> Result<(), RenderError> {
    let mut tree = TaffyTree::new();
    // Logical-pixel subcoordinates are part of the shared frame; each host
    // controls raster scaling independently. Rounding here loses geometry.
    tree.disable_rounding();
    let built = build(root, &mut tree, true, viewport)?;
    tree.compute_layout_with_measure(
        built.id,
        tg::Size {
            width: ts::AvailableSpace::Definite(viewport.width),
            height: ts::AvailableSpace::Definite(viewport.height),
        },
        |inputs, _, context, style| {
            let padding = style
                .padding
                .resolve_or_zero(inputs.parent_size.width, |_, _| 0.0);
            let border = style
                .border
                .resolve_or_zero(inputs.parent_size.width, |_, _| 0.0);
            let mut baselines = crate::text::TextBaselines::default();
            let mut output = taffy::compute_leaf_layout(
                inputs,
                style,
                |_, _| 0.0,
                |known, available| {
                    let Some(context) = context.as_deref() else {
                        return tg::Size::ZERO;
                    };
                    if let Some(replaced_image) = context.replaced_image {
                        return replaced_image.measure(available);
                    }
                    // Ordinary empty views also carry a TextContext. Their
                    // intrinsic size is zero, with no text baseline; measuring
                    // a synthetic space would needlessly discover host fonts.
                    if context.text.is_empty() {
                        return tg::Size {
                            width: known.width.unwrap_or(0.0),
                            height: known.height.unwrap_or(0.0),
                        };
                    }
                    let constraint = known.width.map_or_else(
                        || match available.width {
                            ts::AvailableSpace::Definite(value) => {
                                crate::text::TextMeasureConstraint::Definite(value.max(0.0))
                            }
                            ts::AvailableSpace::MinContent => {
                                crate::text::TextMeasureConstraint::MinContent
                            }
                            ts::AvailableSpace::MaxContent => {
                                crate::text::TextMeasureConstraint::MaxContent
                            }
                        },
                        crate::text::TextMeasureConstraint::Definite,
                    );
                    measurer.select_page_font(context.font);
                    let (metrics, measured_baselines) = crate::text::measure_with_constraint(
                        &context.text,
                        context.style,
                        constraint,
                        measurer,
                    );
                    baselines = measured_baselines;
                    tg::Size {
                        width: known.width.unwrap_or(metrics.width),
                        height: known.height.unwrap_or(metrics.height),
                    }
                },
            );
            let top_inset = padding.top + border.top;
            output.baselines = taffy::tree::Baselines {
                first: baselines.first.map(|value| value + top_inset),
                last: baselines.last.map(|value| value + top_inset),
            };
            output
        },
    )
    .map_err(taffy_error)?;
    let mut origins = HashMap::new();
    collect_origins(
        &tree,
        built.id,
        (viewport.x, viewport.y),
        false,
        &mut origins,
    )?;
    apply(root, &built, &tree, &origins, viewport, viewport, measurer)
}

#[cfg(test)]
#[cfg(test)]
#[path = "../flow_layout_tests.rs"]
mod tests;


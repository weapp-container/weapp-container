/// Lay out a render tree against a viewport and return the same mutable tree
/// for convenient host pipelines.
pub fn layout_tree(root: &mut RenderNode, viewport: Rect) {
    root.layout(viewport);
}

fn layout_tree_with_measurer(
    root: &mut RenderNode,
    viewport: Rect,
    measurer: &mut dyn TextMeasurer,
) -> Result<(), RenderError> {
    validate_text_budget(root)?;
    validate_containing_blocks(root)?;
    reset_text_layouts(root);
    if root.style.is_some_and(|style| style.flow.is_some()) {
        flow::layout(root, viewport, measurer)?;
        return SoftwareRenderer::validate_node_contents(root);
    }
    measure_layout_sizes(
        root,
        viewport,
        viewport,
        root.style.is_some(),
        true,
        measurer,
    );
    layout_node(root, viewport, viewport, root.style.is_some(), measurer);
    SoftwareRenderer::validate_node_contents(root)
}

/// Transformed ancestors establish an absolute containing block, which flow
/// lowering models in the solver. Viewport-fixed descendants require another
/// containing-block/scroll boundary and remain explicitly unsupported here.
fn validate_containing_blocks(root: &RenderNode) -> Result<(), RenderError> {
    fn visit(node: &RenderNode, transformed_ancestor: bool) -> Result<(), RenderError> {
        node.validate_anonymous_flex_order()?;
        if node.is_viewport_fixed() && transformed_ancestor {
            return Err(RenderError::Unsupported(
                "transformed-fixed-containing-block",
            ));
        }
        let transformed =
            transformed_ancestor || node.style.is_some_and(|style| style.transform.is_some());
        for child in &node.children {
            visit(child, transformed)?;
        }
        Ok(())
    }
    visit(root, false)
}

/// Bound dynamic Page/setData text as well as pack-sourced text. The source
/// count includes control characters, so newline-only data cannot bypass the
/// glyph budget or cause an unbounded positioning pass.
pub const MAX_FRAME_TEXT_CHARACTERS: usize = 1_000_000;

fn validate_text_budget(root: &RenderNode) -> Result<(), RenderError> {
    paint::validate_budget(root)?;
    paint::validate_mode(root)?;
    fn visit(
        node: &RenderNode,
        remaining: &mut usize,
        remaining_glyphs: &mut usize,
    ) -> Result<(), RenderError> {
        if let Some(style) = node.text_style {
            style.validate()?;
        }
        if let Some(text) = &node.text {
            let count = text.chars().take(*remaining + 1).count();
            *remaining = remaining
                .checked_sub(count)
                .ok_or(RenderError::TextBudgetExceeded)?;
        }
        if let Some(plan) = &node.text_layout {
            *remaining_glyphs = remaining_glyphs
                .checked_sub(plan.glyphs.len())
                .ok_or(RenderError::TextBudgetExceeded)?;
            if let Some(flow) = &plan.flow {
                if flow.glyph_sources.len() != plan.glyphs.len() {
                    return Err(RenderError::InvalidTextLayout);
                }
                if flow.lines.len() > node.text.as_deref().map_or(0, |text| text.chars().count()) {
                    return Err(RenderError::TextBudgetExceeded);
                }
            }
        }
        for child in &node.children {
            visit(child, remaining, remaining_glyphs)?;
        }
        Ok(())
    }
    let mut remaining = MAX_FRAME_TEXT_CHARACTERS;
    let mut remaining_glyphs = MAX_FRAME_TEXT_CHARACTERS;
    visit(root, &mut remaining, &mut remaining_glyphs)
}

fn reset_text_layouts(node: &mut RenderNode) {
    node.text_layout = None;
    for child in &mut node.children {
        reset_text_layouts(child);
    }
}

fn layout_dimension(value: Option<f32>) -> Option<f32> {
    value.filter(|value| value.is_finite() && *value >= 0.0)
}

fn is_flow_child(node: &RenderNode) -> bool {
    let style = node.style.unwrap_or_default();
    !matches!(style.display, DisplayMode::None)
        && !matches!(style.position, PositionMode::Absolute | PositionMode::Fixed)
}

/// Natural row-item width before an available cross-axis size is assigned.
/// Unstyled frame producers may supply an intrinsic rectangle directly.
fn intrinsic_layout_width(node: &RenderNode, measurer: &mut dyn TextMeasurer) -> f32 {
    let style = node.style.unwrap_or_default();
    if matches!(style.display, DisplayMode::None) {
        return 0.0;
    }
    if let Some(width) = layout_dimension(style.width) {
        return style.outer_width(width);
    }
    if node.style.is_none() && node.bounds.width > 0.0 {
        return node.bounds.width;
    }
    let text_width = node
        .text
        .as_deref()
        .map(|text| {
            measurer.select_page_font(node.page_font());
            measure_with_measurer(text, node.text_style.unwrap_or_default(), None, measurer).width
        })
        .unwrap_or(0.0);
    let is_row = matches!(
        style.direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let mut children_width = 0.0_f32;
    let mut flow_count = 0_usize;
    for child in node.children.iter().filter(|child| is_flow_child(child)) {
        let outer_width = intrinsic_layout_width(child, measurer)
            + child.style.unwrap_or_default().margin.horizontal();
        if is_row {
            children_width += outer_width;
        } else {
            children_width = children_width.max(outer_width);
        }
        flow_count += 1;
    }
    if is_row {
        children_width += style.gap.max(0.0) * flow_count.saturating_sub(1) as f32;
    }
    text_width.max(children_width) + style.content_insets().horizontal()
}

fn child_layout_width(
    child: &RenderNode,
    is_row: bool,
    content_width: f32,
    containing: Rect,
    measurer: &mut dyn TextMeasurer,
) -> f32 {
    let style = child.style.unwrap_or_default();
    if let Some(width) = layout_dimension(style.width) {
        return style.outer_width(width);
    }
    if matches!(style.position, PositionMode::Absolute | PositionMode::Fixed) {
        if let Some((left, right)) = style.left.zip(style.right) {
            return (containing.width - left - right - style.margin.horizontal())
                .max(style.content_insets().horizontal());
        }
        return intrinsic_layout_width(child, measurer);
    }
    if is_row {
        intrinsic_layout_width(child, measurer)
    } else {
        (content_width - style.margin.horizontal()).max(style.content_insets().horizontal())
    }
}

/// Measure in-flow content before arranging siblings. Width must be resolved
/// first: text wrapping changes both its own height and every auto ancestor.
/// The root rectangle belongs to the host; styled descendants with auto
/// height are remeasured, including when a previous layout left positive bounds.
fn measure_layout_sizes(
    node: &mut RenderNode,
    containing: Rect,
    viewport: Rect,
    managed: bool,
    root: bool,
    measurer: &mut dyn TextMeasurer,
) {
    let style = node.style.unwrap_or_default();
    if managed {
        if matches!(style.display, DisplayMode::None) {
            node.bounds.width = 0.0;
            node.bounds.height = 0.0;
            return;
        }
        if let Some(width) = layout_dimension(style.width) {
            node.bounds.width = style.outer_width(width);
        }
        if let Some(height) = layout_dimension(style.height) {
            node.bounds.height = style.outer_height(height);
        }
    }
    let content_width = style.content_box(node.bounds).width;
    let positioned_containing =
        if matches!(style.position, PositionMode::Static) && style.transform.is_none() {
            containing
        } else {
            style.padding_box(node.bounds)
        };
    let is_row = matches!(
        style.direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let parent_managed = managed || node.style.is_some();
    let mut flow_height = 0.0_f32;
    let mut flow_count = 0_usize;
    for child in &mut node.children {
        let child_style = child.style.unwrap_or_default();
        let child_managed = parent_managed || child.style.is_some();
        let child_containing = if matches!(child_style.position, PositionMode::Fixed) {
            viewport
        } else {
            positioned_containing
        };
        if child_managed {
            child.bounds.width =
                child_layout_width(child, is_row, content_width, child_containing, measurer);
            if let Some(height) = layout_dimension(child_style.height) {
                child.bounds.height = child_style.outer_height(height);
            } else if let Some(text) = child.text.as_deref() {
                let width = child_style.content_box(child.bounds).width;
                measurer.select_page_font(child.page_font());
                child.bounds.height = measure_with_measurer(
                    text,
                    child.text_style.unwrap_or_default(),
                    Some(width),
                    measurer,
                )
                .height
                    + child_style.content_insets().vertical();
            } else if child.style.is_some() {
                child.bounds.height = 0.0;
            }
        }
        measure_layout_sizes(
            child,
            child_containing,
            viewport,
            child_managed && child.style.is_some(),
            false,
            measurer,
        );
        if is_flow_child(child) {
            let outer_height = child.bounds.height + child_style.margin.vertical();
            if is_row {
                flow_height = flow_height.max(outer_height);
            } else {
                flow_height += outer_height;
            }
            flow_count += 1;
        }
    }
    if parent_managed && node.style.is_some() && !root && layout_dimension(style.height).is_none() {
        if !is_row {
            flow_height += style.gap.max(0.0) * flow_count.saturating_sub(1) as f32;
        }
        let text_height = node
            .text
            .as_deref()
            .map(|text| {
                measurer.select_page_font(node.page_font());
                measure_with_measurer(
                    text,
                    node.text_style.unwrap_or_default(),
                    Some(content_width),
                    measurer,
                )
                .height
            })
            .unwrap_or(0.0);
        node.bounds.height =
            flow_height.max(text_height).max(0.0) + style.content_insets().vertical();
    }
}

fn layout_node(
    node: &mut RenderNode,
    containing: Rect,
    viewport: Rect,
    managed: bool,
    measurer: &mut dyn TextMeasurer,
) {
    let style = node.style.unwrap_or_default();
    if managed {
        if let Some(width) = layout_dimension(style.width) {
            node.bounds.width = style.outer_width(width);
        }
        if let Some(height) = layout_dimension(style.height) {
            node.bounds.height = style.outer_height(height);
        }
        if matches!(style.display, DisplayMode::None) {
            node.bounds.width = 0.0;
            node.bounds.height = 0.0;
            return;
        }
    }
    let content = style.content_box(node.bounds);
    if node.text.is_some() {
        node.text_style.get_or_insert_with(TextStyle::default);
    }
    node.text_layout = node.text.as_deref().map(|text| {
        measurer.select_page_font(node.page_font());
        layout_text(
            text,
            node.text_style.unwrap_or_default(),
            Some(content.width),
            measurer,
        )
    });
    let content_x = content.x;
    let content_y = content.y;
    let content_width = content.width;
    let content_height = content.height;
    // A transform establishes an absolute containing block even on a static
    // node, without making authored static insets affect normal flow.
    let positioned_containing =
        if matches!(style.position, PositionMode::Static) && style.transform.is_none() {
            containing
        } else {
            style.padding_box(node.bounds)
        };
    let is_row = matches!(
        style.direction,
        FlexDirection::Row | FlexDirection::RowReverse
    );
    let is_reverse = matches!(
        style.direction,
        FlexDirection::ColumnReverse | FlexDirection::RowReverse
    );
    let mut cursor = if is_row {
        if is_reverse {
            content_x + content_width
        } else {
            content_x
        }
    } else if is_reverse {
        content_y + content_height
    } else {
        content_y
    };
    let parent_managed = managed || node.style.is_some();
    for child in &mut node.children {
        let child_style = child.style.unwrap_or_default();
        let margin = child_style.margin;
        let child_managed = parent_managed || child.style.is_some();
        let out_of_flow = matches!(
            child_style.position,
            PositionMode::Absolute | PositionMode::Fixed
        );
        let child_containing = if matches!(child_style.position, PositionMode::Fixed) {
            viewport
        } else {
            positioned_containing
        };
        // display:none removes a node from both layout and paint. Clear any
        // stale geometry before recursing into a reused render tree.
        if child_managed && matches!(child_style.display, DisplayMode::None) {
            child.bounds.width = 0.0;
            child.bounds.height = 0.0;
            child.text_layout = None;
            layout_node(child, child_containing, viewport, true, measurer);
            continue;
        }
        if child_managed {
            let measured = child
                .text
                .as_deref()
                .map(|text| {
                    measurer.select_page_font(child.page_font());
                    measure_with_measurer(
                        text,
                        child.text_style.unwrap_or_default(),
                        Some(child_style.content_box(child.bounds).width),
                        measurer,
                    )
                })
                .unwrap_or(TextMetrics {
                    width: child.bounds.width,
                    height: child.bounds.height,
                    line_count: 1,
                });
            let width =
                child_layout_width(child, is_row, content_width, child_containing, measurer);
            let height = if out_of_flow {
                layout_dimension(child_style.height)
                    .map(|height| child_style.outer_height(height))
                    .or_else(|| {
                        child_style
                            .top
                            .zip(child_style.bottom)
                            .map(|(top, bottom)| {
                                (child_containing.height - top - bottom - margin.vertical())
                                    .max(child_style.content_insets().vertical())
                            })
                    })
                    .unwrap_or({
                        if child.bounds.height > 0.0 {
                            child.bounds.height
                        } else {
                            measured.height
                        }
                    })
            } else {
                layout_dimension(child_style.height)
                    .map(|height| child_style.outer_height(height))
                    .unwrap_or_else(|| {
                        if is_row {
                            (content_height - margin.vertical())
                                .max(child_style.content_insets().vertical())
                        } else if child.bounds.height > 0.0 {
                            child.bounds.height
                        } else {
                            measured.height
                        }
                    })
            };
            child.bounds.width = width;
            child.bounds.height = height;
            if out_of_flow {
                child.bounds.x = child_style
                    .left
                    .map(|left| child_containing.x + left + margin.left)
                    .or_else(|| {
                        child_style.right.map(|right| {
                            child_containing.x + child_containing.width
                                - right
                                - width
                                - margin.right
                        })
                    })
                    .unwrap_or(child_containing.x + margin.left);
                child.bounds.y = child_style
                    .top
                    .map(|top| child_containing.y + top + margin.top)
                    .or_else(|| {
                        child_style.bottom.map(|bottom| {
                            child_containing.y + child_containing.height
                                - bottom
                                - height
                                - margin.bottom
                        })
                    })
                    .unwrap_or(child_containing.y + margin.top);
            } else if is_row {
                if is_reverse {
                    child.bounds.x = cursor - margin.right - width;
                    cursor -= margin.left + width + margin.right + style.gap;
                } else {
                    child.bounds.x = cursor + margin.left;
                    cursor += margin.left + width + margin.right + style.gap;
                }
                child.bounds.y = content_y + margin.top;
                apply_relative_offset(&mut child.bounds, child_style);
            } else {
                child.bounds.x = content_x + margin.left;
                if is_reverse {
                    child.bounds.y = cursor - margin.bottom - height;
                    cursor -= margin.top + height + margin.bottom + style.gap;
                } else {
                    child.bounds.y = cursor + margin.top;
                    cursor += margin.top + height + margin.bottom + style.gap;
                }
                apply_relative_offset(&mut child.bounds, child_style);
            }
        }
        layout_node(
            child,
            child_containing,
            viewport,
            child_managed && child.style.is_some(),
            measurer,
        );
    }
}

fn apply_relative_offset(bounds: &mut Rect, style: LayoutStyle) {
    if !matches!(style.position, PositionMode::Relative) {
        return;
    }
    if let Some(left) = style.left {
        bounds.x += left;
    } else if let Some(right) = style.right {
        bounds.x -= right;
    }
    if let Some(top) = style.top {
        bounds.y += top;
    } else if let Some(bottom) = style.bottom {
        bounds.y -= bottom;
    }
}

/// Normalize CSS corner radii so adjacent radii never overlap. CSS scales all
/// radii by one factor when a side's sum exceeds the corresponding box side;
/// applying that rule here keeps hit testing and both raster backends aligned.
fn normalized_corner_radii(bounds: Rect, radii: [CornerRadius; 4]) -> [CornerRadius; 4] {
    let mut radii = radii;
    for radius in &mut radii {
        radius.x = if radius.x.is_finite() {
            radius.x.max(0.0)
        } else {
            0.0
        };
        radius.y = if radius.y.is_finite() {
            radius.y.max(0.0)
        } else {
            0.0
        };
    }
    // An empty adjacent pair imposes no constraint. Replacing its zero sum
    // with 1 incorrectly shrinks other corners on subpixel-sized boxes.
    // Use f64 for both sums and scaling: finite f32 radii can have a sum
    // outside f32 range, or need a factor smaller than a representable f32.
    let mut scale = 1.0f64;
    for (extent, first, second) in [
        (bounds.width, radii[0].x, radii[1].x),
        (bounds.width, radii[3].x, radii[2].x),
        (bounds.height, radii[0].y, radii[3].y),
        (bounds.height, radii[1].y, radii[2].y),
    ] {
        let sum = f64::from(first) + f64::from(second);
        if sum > 0.0 {
            scale = scale.min(f64::from(extent.max(0.0)) / sum);
        }
    }
    scale = scale.clamp(0.0, 1.0);
    for radius in &mut radii {
        radius.x = (f64::from(radius.x) * scale) as f32;
        radius.y = (f64::from(radius.y) * scale) as f32;
    }
    radii
}

fn rounded_rect_contains(bounds: Rect, x: f32, y: f32, radii: [CornerRadius; 4]) -> bool {
    if !bounds.contains(x, y) {
        return false;
    }
    let radii = normalized_corner_radii(bounds, radii);
    if radii
        .iter()
        .all(|radius| radius.x <= 0.0 || radius.y <= 0.0)
    {
        return true;
    }
    let left = bounds.x;
    let top = bounds.y;
    let right = bounds.x + bounds.width;
    let bottom = bounds.y + bounds.height;
    // Inspect the relevant corner before accepting an interior point. A
    // middle strip derived from top-left radii is not valid for asymmetric
    // corners (for example a square top-left and rounded top-right).
    let (radius, center_x, center_y) = if x < left + radii[0].x && y < top + radii[0].y {
        (radii[0], left + radii[0].x, top + radii[0].y)
    } else if x >= right - radii[1].x && y < top + radii[1].y {
        (radii[1], right - radii[1].x, top + radii[1].y)
    } else if x >= right - radii[2].x && y >= bottom - radii[2].y {
        (radii[2], right - radii[2].x, bottom - radii[2].y)
    } else if x < left + radii[3].x && y >= bottom - radii[3].y {
        (radii[3], left + radii[3].x, bottom - radii[3].y)
    } else {
        return true;
    };
    if radius.x <= 0.0 || radius.y <= 0.0 {
        return true;
    }
    let dx = (x - center_x) / radius.x;
    let dy = (y - center_y) / radius.y;
    dx * dx + dy * dy <= 1.0
}

struct RenderSelectorTree<'a> {
    root: &'a RenderNode,
}

impl<'a> SelectorTree for RenderSelectorTree<'a> {
    type Node = &'a RenderNode;

    fn root(&self) -> Self::Node {
        self.root
    }

    fn metadata(&self, node: Self::Node) -> SelectorNodeRef<'_> {
        SelectorNodeRef {
            tag: node.tag.as_deref(),
            id: Some(&node.id),
            classes: &node.classes,
            attributes: &node.attributes,
            owner_scope: node.event_owner_scope_id.as_deref(),
            component_scope: node.component_scope_id.as_deref(),
        }
    }

    fn child(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        node.children.get(index)
    }
}


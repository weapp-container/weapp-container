#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x.is_finite()
            && y.is_finite()
            && self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 0.0
            && self.height >= 0.0
            && x >= self.x
            && y >= self.y
            && x < self.x + self.width
            && y < self.y + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct EdgeInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl EdgeInsets {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    fn horizontal(self) -> f32 {
        self.left + self.right
    }

    fn vertical(self) -> f32 {
        self.top + self.bottom
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FlexDirection {
    #[default]
    Column,
    #[serde(rename = "column-reverse")]
    ColumnReverse,
    Row,
    #[serde(rename = "row-reverse")]
    RowReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DisplayMode {
    #[default]
    Flex,
    None,
}

/// CSS/WXSS positioning mode used by the portable layout contract.
///
/// `Static` and `Relative` participate in the parent's formatting flow. `Absolute`
/// is removed from that flow and positioned against the nearest positioned
/// ancestor, while `Fixed` is positioned against the host viewport.  WXSS
/// does not expose the browser's full containing-block machinery, so these
/// four modes are the stable subset shared by the headless and native hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PositionMode {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
}

/// Portable layout metadata. `flow` retains typed percentages and `auto`
/// until the containing block is known. The legacy dimension/inset fields
/// contain physical pixels; WXSS `rpx`/`rem` lengths are converted using the
/// host viewport before entering this tree.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayoutStyle {
    /// Typed CSS formatting context. Missing retains the historical portable
    /// frame layout; new WXSS frames keep percentages until layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<FlowStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    #[serde(default)]
    pub margin: EdgeInsets,
    #[serde(default)]
    pub padding: EdgeInsets,
    /// Clockwise top/right/bottom/left border edges. These are computed
    /// values; `none` and `hidden` have zero used width.
    #[serde(default, skip_serializing_if = "border::is_empty_border")]
    pub border: [BorderSide; 4],
    /// Old frame producers already supply outer dimensions. WXSS producers
    /// explicitly select `content-box` for the CSS initial value.
    #[serde(default, skip_serializing_if = "border::is_border_box")]
    pub box_sizing: BoxSizing,
    /// CSS/WXSS border radii in clockwise order starting at top-left.
    /// Each corner keeps independent horizontal and vertical radii so the
    /// `a / b` form of `border-radius` remains portable across hosts.
    #[serde(default, skip_serializing_if = "is_zero_corner_radii")]
    pub border_radius: [CornerRadius; 4],
    #[serde(default)]
    pub direction: FlexDirection,
    #[serde(default)]
    pub gap: f32,
    #[serde(default)]
    pub display: DisplayMode,
    #[serde(default)]
    pub position: PositionMode,
    /// Computed CSS stack level. Omitted is `auto`; explicit zero creates a
    /// context on positioned boxes and Flex items. The legacy node-level
    /// `z_index` remains a separate absolute-frame compatibility contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_index: Option<i32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub isolation: bool,
    /// Optional physical-pixel offsets.  `None` preserves the distinction
    /// between an omitted side and an explicit zero, which matters when both
    /// opposite sides are supplied for an out-of-flow element.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<f32>,
    /// Optional CSS/WXSS affine transform.  The matrix uses the same
    /// convention as Canvas 2D (`x' = a*x + c*y + e`).  Layout geometry stays
    /// in the untransformed coordinate space; paint and hit testing apply this
    /// matrix around `transform_origin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<Transform2D>,
    /// Transform origin values are percentages by default, with pixel values
    /// retained when WXSS explicitly supplies a length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform_origin: Option<TransformOrigin>,
}

impl Default for LayoutStyle {
    fn default() -> Self {
        Self {
            flow: None,
            width: None,
            height: None,
            margin: EdgeInsets::ZERO,
            padding: EdgeInsets::ZERO,
            border: [BorderSide::default(); 4],
            box_sizing: BoxSizing::BorderBox,
            border_radius: [CornerRadius::ZERO; 4],
            direction: FlexDirection::Column,
            gap: 0.0,
            display: DisplayMode::Flex,
            position: PositionMode::Static,
            z_index: None,
            isolation: false,
            top: None,
            right: None,
            bottom: None,
            left: None,
            transform: None,
            transform_origin: None,
        }
    }
}

/// A single CSS/WXSS rounded corner. Values are physical pixels after the
/// runtime resolves `rpx`, percentages and viewport units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct CornerRadius {
    pub x: f32,
    pub y: f32,
}

impl CornerRadius {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
}

fn is_zero_corner_radii(value: &[CornerRadius; 4]) -> bool {
    value
        .iter()
        .all(|radius| radius.x == 0.0 && radius.y == 0.0)
}

/// A two-dimensional affine matrix shared by WXSS transforms and Canvas 2D.
/// Values are intentionally public so host adapters can submit a resolved
/// transform without crossing the bridge once per node.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform2D {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Transform2D {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub fn apply(self, point: (f32, f32)) -> (f32, f32) {
        (
            self.a * point.0 + self.c * point.1 + self.e,
            self.b * point.0 + self.d * point.1 + self.f,
        )
    }

    /// Compose matrices so `self.multiply(other)` applies `other` first.
    pub fn multiply(self, other: Self) -> Self {
        Self::from_coefficients(self.product(other).map(|value| value as f32))
    }

    /// Admission uses the same rounded result as paint and input, while
    /// rejecting overflow or a nonzero coefficient lost to f32 underflow.
    pub fn checked_multiply(self, other: Self) -> Option<Self> {
        let exact = self.product(other);
        let rounded = exact.map(|value| value as f32);
        exact
            .into_iter()
            .zip(rounded)
            .all(|(value, result)| result.is_finite() && (value == 0.0 || result != 0.0))
            .then_some(Self::from_coefficients(rounded))
    }

    fn product(self, other: Self) -> [f64; 6] {
        let [a, b, c, d, e, f] = [self.a, self.b, self.c, self.d, self.e, self.f].map(f64::from);
        let [x, y, z, w, u, v] =
            [other.a, other.b, other.c, other.d, other.e, other.f].map(f64::from);
        [
            a * x + c * y,
            b * x + d * y,
            a * z + c * w,
            b * z + d * w,
            a * u + c * v + e,
            b * u + d * v + f,
        ]
    }

    fn from_coefficients([a, b, c, d, e, f]: [f32; 6]) -> Self {
        Self { a, b, c, d, e, f }
    }

    /// Use f64 for products of f32 coefficients: a small nonzero determinant
    /// is not singular, and multiplying valid scales must not underflow here.
    pub fn determinant(self) -> f64 {
        f64::from(self.a) * f64::from(self.d) - f64::from(self.b) * f64::from(self.c)
    }

    pub fn inverse(self) -> Option<Self> {
        if [self.a, self.b, self.c, self.d, self.e, self.f]
            .iter()
            .any(|value| !value.is_finite())
        {
            return None;
        }
        let determinant = self.determinant();
        if !determinant.is_finite() || determinant == 0.0 {
            return None;
        }
        let inverse = 1.0 / determinant;
        let result = Self {
            a: (f64::from(self.d) * inverse) as f32,
            b: (-f64::from(self.b) * inverse) as f32,
            c: (-f64::from(self.c) * inverse) as f32,
            d: (f64::from(self.a) * inverse) as f32,
            e: ((f64::from(self.c) * f64::from(self.f) - f64::from(self.d) * f64::from(self.e))
                * inverse) as f32,
            f: ((f64::from(self.b) * f64::from(self.e) - f64::from(self.a) * f64::from(self.f))
                * inverse) as f32,
        };
        [result.a, result.b, result.c, result.d, result.e, result.f]
            .into_iter()
            .all(f32::is_finite)
            .then_some(result)
    }
}

impl Default for Transform2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransformOriginUnit {
    Percent,
    Px,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TransformOriginValue {
    pub value: f32,
    pub unit: TransformOriginUnit,
}

impl TransformOriginValue {
    pub const fn percent(value: f32) -> Self {
        Self {
            value,
            unit: TransformOriginUnit::Percent,
        }
    }

    fn resolve(self, start: f32, size: f32) -> f32 {
        match self.unit {
            TransformOriginUnit::Percent => start + size * (self.value / 100.0),
            TransformOriginUnit::Px => start + self.value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TransformOrigin {
    pub x: TransformOriginValue,
    pub y: TransformOriginValue,
}

impl Default for TransformOrigin {
    fn default() -> Self {
        Self {
            x: TransformOriginValue::percent(50.0),
            y: TransformOriginValue::percent(50.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    pub line_count: u32,
}

/// Deterministic fallback metrics for callers without a font provider. The
/// native runtime uses `SkiaRenderer::layout_tree` so measured geometry and
/// painting share the installed fonts and accepted glyph positions.
pub fn measure_text(text: &str, font_size: f32, max_width: Option<f32>) -> TextMetrics {
    let font_size = if font_size.is_finite() && font_size >= 0.0 {
        font_size
    } else {
        16.0
    };
    measure_styled_text(
        text,
        TextStyle {
            font_size,
            ..TextStyle::default()
        },
        max_width,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Color {
    pub const BLACK: Self = Self {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 255,
    };
    pub const TRANSPARENT: Self = Self {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 0,
    };
    pub const WHITE: Self = Self {
        red: 255,
        green: 255,
        blue: 255,
        alpha: 255,
    };
}

/// Resolved local CSS visibility. It preserves layout; unlike display, a
/// hidden node may have a visible descendant. Legacy producers default to
/// visible and must provide resolved values when using this frame field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
}
impl Visibility {
    pub fn as_css(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
        }
    }
    fn is_visible(&self) -> bool {
        *self == Self::Visible
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderNode {
    pub id: String,
    /// Unique committed-tree address for native input. The public WXML id
    /// may repeat across component instances and remains in `id`/attributes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_identity: Option<String>,
    /// AppService instance that owns this node's declared event listeners.
    /// Kept outside user attributes/dataset so slot projection can preserve
    /// declaration ownership independently of the render parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_owner_scope_id: Option<String>,
    /// Concrete custom-component host scope used by scoped selector queries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_scope_id: Option<String>,
    /// Optional WXML `wx:key` identity. A keyed repeat keeps this value while
    /// it crosses the IR-to-render boundary so hosts can reconcile node state
    /// when an array is reordered. The field is omitted for source nodes that
    /// are not part of a keyed `wx:for`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Optional WXML tag name used by selector queries.  Existing producers
    /// may omit it; the renderer keeps the field optional so old frame JSON
    /// remains valid while hosts can expose `view`/`text` style selectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Space-separated WXML class tokens represented as normalized values.
    /// Selector matching is intentionally limited to deterministic simple
    /// selectors (`#id`, `.class`, `tag`, and combinations thereof).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    /// `data-*` attributes projected to the camel-cased dataset exposed by
    /// `event.currentTarget.dataset` and selector field reads. JSON values from
    /// evaluated pure bindings retain their types; legacy string values remain
    /// strings. This widens the Rust source API, without parsing old spellings.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dataset: BTreeMap<String, Value>,
    /// Original WXML attributes, excluding no values.  SelectorQuery
    /// `fields.properties` reads component attributes from this map while
    /// preserving the distinction between an omitted `id` and a generated
    /// portable render-node identity.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, String>,
    /// `mark:*`/`mark-*` attributes projected to the camel-cased event mark
    /// object exposed by SelectorQuery and event dispatch. JSON values from
    /// evaluated pure bindings retain their types; legacy strings remain strings.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mark: BTreeMap<String, Value>,
    /// Winning WXSS declarations after cascade and supported computed-value
    /// resolution. Uninterpreted properties retain their source spelling;
    /// inherited colors, typography and borders contain resolved values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub computed_style: BTreeMap<String, String>,
    /// Scroll position exposed by `SelectorQuery.scrollOffset`.  Keeping the
    /// offset on the node makes selector reads observe the same committed
    /// frame as geometry and hit testing, without a host round trip.
    #[serde(
        default,
        rename = "scrollOffset",
        skip_serializing_if = "Option::is_none"
    )]
    pub scroll_offset: Option<ScrollOffset>,
    /// Resolved scrolling viewport. Only an explicit container translates its
    /// descendants; legacy `scrollOffset` metadata keeps its old wire meaning.
    #[serde(default, rename = "scrollContainer", skip_serializing_if = "is_false")]
    pub scroll_container: bool,
    pub bounds: Rect,
    pub background: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<RenderImage>,
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Visibility::is_visible")]
    pub visibility: Visibility,
    pub children: Vec<RenderNode>,
    /// Optional layout/text properties.  Keeping them optional preserves the
    /// v1 frame wire shape for producers that already submit absolute bounds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<LayoutStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Computed typography. Absent on legacy absolute-frame producers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<TextStyle>,
    /// Accepted glyph positions relative to this node's content-box origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_layout: Option<TextLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<Color>,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub z_index: i32,
    #[serde(default = "default_hit_testable", skip_serializing_if = "is_true")]
    pub hit_testable: bool,
}

/// Scroll position of a scroll-view-like render node.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ScrollOffset {
    #[serde(rename = "scrollLeft", default)]
    pub scroll_left: f32,
    #[serde(rename = "scrollTop", default)]
    pub scroll_top: f32,
}

fn is_zero_i32(value: &i32) -> bool {
    *value == 0
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_hit_testable() -> bool {
    true
}

impl RenderNode {
    pub fn new(id: impl Into<String>, bounds: Rect) -> Self {
        Self {
            id: id.into(),
            event_identity: None,
            event_owner_scope_id: None,
            component_scope_id: None,
            key: None,
            tag: None,
            classes: Vec::new(),
            dataset: BTreeMap::new(),
            attributes: BTreeMap::new(),
            mark: BTreeMap::new(),
            computed_style: BTreeMap::new(),
            scroll_offset: None,
            scroll_container: false,
            bounds,
            background: None,
            image: None,
            opacity: 1.0,
            visibility: Visibility::Visible,
            children: Vec::new(),
            style: None,
            text: None,
            text_style: None,
            text_layout: None,
            foreground: None,
            z_index: 0,
            hit_testable: true,
        }
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn with_text_style(mut self, style: TextStyle) -> Self {
        self.text_style = Some(style);
        self
    }

    pub fn with_style(mut self, style: LayoutStyle) -> Self {
        self.style = Some(style);
        self
    }

    /// Return the deepest hit-testable node at a viewport coordinate. Children
    /// are traversed in reverse paint order and then by descending z-index.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<&RenderNode> {
        self.hit_test_path(x, y).last().copied()
    }

    /// Return root-to-target nodes for event capture/target/bubble dispatch.
    pub fn hit_test_path(&self, x: f32, y: f32) -> Vec<&RenderNode> {
        paint::PaintPlan::new(self).hit_path(x, y)
    }

    /// The same local-space clipping contract drives targeting and painting.
    /// The scrolling viewport remains fixed while its contents translate.
    fn descendant_clip(&self, radii: [CornerRadius; 4]) -> Option<OverflowClip> {
        let mut shorthand = self
            .computed_style
            .get("overflow")
            .map(String::as_str)
            .unwrap_or("visible")
            .split_ascii_whitespace();
        let default_x = shorthand.next().unwrap_or("visible");
        let default_y = shorthand.next().unwrap_or(default_x);
        let overflow_x = self
            .computed_style
            .get("overflow-x")
            .map(|value| value.trim())
            .unwrap_or(default_x);
        let overflow_y = self
            .computed_style
            .get("overflow-y")
            .map(|value| value.trim())
            .unwrap_or(default_y);
        let scrolls = |value: &str| {
            ["hidden", "scroll", "auto"]
                .iter()
                .any(|mode| value.eq_ignore_ascii_case(mode))
        };
        // CSS visible computes to auto beside a scrolling axis, while clip
        // paired with visible remains an independent one-axis clip.
        let clip_x = self.scroll_container
            || scrolls(overflow_x)
            || overflow_x.eq_ignore_ascii_case("clip")
            || (overflow_x.eq_ignore_ascii_case("visible") && scrolls(overflow_y));
        let clip_y = self.scroll_container
            || scrolls(overflow_y)
            || overflow_y.eq_ignore_ascii_case("clip")
            || (overflow_y.eq_ignore_ascii_case("visible") && scrolls(overflow_x));
        let border = BorderGeometry::new(
            self.bounds,
            LayoutStyle {
                border_radius: radii,
                ..self.style.unwrap_or_default()
            },
        );
        (clip_x || clip_y).then_some(OverflowClip {
            bounds: border.inner,
            radii: border.inner_radii,
            clip_x,
            clip_y,
        })
    }

    // Painting and targeting must use the same stable sibling ordering.
    // Flex uses order-modified document order; equal ordinal groups retain
    // document order. Hit testing reverses the very same paint order.
    fn child_paint_order(&self) -> Vec<usize> {
        let mut indexes: Vec<usize> = (0..self.children.len()).collect();
        indexes.sort_by_key(|index| {
            (
                self.children[*index].z_index,
                self.child_flow_order(*index),
                *index,
            )
        });
        indexes
    }

    /// CSS order applies only to direct Flex items. Out-of-flow children are
    /// painted in ordinal group 0, independent of their authored order. Keep
    /// this policy shared by the solver, software/native paint and targeting.
    fn child_flow_order(&self, index: usize) -> i32 {
        if self
            .style
            .and_then(|style| style.flow)
            .is_some_and(|flow| flow.context == FormattingContext::Flex)
        {
            let child = self.children[index].style.unwrap_or_default();
            if !matches!(child.position, PositionMode::Absolute | PositionMode::Fixed) {
                return child.flow.map_or(0, |flow| flow.order);
            }
        }
        0
    }

    fn validate_anonymous_flex_order(&self) -> Result<(), RenderError> {
        // WXML has independent text leaves. Legacy typed producers can instead
        // put text and children on one node: its private anonymous solver box
        // has no independent paint/hit identity yet. Do not accept a changed
        // ordinal group until that content boundary can be represented by all
        // consumers. Layout must reject this before mutating any coordinates.
        if self.text.is_some()
            && (0..self.children.len()).any(|index| self.child_flow_order(index) != 0)
        {
            return Err(RenderError::Unsupported("ordered-anonymous-flex-text"));
        }
        Ok(())
    }

    fn descendant_translation(&self) -> Transform2D {
        let offset = if self.scroll_container {
            self.scroll_offset.unwrap_or_default()
        } else {
            ScrollOffset::default()
        };
        Transform2D {
            e: -offset.scroll_left,
            f: -offset.scroll_top,
            ..Transform2D::IDENTITY
        }
    }

    /// Typed fixed boxes establish a viewport coordinate/overflow boundary.
    /// Legacy absolute-frame producers retain their historical tree behavior.
    fn is_viewport_fixed(&self) -> bool {
        self.style
            .is_some_and(|style| style.flow.is_some() && style.position == PositionMode::Fixed)
    }

    fn traversal_transform(&self, inherited: Transform2D) -> Transform2D {
        if self.is_viewport_fixed() {
            self.local_transform()
        } else {
            inherited.multiply(self.local_transform())
        }
    }

    fn local_transform(&self) -> Transform2D {
        let style = self.style.unwrap_or_default();
        let Some(matrix) = style.transform else {
            return Transform2D::IDENTITY;
        };
        let origin = style.transform_origin.unwrap_or_default();
        let origin_x = origin.x.resolve(self.bounds.x, self.bounds.width);
        let origin_y = origin.y.resolve(self.bounds.y, self.bounds.height);
        Transform2D {
            e: origin_x,
            f: origin_y,
            ..Transform2D::IDENTITY
        }
        .multiply(matrix)
        .multiply(Transform2D {
            e: -origin_x,
            f: -origin_y,
            ..Transform2D::IDENTITY
        })
    }

    /// Compute a deterministic flex-column/row layout in-place. Existing
    /// absolute bounds are retained for a node without a style and a parent
    /// without layout metadata, preserving old frame producers.
    pub fn layout(&mut self, containing: Rect) {
        // Legacy infallible API: invalid/over-budget source leaves the tree
        // untouched, and renderer commit still rejects it explicitly. New
        // production callers use SkiaRenderer::layout_tree's Result API.
        let _ = layout_tree_with_measurer(self, containing, &mut FallbackTextMeasurer);
    }
}

#[derive(Debug, Clone, Copy)]
struct OverflowClip {
    bounds: Rect,
    radii: [CornerRadius; 4],
    clip_x: bool,
    clip_y: bool,
}

#[derive(Clone, Copy)]
struct WorldOverflowClip {
    clip: OverflowClip,
    transform: Transform2D,
}

impl OverflowClip {
    fn contains(self, x: f32, y: f32) -> bool {
        if self.clip_x && self.clip_y {
            return rounded_rect_contains(self.bounds, x, y, self.radii);
        }
        (!self.clip_x || (x >= self.bounds.x && x < self.bounds.x + self.bounds.width))
            && (!self.clip_y || (y >= self.bounds.y && y < self.bounds.y + self.bounds.height))
    }
}


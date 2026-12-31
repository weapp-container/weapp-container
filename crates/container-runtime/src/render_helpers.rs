use super::*;

pub(super) fn render_bridge_error(error: container_render_skia::RenderError) -> BridgeError {
    let code = match error {
        container_render_skia::RenderError::Unsupported(_) => {
            BridgeErrorCode::UnsupportedCapability
        }
        _ => BridgeErrorCode::Render,
    };
    BridgeError::new(code, error.to_string())
}

pub(super) fn ensure_view_manifest_supported(
    manifest: &ContainerManifestV1,
    native_view: bool,
) -> Result<(), SessionError> {
    let legacy_asset = manifest.assets.iter().any(|asset| {
        asset.path.ends_with(".wxs")
            && !manifest.view_scripts.iter().any(|script| {
                script.id == format!("wxs:{}", asset.path) && script.sha256 == asset.sha256
            })
    });
    if legacy_asset
        || (!native_view
            && (!manifest.view_scripts.is_empty()
                || manifest
                    .templates
                    .iter()
                    .any(|template| !template.wxs_modules.is_empty())))
    {
        return Err(SessionError::UnsupportedCapability(
            "WXS requires an isolated View execution provider; AppService execution is forbidden"
                .into(),
        ));
    }
    Ok(())
}

pub(super) fn ensure_wxml_view_supported(
    ast: &WxmlAst,
    template: &str,
    declared_native_view: bool,
) -> Result<(), BridgeError> {
    fn has_wxs(nodes: &[WxmlNode]) -> bool {
        nodes.iter().any(|node| match node {
            WxmlNode::Element { tag, children, .. } => tag == "wxs" || has_wxs(children),
            _ => false,
        })
    }
    if has_wxs(&ast.nodes) && !declared_native_view {
        return Err(BridgeError::new(
            BridgeErrorCode::UnsupportedCapability,
            format!(
                "template {template} contains WXS, which requires an isolated View execution provider"
            ),
        ));
    }
    Ok(())
}

pub(super) fn use_session_render_resources(
    payload: &Map<String, Value>,
) -> Result<bool, BridgeError> {
    let requested = payload
        .get("useSessionResources")
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| BridgeError::invalid("useSessionResources must be a boolean"))
        })
        .transpose()?
        .unwrap_or(false);
    if requested && payload.contains_key("blobs") {
        return Err(BridgeError::invalid(
            "useSessionResources and explicit blobs are mutually exclusive",
        ));
    }
    Ok(requested)
}

pub(super) fn decode_render_blobs(
    value: Option<&Value>,
) -> Result<BTreeMap<String, Vec<u8>>, BridgeError> {
    let value = value.ok_or_else(|| {
        BridgeError::new(
            BridgeErrorCode::Render,
            "manifest render requires a blobs object with content-addressed bytes",
        )
    })?;
    let entries: Vec<(String, Value)> = match value {
        Value::Object(entries) => entries
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        Value::Array(entries) => entries
            .iter()
            .map(|entry| {
                let object = object_payload(entry)?;
                let hash = object
                    .get("sha256")
                    .or_else(|| object.get("hash"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorCode::Render,
                            "manifest blob entry requires sha256",
                        )
                    })?;
                let bytes = object
                    .get("bytes")
                    .cloned()
                    .ok_or_else(|| BridgeError::invalid("manifest blob entry requires bytes"))?;
                Ok((hash.to_owned(), bytes))
            })
            .collect::<Result<Vec<_>, BridgeError>>()?,
        _ => {
            return Err(BridgeError::invalid(
                "manifest render blobs must be an object or array",
            ));
        }
    };
    let mut blobs = BTreeMap::new();
    for (key, value) in entries {
        let hash = key.strip_prefix("sha256:").unwrap_or(&key);
        if !container_ir::is_sha256(hash) {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                format!("manifest blob key is not a SHA-256 digest: {key}"),
            ));
        }
        let bytes_value = value
            .as_object()
            .and_then(|object| object.get("bytes"))
            .unwrap_or(&value);
        let bytes = match bytes_value {
            // WXML/WXSS IR is canonical UTF-8 JSON, so accepting a string
            // here keeps the bridge convenient for text-oriented hosts while
            // retaining the byte-array form for binary-safe bindings.
            Value::String(source) => source.as_bytes().to_vec(),
            _ => serde_json::from_value::<Vec<u8>>(bytes_value.clone()).map_err(|error| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("manifest blob {key} bytes are invalid: {error}"),
                )
            })?,
        };
        let actual = container_ir::hex_digest(&bytes);
        if actual != hash {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                format!("manifest blob {key} SHA-256 mismatch: expected {hash}, got {actual}"),
            ));
        }
        blobs.insert(format!("sha256:{hash}"), bytes);
    }
    Ok(blobs)
}

pub(super) fn lookup_render_blob<'a>(
    blobs: &'a BTreeMap<String, Vec<u8>>,
    pointer: &str,
) -> Result<&'a [u8], BridgeError> {
    let hash = pointer.strip_prefix("sha256:").ok_or_else(|| {
        BridgeError::new(
            BridgeErrorCode::Render,
            format!("manifest blob pointer must use sha256: prefix: {pointer}"),
        )
    })?;
    if !container_ir::is_sha256(hash) {
        return Err(BridgeError::new(
            BridgeErrorCode::Render,
            format!("manifest blob pointer is not a SHA-256 digest: {pointer}"),
        ));
    }
    blobs.get(pointer).map(Vec::as_slice).ok_or_else(|| {
        BridgeError::new(
            BridgeErrorCode::Render,
            format!("manifest blob {pointer} was not supplied"),
        )
    })
}

pub(super) fn parse_render_viewport(value: Option<&Value>) -> Result<Rect, BridgeError> {
    let defaults = Rect {
        x: 0.0,
        y: 0.0,
        width: 375.0,
        height: 667.0,
    };
    let Some(value) = value else {
        return Ok(defaults);
    };
    let object = object_payload(value)?;
    let number = |key: &str, default: f32| -> Result<f32, BridgeError> {
        let Some(value) = object.get(key) else {
            return Ok(default);
        };
        let value = value.as_f64().ok_or_else(|| {
            BridgeError::invalid(format!("viewport.{key} must be a finite number"))
        })? as f32;
        if !value.is_finite() {
            return Err(BridgeError::invalid(format!(
                "viewport.{key} must be a finite number"
            )));
        }
        Ok(value)
    };
    let viewport = Rect {
        x: number("x", 0.0)?,
        y: number("y", 0.0)?,
        width: number("width", defaults.width)?,
        height: number("height", defaults.height)?,
    };
    SkiaRenderer::validate_viewport(viewport)
        .map_err(|error| BridgeError::new(BridgeErrorCode::Render, error.to_string()))?;
    Ok(viewport)
}

/// Build the data scope visible to a custom component template.
///
/// WXML attributes are the only portable property channel at render time.
/// Parent mustache expressions have already been interpolated before this
/// helper runs, therefore scalar JSON values can be recovered without
/// evaluating JavaScript in the renderer.  Event/directive attributes are
/// routing metadata and never become component data.  Unknown attributes are
/// retained as string properties so hosts can apply the component's declared
/// type conversion later.
pub(super) fn component_scope_data(
    attrs: &BTreeMap<String, String>,
    bound_values: &BTreeMap<String, Value>,
) -> Value {
    let mut scope = Map::new();
    for (name, raw) in attrs {
        if name == "slot"
            || name.starts_with("wx:")
            || name.starts_with("bind")
            || name.starts_with("catch")
            || name.starts_with("capture-bind")
            || name.starts_with("capture-catch")
        {
            continue;
        }
        let value = bound_values
            .get(name)
            .cloned()
            .unwrap_or_else(|| match raw.as_str() {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                "null" => Value::Null,
                _ => raw
                    .parse::<f64>()
                    .ok()
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number)
                    .unwrap_or_else(|| Value::String(raw.clone())),
            });
        scope.insert(name.clone(), value);
    }
    Value::Object(scope)
}

pub(super) fn template_owner_config(template_id: &str) -> String {
    let path = template_id
        .strip_prefix("template:")
        .unwrap_or(template_id)
        .trim_start_matches("./");
    if let Some(path) = path.strip_suffix(".wxml") {
        format!("{path}.json")
    } else {
        format!("{path}.json")
    }
}

pub(super) fn find_component_template<'a>(
    target: &str,
    templates: &'a BTreeMap<String, WxmlAst>,
) -> Option<(String, &'a WxmlAst)> {
    let target = target
        .trim()
        .trim_start_matches("./")
        .trim_start_matches('/');
    if target.starts_with("plugin://") || target.starts_with("npm:") {
        return None;
    }
    let candidates = if target.ends_with(".wxml") {
        vec![target.to_owned()]
    } else {
        vec![
            format!("{target}.wxml"),
            target.to_owned(),
            format!("{target}/index.wxml"),
            format!("{target}/index"),
        ]
    };
    candidates.iter().find_map(|candidate| {
        let id = format!("template:{candidate}");
        templates.get(&id).map(|ast| (id, ast))
    })
}

#[cfg(test)]
pub(super) fn wxml_nodes_to_render(
    nodes: &[WxmlNode],
    styles: &WxssIr,
    viewport: Rect,
    path: &str,
    ancestors: &[WxssSelectorNode],
) -> Result<Vec<RenderNode>, BridgeError> {
    let mut nodes = wxml_nodes_to_render_with_context(
        nodes,
        styles,
        viewport,
        path,
        ancestors,
        None,
        &BTreeMap::new(),
    )?;
    for node in &mut nodes {
        resolve_render_color_inheritance(node, None);
        style_compositing::resolve_tree(node)?;
        style_visibility::resolve_tree(node)?;
        style_text::resolve_tree(node, viewport)?;
        style_flex::resolve_tree(node, viewport)?;
    }
    Ok(nodes)
}

// Resolve foreground, font face and explicit border inheritance after component projection.
// Text, currentColor borders and selector reads must observe the same parent
// chain; geometry/compositing do not become implicitly inherited properties.
pub(super) fn resolve_render_color_inheritance(node: &mut RenderNode, inherited: Option<&str>) {
    resolve_render_paint_inheritance(node, inherited, None);
}

pub(super) fn resolve_render_paint_inheritance(
    node: &mut RenderNode,
    inherited: Option<&str>,
    inherited_style: Option<LayoutStyle>,
) {
    let specified = node.computed_style.get("color").map(String::as_str);
    let color = match specified {
        Some(value) if value.eq_ignore_ascii_case("initial") => Some("black".to_owned()),
        Some(value)
            if value.eq_ignore_ascii_case("inherit")
                || value.eq_ignore_ascii_case("unset")
                || value.eq_ignore_ascii_case("currentcolor") =>
        {
            Some(inherited.unwrap_or("black").to_owned())
        }
        Some(value) => Some(value.to_owned()),
        None => inherited.map(str::to_owned),
    };
    if let Some(color) = color.as_ref() {
        node.computed_style.insert("color".into(), color.clone());
        node.foreground = parse_render_color(color);
    }
    style_borders::resolve_inherited_borders(node, inherited_style);
    let style = node.style;
    for child in &mut node.children {
        for property in ["font-family", "font-weight"] {
            let specified = child.computed_style.get(property);
            if specified.is_none_or(|value| {
                value.eq_ignore_ascii_case("inherit") || value.eq_ignore_ascii_case("unset")
            }) {
                if let Some(value) = node.computed_style.get(property) {
                    child.computed_style.insert(property.into(), value.clone());
                }
            }
        }
        resolve_render_paint_inheritance(child, color.as_deref(), style);
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) struct WxmlSiblingContext {
    pub(super) offset: usize,
    pub(super) total: usize,
}

#[cfg(test)]
pub(super) fn renderable_element_count(node: &WxmlNode) -> usize {
    match node {
        WxmlNode::Element { tag, children, .. } if tag == "block" => {
            children.iter().map(renderable_element_count).sum()
        }
        WxmlNode::Element { .. } => 1,
        WxmlNode::Text { .. } | WxmlNode::Comment { .. } => 0,
    }
}

pub(super) fn keyed_wxml_path_segment(scope: Option<&str>, key: &str) -> String {
    // Older evaluated v1 blobs have no source scope. Preserve their usable
    // key identity while newly evaluated source ASTs namespace each repeat.
    // Both strings are length-prefixed so punctuation in user keys cannot
    // impersonate a nested path or another scope/key pair.
    let scope = scope.unwrap_or("legacy");
    format!("k{}:{}{}:{}", scope.len(), scope, key.len(), key)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) fn wxml_nodes_to_render_with_context(
    nodes: &[WxmlNode],
    styles: &WxssIr,
    viewport: Rect,
    path: &str,
    ancestors: &[WxssSelectorNode],
    context: Option<WxmlSiblingContext>,
    ownership: &BTreeMap<String, RenderOwnership>,
) -> Result<Vec<RenderNode>, BridgeError> {
    let mut output = Vec::new();
    let sibling_count = context
        .map(|context| context.total)
        .unwrap_or_else(|| nodes.iter().map(renderable_element_count).sum());
    let base_offset = context.map(|context| context.offset).unwrap_or(0);
    let mut element_index = 0usize;
    for (index, node) in nodes.iter().enumerate() {
        // Positional paths make an un-keyed repeat cheap to address, but they
        // change whenever an array is reordered. A resolved `wx:key` is a
        // semantic identity, so use it as the path segment and keep generated
        // render-node ids stable across the reorder. The source scope keeps
        // independent repeats with equal keys distinct. This also applies
        // to a keyed `<block>`: the block itself is flattened below, while
        // its children inherit the stable keyed path prefix.
        let segment = match node {
            WxmlNode::Element {
                key: Some(key),
                key_scope,
                ..
            } => keyed_wxml_path_segment(key_scope.as_deref(), key),
            _ => index.to_string(),
        };
        let contribution = renderable_element_count(node);
        let (child_index, child_context) = match node {
            WxmlNode::Element { tag, .. } if tag != "block" => {
                element_index += 1;
                (Some(base_offset + element_index), None)
            }
            WxmlNode::Element { .. } => (
                None,
                Some(WxmlSiblingContext {
                    offset: base_offset + element_index,
                    total: sibling_count,
                }),
            ),
            _ => (None, None),
        };
        let node_path = if path.is_empty() {
            segment
        } else {
            format!("{path}.{segment}")
        };
        output.extend(wxml_node_to_render(
            node,
            styles,
            viewport,
            &node_path,
            ancestors,
            child_index,
            sibling_count,
            child_context,
            ownership,
        )?);
        element_index += contribution.saturating_sub(usize::from(child_index.is_some()));
    }
    Ok(output)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(super) fn wxml_node_to_render(
    node: &WxmlNode,
    styles: &WxssIr,
    viewport: Rect,
    path: &str,
    ancestors: &[WxssSelectorNode],
    child_index: Option<usize>,
    sibling_count: usize,
    child_context: Option<WxmlSiblingContext>,
    ownership: &BTreeMap<String, RenderOwnership>,
) -> Result<Vec<RenderNode>, BridgeError> {
    match node {
        WxmlNode::Comment { .. } => Ok(Vec::new()),
        WxmlNode::Text { value, .. } => {
            let mut text = RenderNode::new(
                format!("text:{path}"),
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                },
            )
            .with_text(value.clone());
            // Anonymous WXML text is paint content, not a public event node.
            // Keep this true for unmanaged templates too: otherwise visible
            // text overflow can invent a target absent from the event graph.
            text.hit_testable = false;
            if let Some(owner) = ownership.get(path) {
                text.event_identity = Some(format!("event:{path}"));
                text.event_owner_scope_id = owner.event_owner.clone();
            }
            Ok(vec![text])
        }
        WxmlNode::Element {
            tag,
            attrs,
            bound_values,
            key,
            children,
            ..
        } => {
            let id = attrs
                .get("id")
                .filter(|id| !id.is_empty())
                .cloned()
                .unwrap_or_else(|| format!("node:{path}"));
            let classes: Vec<String> = attrs
                .get("class")
                .map(|value| value.split_whitespace().map(str::to_owned).collect())
                .unwrap_or_default();
            let dataset = project_dataset(attrs, bound_values);
            let mark = project_mark(attrs, bound_values);
            let selector_node = WxssSelectorNode {
                tag: Some(tag.clone()),
                id: attrs.get("id").cloned(),
                classes: classes.clone(),
                child_index,
                sibling_count: (child_index.is_some() && sibling_count > 0)
                    .then_some(sibling_count),
            };
            let inline = attrs
                .get("style")
                .map(|style| parse_inline_wxss(style))
                .unwrap_or_default();
            let declarations = container_ir::markup::resolve_wxss_style_for_element(
                styles,
                &selector_node,
                ancestors,
                &inline,
                Some(attrs),
            );
            let mut render = RenderNode::new(
                id,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                },
            );
            render.key = key.clone();
            if tag == "scroll-view" {
                // Even an unmanaged template needs a unique occurrence for
                // persistent scrolling when public ids repeat.
                render.event_identity = Some(format!("event:{path}"));
            }
            if let Some(owner) = ownership.get(path) {
                render.event_identity = Some(format!("event:{path}"));
                render.event_owner_scope_id = owner.event_owner.clone();
                render.component_scope_id = owner.component_scope.clone();
            }
            render.tag = Some(tag.clone());
            render.classes = classes;
            render.dataset = dataset;
            render.attributes = attrs.clone();
            render.mark = mark;
            apply_render_declarations(&mut render, declarations, viewport);
            let mut child_ancestors = ancestors.to_vec();
            if tag != "block" {
                child_ancestors.push(selector_node);
            }
            render.children = wxml_nodes_to_render_with_context(
                children,
                styles,
                viewport,
                path,
                &child_ancestors,
                (tag == "block").then_some(child_context).flatten(),
                ownership,
            )?;
            // `<block>` is a structural WXML container. It participates in
            // directive evaluation but does not create a render node or
            // selector target; project its children directly into the parent
            // tree so layout, hit testing and dataset paths match WeChat.
            if tag == "block" {
                return Ok(render.children);
            }
            Ok(vec![render])
        }
    }
}

// Expand component shorthands once, using the same rules as author WXSS.
fn component_defaults(source: &str) -> BTreeMap<String, WxssDeclaration> {
    container_ir::resolve_wxss_style_for_node_with_inline(
        &Default::default(),
        &Default::default(),
        &[],
        &container_ir::parse_inline_wxss(source),
    )
}

static BUTTON_DEFAULTS: std::sync::LazyLock<BTreeMap<String, WxssDeclaration>> =
    std::sync::LazyLock::new(|| {
        component_defaults(concat!(
            "box-sizing:border-box;border-radius:5px;text-align:center;overflow:hidden;",
            "margin-left:auto;margin-right:auto;padding-left:14px;padding-right:14px"
        ))
    });

static INPUT_DEFAULTS: std::sync::LazyLock<BTreeMap<String, WxssDeclaration>> =
    std::sync::LazyLock::new(|| component_defaults("height:1.4em;min-width:0"));

static SLIDER_DEFAULTS: std::sync::LazyLock<BTreeMap<String, WxssDeclaration>> =
    std::sync::LazyLock::new(|| component_defaults("margin:10px 18px"));

pub(super) fn apply_render_declarations(
    render: &mut RenderNode,
    mut declarations: BTreeMap<String, WxssDeclaration>,
    viewport: Rect,
) {
    let slider = render.slider();
    if !declarations.contains_key("height") {
        if let Some(height) = slider
            .map(|s| s.block_size)
            .or_else(|| render.progress_stroke())
        {
            declarations.insert(
                "height".into(),
                WxssDeclaration {
                    property: "height".into(),
                    value: format!("{height}px"),
                    important: false,
                },
            );
        }
    }
    let defaults = if render.tag.as_deref() == Some("button") {
        Some(&*BUTTON_DEFAULTS)
    } else if render.tag.as_deref() == Some("input") {
        Some(&*INPUT_DEFAULTS)
    } else if slider.is_some() {
        Some(&*SLIDER_DEFAULTS)
    } else {
        None
    };
    if let Some(defaults) = defaults {
        // Fill only missing properties: even an explicit zero wins.
        for (property, declaration) in defaults {
            if !declarations.contains_key(property) {
                declarations.insert(property.clone(), declaration.clone());
            }
        }
    }
    let mut style = render_layout_style(&declarations, viewport);
    // 微信原生 WebGL 显式声明 display 后，hidden 切换的是表面而非布局框。
    let native_box = cfg!(all(feature = "native-webgl", target_os = "macos"))
        && render.tag.as_deref() == Some("canvas")
        && matches!(
            render.attributes.get("type").map(String::as_str),
            Some("webgl" | "webgl2")
        )
        && declarations.contains_key("display")
        && std::env::var_os("WEAPP_CONTAINER_WEBGL_COMPOSITE").as_deref()
            == Some(std::ffi::OsStr::new("1"));
    if !native_box
        && render
            .attributes
            .get("hidden")
            .is_some_and(|v| v.is_empty() || v.eq_ignore_ascii_case("true"))
    {
        style.display = DisplayMode::None;
    }
    render.style = Some(style);
    render.background = declarations
        .get("background-color")
        .or_else(|| declarations.get("background"))
        .and_then(|declaration| parse_render_color(&declaration.value));
    render.foreground = declarations
        .get("color")
        .and_then(|declaration| parse_render_color(&declaration.value));
    // Primitive values are immediately useful to typed construction/tests;
    // explicit inheritance and unsupported values resolve after projection.
    render.opacity = declarations
        .get("opacity")
        .and_then(|declaration| container_ir::parse_wxss_opacity(&declaration.value).ok())
        .and_then(|value| match value {
            container_ir::WxssOpacity::Number(number) => Some(number),
            _ => None,
        })
        .unwrap_or(1.0);
    render.z_index = declarations
        .get("z-index")
        .and_then(|declaration| declaration.value.trim().parse::<i32>().ok())
        .unwrap_or(0);
    render.computed_style = declarations
        .into_iter()
        .map(|(property, declaration)| (property, declaration.value))
        .collect();
}

pub(super) fn render_layout_style(
    declarations: &BTreeMap<String, WxssDeclaration>,
    viewport: Rect,
) -> LayoutStyle {
    let signed_length = |property: &str| {
        declarations
            .get(property)
            .and_then(|declaration| parse_wxss_length(&declaration.value).ok())
            .and_then(|length| length.to_px(viewport.width, viewport.height, 16.0))
            .filter(|value| value.is_finite())
    };
    let length = |property: &str| signed_length(property).filter(|value| *value >= 0.0);
    let edge = |property: &str| {
        declarations
            .get(property)
            .and_then(|declaration| parse_edge_insets(&declaration.value, viewport))
    };
    let edge_or_longhands = |property: &str| {
        let fallback = edge(property).unwrap_or(EdgeInsets::ZERO);
        let side = |name: &str| {
            let key = format!("{property}-{name}");
            if property == "margin" {
                signed_length(&key)
            } else {
                length(&key)
            }
        };
        EdgeInsets {
            top: side("top").unwrap_or(fallback.top),
            right: side("right").unwrap_or(fallback.right),
            bottom: side("bottom").unwrap_or(fallback.bottom),
            left: side("left").unwrap_or(fallback.left),
        }
    };
    // Offsets and margins intentionally keep negative values; width, height
    // and padding retain their nonnegative constraints.
    let offset = signed_length;
    let direction = match declarations
        .get("flex-direction")
        .map(|declaration| declaration.value.trim())
    {
        Some("row-reverse") => FlexDirection::RowReverse,
        Some("row") => FlexDirection::Row,
        Some("column-reverse") => FlexDirection::ColumnReverse,
        _ => FlexDirection::Column,
    };
    let position = match declarations
        .get("position")
        .map(|declaration| declaration.value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("relative") => PositionMode::Relative,
        Some("absolute") => PositionMode::Absolute,
        Some("fixed") => PositionMode::Fixed,
        _ => PositionMode::Static,
    };
    LayoutStyle {
        width: length("width"),
        height: length("height"),
        margin: edge_or_longhands("margin"),
        padding: edge_or_longhands("padding"),
        border: style_borders::parse_borders(declarations, viewport),
        box_sizing: match declarations
            .get("box-sizing")
            .map(|value| value.value.trim())
        {
            Some(value) if value.eq_ignore_ascii_case("border-box") => BoxSizing::BorderBox,
            _ => BoxSizing::ContentBox,
        },
        border_radius: parse_border_radii(declarations, viewport),
        direction,
        gap: length("gap").unwrap_or(0.0),
        display: match declarations
            .get("display")
            .map(|declaration| declaration.value.trim())
        {
            Some("none") => DisplayMode::None,
            _ => DisplayMode::Flex,
        },
        position,
        // Computed stacking is lowered after cascade and typed flow, keeping
        // auto distinct from explicit zero and resolving explicit inheritance.
        z_index: None,
        isolation: false,
        top: offset("top"),
        right: offset("right"),
        bottom: offset("bottom"),
        left: offset("left"),
        // The typed transform pass freezes font/viewport units only after
        // typography, then resolves percentages against the final border box.
        transform: None,
        transform_origin: None,
        // Cascaded typed layout is resolved only after inherited typography.
        // Preserve the legacy projection until that final lowering pass.
        flow: None,
    }
}

const CORNERS: [&str; 4] = [
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
];

// Percent radii depend on the final border box, not the page or the
// containing block. Keep previously resolved px/rpx values on mixed axes.
pub(super) fn finish_border_radii(
    style: &mut LayoutStyle,
    computed: &BTreeMap<String, String>,
    bounds: Rect,
) {
    for (corner, key) in style.border_radius.iter_mut().zip(CORNERS) {
        let Some(value) = computed.get(key).filter(|s| s.contains('%')) else {
            continue;
        };
        let mut tokens = value.split_ascii_whitespace();
        let Some(x) = tokens.next() else { continue };
        let y = tokens.next().unwrap_or(x);
        if tokens.next().is_some() {
            continue;
        }
        for (part, side, radius) in [
            (x, bounds.width, &mut corner.x),
            (y, bounds.height, &mut corner.y),
        ] {
            let Ok(length) = parse_wxss_length(part) else {
                continue;
            };
            if length.unit == WxssLengthUnit::Percent {
                let px = (length.value / 100.0) * side;
                if px.is_finite() {
                    *radius = px.max(0.0);
                }
            }
        }
    }
}

pub(super) fn parse_border_radii(
    declarations: &BTreeMap<String, WxssDeclaration>,
    viewport: Rect,
) -> [CornerRadius; 4] {
    let mut radii = declarations
        .get("border-radius")
        .and_then(|declaration| parse_border_radius_shorthand(&declaration.value, viewport))
        .unwrap_or([CornerRadius::ZERO; 4]);
    for (index, property) in CORNERS.into_iter().enumerate() {
        if let Some(radius) = declarations
            .get(property)
            .and_then(|declaration| parse_border_radius_corner(&declaration.value, viewport))
        {
            radii[index] = radius;
        }
    }
    radii
}

pub(super) fn parse_border_radius_shorthand(
    value: &str,
    viewport: Rect,
) -> Option<[CornerRadius; 4]> {
    let (x_values, y_values) = value
        .split_once('/')
        .map(|(x, y)| (x.trim(), y.trim()))
        .unwrap_or((value.trim(), value.trim()));
    let x_values = x_values
        .split_ascii_whitespace()
        .map(|token| parse_radius_length(token, viewport))
        .collect::<Option<Vec<_>>>()?;
    let y_values = y_values
        .split_ascii_whitespace()
        .map(|token| parse_radius_length(token, viewport))
        .collect::<Option<Vec<_>>>()?;
    let x_values = expand_radius_values(x_values)?;
    let y_values = expand_radius_values(y_values)?;
    Some(std::array::from_fn(|index| CornerRadius {
        x: x_values[index],
        y: y_values[index],
    }))
}

pub(super) fn parse_border_radius_corner(value: &str, viewport: Rect) -> Option<CornerRadius> {
    let values = value
        .split_ascii_whitespace()
        .map(|token| parse_radius_length(token, viewport))
        .collect::<Option<Vec<_>>>()?;
    match values.as_slice() {
        [x] => Some(CornerRadius { x: *x, y: *x }),
        [x, y] => Some(CornerRadius { x: *x, y: *y }),
        _ => None,
    }
}

pub(super) fn expand_radius_values(values: Vec<f32>) -> Option<[f32; 4]> {
    match values.as_slice() {
        [one] => Some([*one; 4]),
        [top_bottom, right_left] => Some([*top_bottom, *right_left, *top_bottom, *right_left]),
        [top, right_left, bottom] => Some([*top, *right_left, *bottom, *right_left]),
        [top, right, bottom, left] => Some([*top, *right, *bottom, *left]),
        _ => None,
    }
}

pub(super) fn parse_radius_length(value: &str, viewport: Rect) -> Option<f32> {
    let length = parse_wxss_length(value).ok()?;
    let value = match length.unit {
        WxssLengthUnit::Percent => 0.0, // resolved by finish_border_radii after layout
        _ => length.to_px(viewport.width, viewport.height, 16.0)?,
    };
    value.is_finite().then_some(value.max(0.0))
}
pub(super) fn parse_edge_insets(value: &str, viewport: Rect) -> Option<EdgeInsets> {
    let values = value
        .split_whitespace()
        .map(|part| {
            parse_wxss_length(part)
                .ok()?
                .to_px(viewport.width, viewport.height, 16.0)
        })
        .collect::<Option<Vec<_>>>()?;
    let values = match values.as_slice() {
        [one] => [*one, *one, *one, *one],
        [vertical, horizontal] => [*vertical, *horizontal, *vertical, *horizontal],
        [top, horizontal, bottom] => [*top, *horizontal, *bottom, *horizontal],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => return None,
    };
    Some(EdgeInsets {
        top: values[0],
        right: values[1],
        bottom: values[2],
        left: values[3],
    })
}

pub(super) fn parse_render_color(value: &str) -> Option<Color> {
    let [red, green, blue, alpha] = container_ir::parse_wxss_color(value)?;
    Some(Color {
        red,
        green,
        blue,
        alpha,
    })
}

pub(super) fn min_support(a: CapabilitySupport, b: CapabilitySupport) -> CapabilitySupport {
    fn rank(level: CapabilitySupport) -> u8 {
        match level {
            CapabilitySupport::Unsupported => 0,
            CapabilitySupport::Partial => 1,
            CapabilitySupport::Full => 2,
        }
    }
    if rank(a) <= rank(b) {
        a
    } else {
        b
    }
}

pub(super) fn parse_lifecycle(value: &Value) -> Result<LifecycleEvent, BridgeError> {
    let value = value
        .as_str()
        .ok_or_else(|| BridgeError::invalid("lifecycle event must be a string"))?;
    match value.to_ascii_lowercase().as_str() {
        "launch" => Ok(LifecycleEvent::Launch),
        "show" => Ok(LifecycleEvent::Show),
        "hide" => Ok(LifecycleEvent::Hide),
        "unload" => Ok(LifecycleEvent::Unload),
        _ => Err(BridgeError::invalid(format!(
            "unknown lifecycle event {value}"
        ))),
    }
}

pub(super) fn object_payload(value: &Value) -> Result<&Map<String, Value>, BridgeError> {
    value
        .as_object()
        .ok_or_else(|| BridgeError::invalid("payload must be an object"))
}

/// Apply event propagation control reported by the JavaScript engine to the
/// normalized route returned by `event.batch`. The JS side keeps the event
/// object alive for the whole dispatch and emits a control marker only on the
/// handler that called `stopPropagation` or `stopImmediatePropagation`.
/// Walking nested arrays accommodates both native engines, whose global call
/// ABI returns a one-element value batch, without introducing another bridge
/// round trip.
#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
pub(super) fn trim_event_dispatches_for_control(
    dispatches: &mut Vec<EventDispatch>,
    hook_result: &Value,
) {
    fn visit(value: &Value, dispatches: &[EventDispatch], cutoff: &mut Option<usize>) {
        let Value::Object(object) = value else {
            if let Value::Array(values) = value {
                for value in values {
                    visit(value, dispatches, cutoff);
                    if cutoff.is_some() {
                        break;
                    }
                }
            }
            return;
        };
        let has_stop = object
            .get("propagationStopped")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || object
                .get("immediatePropagationStopped")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        if has_stop
            && object.get("handler").and_then(Value::as_str).is_some()
            && object
                .get("currentTarget")
                .and_then(Value::as_str)
                .is_some()
            && object.get("phase").and_then(Value::as_str).is_some()
        {
            if let Some(index) = event_control_dispatch_index(object, dispatches) {
                *cutoff = Some(cutoff.map_or(index, |previous| previous.min(index)));
            }
            return;
        }
        for value in object.values() {
            visit(value, dispatches, cutoff);
            if cutoff.is_some() {
                break;
            }
        }
    }

    let mut cutoff = None;
    visit(hook_result, dispatches, &mut cutoff);
    if let Some(index) = cutoff {
        dispatches.truncate(index.saturating_add(1));
    }
}

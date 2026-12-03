/// Parse named, hexadecimal and RGB/RGBA colors shared by cascade and painting.
/// `currentcolor` needs the element's computed foreground and is deliberately
/// resolved later. Other CSS color spaces and complex backgrounds require
/// separate renderer capabilities.
pub fn parse_wxss_color(value: &str) -> Option<[u8; 4]> {
    let value = value.trim().to_ascii_lowercase();
    if value == "transparent" {
        return Some([0, 0, 0, 0]);
    }
    if let Some(rgb) = named_wxss_color(&value) {
        return Some([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]);
    }
    if let Some(hex) = value.strip_prefix('#') {
        if !hex.is_ascii() || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = hex.as_bytes();
        return match bytes.len() {
            3 | 4 => {
                let component = |index| {
                    (bytes[index] as char)
                        .to_digit(16)
                        .map(|digit| digit as u8 * 17)
                };
                Some([
                    component(0)?,
                    component(1)?,
                    component(2)?,
                    if bytes.len() == 4 { component(3)? } else { 255 },
                ])
            }
            6 | 8 => {
                let component = |start| u8::from_str_radix(&hex[start..start + 2], 16).ok();
                Some([
                    component(0)?,
                    component(2)?,
                    component(4)?,
                    if bytes.len() == 8 { component(6)? } else { 255 },
                ])
            }
            _ => None,
        };
    }
    parse_wxss_rgb_function(&value)
}

fn parse_css_number(value: &str) -> Option<f32> {
    let bytes = value.as_bytes();
    let mut cursor = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let integer_start = cursor;
    while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
        cursor += 1;
    }
    let mut digits = cursor - integer_start;
    if bytes.get(cursor) == Some(&b'.') {
        cursor += 1;
        let fraction_start = cursor;
        while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
        if cursor == fraction_start {
            return None;
        }
        digits += cursor - fraction_start;
    }
    if digits == 0 {
        return None;
    }
    if matches!(bytes.get(cursor), Some(b'e' | b'E')) {
        cursor += 1;
        if matches!(bytes.get(cursor), Some(b'+' | b'-')) {
            cursor += 1;
        }
        let exponent_start = cursor;
        while bytes.get(cursor).is_some_and(u8::is_ascii_digit) {
            cursor += 1;
        }
        if cursor == exponent_start {
            return None;
        }
    }
    if cursor != bytes.len() {
        return None;
    }
    value.parse::<f32>().ok().filter(|value| value.is_finite())
}

fn parse_wxss_rgb_function(value: &str) -> Option<[u8; 4]> {
    let args = value
        .strip_prefix("rgb(")
        .or_else(|| value.strip_prefix("rgba("))?
        .strip_suffix(')')?;
    let channel = |value: &str| {
        let (number, percent) = value
            .strip_suffix('%')
            .map(|number| (number, true))
            .unwrap_or((value, false));
        let number = parse_css_number(number)?;
        Some(if percent {
            (number.clamp(0.0, 100.0) * 255.0 / 100.0).round() as u8
        } else {
            number.clamp(0.0, 255.0).round() as u8
        })
    };
    let alpha = |value: &str| {
        let (number, scale) = value
            .strip_suffix('%')
            .map(|number| (number, 100.0))
            .unwrap_or((value, 1.0));
        Some((parse_css_number(number)?.clamp(0.0, scale) * 255.0 / scale).round() as u8)
    };
    let (channels, opacity) = if args.contains(',') {
        let values = args.split(',').map(str::trim).collect::<Vec<_>>();
        if !(3..=4).contains(&values.len())
            || !values[..3]
                .iter()
                .all(|value| value.ends_with('%') == values[0].ends_with('%'))
        {
            return None;
        }
        (
            [values[0], values[1], values[2]],
            match values.get(3) {
                Some(value) => Some(alpha(value)?),
                None => None,
            },
        )
    } else {
        let mut parts = args.split('/');
        let values = parts.next()?.split_ascii_whitespace().collect::<Vec<_>>();
        if values.len() != 3 {
            return None;
        }
        let opacity = match parts.next() {
            Some(value) => Some(alpha(value.trim())?),
            None => None,
        };
        if parts.next().is_some() {
            return None;
        }
        ([values[0], values[1], values[2]], opacity)
    };
    Some([
        channel(channels[0])?,
        channel(channels[1])?,
        channel(channels[2])?,
        opacity.unwrap_or(255),
    ])
}

fn named_wxss_color(value: &str) -> Option<u32> {
    Some(match value {
        "aliceblue" => 0xf0f8ff,
        "antiquewhite" => 0xfaebd7,
        "aqua" | "cyan" => 0x00ffff,
        "aquamarine" => 0x7fffd4,
        "azure" => 0xf0ffff,
        "beige" => 0xf5f5dc,
        "bisque" => 0xffe4c4,
        "black" => 0x000000,
        "blanchedalmond" => 0xffebcd,
        "blue" => 0x0000ff,
        "blueviolet" => 0x8a2be2,
        "brown" => 0xa52a2a,
        "burlywood" => 0xdeb887,
        "cadetblue" => 0x5f9ea0,
        "chartreuse" => 0x7fff00,
        "chocolate" => 0xd2691e,
        "coral" => 0xff7f50,
        "cornflowerblue" => 0x6495ed,
        "cornsilk" => 0xfff8dc,
        "crimson" => 0xdc143c,
        "darkblue" => 0x00008b,
        "darkcyan" => 0x008b8b,
        "darkgoldenrod" => 0xb8860b,
        "darkgray" | "darkgrey" => 0xa9a9a9,
        "darkgreen" => 0x006400,
        "darkkhaki" => 0xbdb76b,
        "darkmagenta" => 0x8b008b,
        "darkolivegreen" => 0x556b2f,
        "darkorange" => 0xff8c00,
        "darkorchid" => 0x9932cc,
        "darkred" => 0x8b0000,
        "darksalmon" => 0xe9967a,
        "darkseagreen" => 0x8fbc8f,
        "darkslateblue" => 0x483d8b,
        "darkslategray" | "darkslategrey" => 0x2f4f4f,
        "darkturquoise" => 0x00ced1,
        "darkviolet" => 0x9400d3,
        "deeppink" => 0xff1493,
        "deepskyblue" => 0x00bfff,
        "dimgray" | "dimgrey" => 0x696969,
        "dodgerblue" => 0x1e90ff,
        "firebrick" => 0xb22222,
        "floralwhite" => 0xfffaf0,
        "forestgreen" => 0x228b22,
        "fuchsia" | "magenta" => 0xff00ff,
        "gainsboro" => 0xdcdcdc,
        "ghostwhite" => 0xf8f8ff,
        "gold" => 0xffd700,
        "goldenrod" => 0xdaa520,
        "gray" | "grey" => 0x808080,
        "green" => 0x008000,
        "greenyellow" => 0xadff2f,
        "honeydew" => 0xf0fff0,
        "hotpink" => 0xff69b4,
        "indianred" => 0xcd5c5c,
        "indigo" => 0x4b0082,
        "ivory" => 0xfffff0,
        "khaki" => 0xf0e68c,
        "lavender" => 0xe6e6fa,
        "lavenderblush" => 0xfff0f5,
        "lawngreen" => 0x7cfc00,
        "lemonchiffon" => 0xfffacd,
        "lightblue" => 0xadd8e6,
        "lightcoral" => 0xf08080,
        "lightcyan" => 0xe0ffff,
        "lightgoldenrodyellow" => 0xfafad2,
        "lightgray" | "lightgrey" => 0xd3d3d3,
        "lightgreen" => 0x90ee90,
        "lightpink" => 0xffb6c1,
        "lightsalmon" => 0xffa07a,
        "lightseagreen" => 0x20b2aa,
        "lightskyblue" => 0x87cefa,
        "lightslategray" | "lightslategrey" => 0x778899,
        "lightsteelblue" => 0xb0c4de,
        "lightyellow" => 0xffffe0,
        "lime" => 0x00ff00,
        "limegreen" => 0x32cd32,
        "linen" => 0xfaf0e6,
        "maroon" => 0x800000,
        "mediumaquamarine" => 0x66cdaa,
        "mediumblue" => 0x0000cd,
        "mediumorchid" => 0xba55d3,
        "mediumpurple" => 0x9370db,
        "mediumseagreen" => 0x3cb371,
        "mediumslateblue" => 0x7b68ee,
        "mediumspringgreen" => 0x00fa9a,
        "mediumturquoise" => 0x48d1cc,
        "mediumvioletred" => 0xc71585,
        "midnightblue" => 0x191970,
        "mintcream" => 0xf5fffa,
        "mistyrose" => 0xffe4e1,
        "moccasin" => 0xffe4b5,
        "navajowhite" => 0xffdead,
        "navy" => 0x000080,
        "oldlace" => 0xfdf5e6,
        "olive" => 0x808000,
        "olivedrab" => 0x6b8e23,
        "orange" => 0xffa500,
        "orangered" => 0xff4500,
        "orchid" => 0xda70d6,
        "palegoldenrod" => 0xeee8aa,
        "palegreen" => 0x98fb98,
        "paleturquoise" => 0xafeeee,
        "palevioletred" => 0xdb7093,
        "papayawhip" => 0xffefd5,
        "peachpuff" => 0xffdab9,
        "peru" => 0xcd853f,
        "pink" => 0xffc0cb,
        "plum" => 0xdda0dd,
        "powderblue" => 0xb0e0e6,
        "purple" => 0x800080,
        "rebeccapurple" => 0x663399,
        "red" => 0xff0000,
        "rosybrown" => 0xbc8f8f,
        "royalblue" => 0x4169e1,
        "saddlebrown" => 0x8b4513,
        "salmon" => 0xfa8072,
        "sandybrown" => 0xf4a460,
        "seagreen" => 0x2e8b57,
        "seashell" => 0xfff5ee,
        "sienna" => 0xa0522d,
        "silver" => 0xc0c0c0,
        "skyblue" => 0x87ceeb,
        "slateblue" => 0x6a5acd,
        "slategray" | "slategrey" => 0x708090,
        "snow" => 0xfffafa,
        "springgreen" => 0x00ff7f,
        "steelblue" => 0x4682b4,
        "tan" => 0xd2b48c,
        "teal" => 0x008080,
        "thistle" => 0xd8bfd8,
        "tomato" => 0xff6347,
        "turquoise" => 0x40e0d0,
        "violet" => 0xee82ee,
        "wheat" => 0xf5deb3,
        "white" => 0xffffff,
        "whitesmoke" => 0xf5f5f5,
        "yellow" => 0xffff00,
        "yellowgreen" => 0x9acd32,
        _ => return None,
    })
}

fn selector_specificity(selector: &str) -> (usize, usize, usize) {
    let mut ids = 0;
    let mut classes = 0;
    let mut tags = 0;
    let bytes = selector.as_bytes();
    let mut index = 0;
    if bytes
        .first()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        tags = 1;
        index += 1;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'-' | b'_'))
        {
            index += 1;
        }
    }
    while index < bytes.len() {
        match bytes[index] {
            b'#' => ids += 1,
            b'.' | b':' => classes += 1,
            _ => {}
        }
        index += 1;
    }
    (ids, classes, tags)
}

pub fn wxml_bindings(ast: &WxmlAst) -> Vec<String> {
    let mut bindings = std::collections::BTreeSet::new();
    fn visit(node: &WxmlNode, output: &mut std::collections::BTreeSet<String>) {
        match node {
            WxmlNode::Element {
                bindings, children, ..
            } => {
                output.extend(bindings.iter().cloned());
                children.iter().for_each(|child| visit(child, output));
            }
            WxmlNode::Text { bindings, .. } => output.extend(bindings.iter().cloned()),
            WxmlNode::Comment { .. } => {}
        }
    }
    ast.nodes.iter().for_each(|node| visit(node, &mut bindings));
    bindings.into_iter().collect()
}

/// Expand WXML control-flow directives against a JSON data snapshot.
///
/// This is intentionally a deterministic, host-independent evaluator for the
/// expression subset used by WXML bindings (`foo.bar`, literals, `!`, `&&`,
/// `||`, and equality comparisons).  A JavaScript engine remains responsible
/// for arbitrary page expressions; the helper is useful for pre-rendering,
/// golden tests and hosts that already have a serialized data patch.
pub fn evaluate_wxml(ast: &WxmlAst, data: &Value) -> Result<WxmlAst, MarkupError> {
    validate_wxml(ast)?;
    let context = EvaluationContext::new(data);
    let nodes = evaluate_nodes(&ast.nodes, &context, None, "root", false)?;
    Ok(WxmlAst {
        version: ast.version,
        nodes,
    })
}

/// Evaluate a WXML document and resolve the portable subset of `include` and
/// `template` references. The map accepts either a manifest id
/// (`template:pages/a.wxml`) or its package-relative path (`pages/a.wxml`).
/// Definitions are collected before expansion so a template may be declared
/// after its use. Cycles are rejected with a deterministic syntax error.
pub fn evaluate_wxml_with_templates(
    ast: &WxmlAst,
    data: &Value,
    templates: &BTreeMap<String, WxmlAst>,
) -> Result<WxmlAst, MarkupError> {
    evaluate_wxml_with_templates_from_source(ast, data, templates, None)
}

/// Evaluate a WXML document while identifying the package path of its source
/// file.  This is required for a manifest-backed page or component whose root
/// document contains a relative `<import>`/`<include>`; callers that only have
/// an in-memory fragment can use [`evaluate_wxml_with_templates`] instead.
pub fn evaluate_wxml_with_templates_from_source(
    ast: &WxmlAst,
    data: &Value,
    templates: &BTreeMap<String, WxmlAst>,
    source_path: Option<&str>,
) -> Result<WxmlAst, MarkupError> {
    evaluate_wxml_with_templates_and_provenance(ast, data, templates, source_path)
        .map(|result| result.ast)
}

/// Evaluate once and retain exact data dependencies separately from the AST.
/// The sidecar contains no owner tokens or mutation stamps. Source metadata
/// cannot supply it; only this evaluator constructs the result.
pub fn evaluate_wxml_with_templates_and_provenance(
    ast: &WxmlAst,
    data: &Value,
    templates: &BTreeMap<String, WxmlAst>,
    source_path: Option<&str>,
) -> Result<EvaluatedWxml, MarkupError> {
    if let Some(source) = source_path {
        WxmlLexicalOrigin::from_document(source)?;
        validate_wxml_document_origin(ast, source)?;
    }
    validate_wxml(ast)?;
    for (document, template) in templates {
        validate_wxml(template)?;
        validate_wxml_document_origin(template, &normalize_template_source(document))?;
    }
    // Imports are declarations rather than renderable nodes.  Validate the
    // complete import graph before expansion so a missing target or a cycle
    // is reported even when the imported file only contributes a template
    // that is not invoked by this particular data snapshot.
    validate_import_graph(&ast.nodes, templates, source_path, &mut Vec::new())?;
    let context = EvaluationContext::new(data);
    // Template names are file-scoped in WXML.  A page can use definitions in
    // its own document and in documents reachable through an explicit
    // `<import>` (or a textual `<include>`), but an unrelated manifest blob
    // must not accidentally make a name visible.  The old implementation
    // collected definitions from every entry in `templates`, which made a
    // missing import look like a successful render and diverged from
    // DevTools' lexical import boundary.
    let mut definitions = BTreeMap::new();
    collect_template_scope_definitions(
        &ast.nodes,
        templates,
        source_path,
        &mut definitions,
        &mut Vec::new(),
    )?;
    let environment = TemplateEnvironment {
        templates,
        definitions: &definitions,
        source_path: source_path.map(str::to_owned),
        stack: Vec::new(),
    };
    let nodes = evaluate_nodes(
        &ast.nodes,
        &context,
        Some(&environment),
        &evaluation_source_site("", "document", source_path.unwrap_or("")),
        false,
    )?;
    let attribute_sources = context.attribute_sources.borrow().clone();
    Ok(EvaluatedWxml {
        ast: WxmlAst {
            version: ast.version,
            nodes,
        },
        attribute_sources,
    })
}

/// Source documents cannot claim another document's provenance, even if that
/// other document is part of the same verified pack. Projection consumes the
/// evaluated tree directly and never needs to replay it as a source document.
fn validate_wxml_document_origin(ast: &WxmlAst, document: &str) -> Result<(), MarkupError> {
    fn visit(nodes: &[WxmlNode], document: &str) -> Result<(), MarkupError> {
        for node in nodes {
            if node
                .lexical_origin()
                .is_some_and(|origin| origin.document_id != document)
            {
                return Err(MarkupError::InvalidSyntax {
                    offset: 0,
                    message: "WXML source lexical origin disagrees with its declaring document"
                        .into(),
                });
            }
            if let WxmlNode::Element { children, .. } = node {
                visit(children, document)?;
            }
        }
        Ok(())
    }
    visit(&ast.nodes, document)
}

/// Project light-DOM children into `<slot>` outlets in a custom component
/// template.
///
/// WeChat components use the child element's `slot` attribute to select a
/// named outlet.  A slot with no matching child renders its fallback children;
/// an empty slot disappears.  The component template is cloned while
/// projection is performed, so callers can safely reuse the same parsed AST
/// for multiple component instances.  Named slots are enabled by default;
/// [`project_wxml_slots_with_options`] can model a component that omits
/// `multipleSlots`, in which case every light child is assigned to the default
/// outlet and its `slot` marker is ignored.
pub fn project_wxml_slots(
    component: &WxmlAst,
    light_children: &[WxmlNode],
) -> Result<WxmlAst, MarkupError> {
    project_wxml_slots_with_options(component, light_children, true)
}

/// Variant of [`project_wxml_slots`] that controls named-slot support.
///
/// `multiple_slots` corresponds to the component option commonly named
/// `multipleSlots` in `Component({ options })`.  If it is `false`, named
/// markers on light children do not create separate buckets and all children
/// flow into the default `<slot>` outlet.
pub fn project_wxml_slots_with_options(
    component: &WxmlAst,
    light_children: &[WxmlNode],
    multiple_slots: bool,
) -> Result<WxmlAst, MarkupError> {
    validate_wxml(component)?;
    // Validate the projected children as a standalone fragment.  This keeps
    // malformed input from being hidden by a slot outlet that is never used.
    validate_wxml(&WxmlAst {
        version: component.version,
        nodes: light_children.to_vec(),
    })?;

    let mut buckets: BTreeMap<String, Vec<WxmlNode>> = BTreeMap::new();
    for child in light_children {
        let slot = if multiple_slots {
            assigned_slot_name(child).unwrap_or_default()
        } else {
            String::new()
        };
        buckets
            .entry(slot)
            .or_default()
            .push(strip_slot_assignment(child));
    }

    Ok(WxmlAst {
        version: component.version,
        nodes: project_slot_nodes(&component.nodes, &buckets),
    })
}

/// Return the static slot name assigned to a light child.  Only direct child
/// elements can carry a slot assignment; text and comments belong to the
/// default slot.  Dynamic slot expressions remain literal here because this
/// helper operates on an already parsed component instance and intentionally
/// has no JavaScript evaluation context.
fn assigned_slot_name(node: &WxmlNode) -> Option<String> {
    let WxmlNode::Element { attrs, .. } = node else {
        return None;
    };
    attrs
        .get("slot")
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

/// Remove the routing marker from a projected root node.  `slot` is a
/// component composition attribute, not a renderable DOM/WXML attribute.
fn strip_slot_assignment(node: &WxmlNode) -> WxmlNode {
    let mut cloned = node.clone();
    if let WxmlNode::Element {
        attrs,
        bound_values,
        ..
    } = &mut cloned
    {
        attrs.remove("slot");
        bound_values.remove("slot");
    }
    cloned
}

fn project_slot_nodes(
    nodes: &[WxmlNode],
    buckets: &BTreeMap<String, Vec<WxmlNode>>,
) -> Vec<WxmlNode> {
    let mut output = Vec::new();
    for node in nodes {
        let WxmlNode::Element {
            tag,
            attrs,
            children,
            ..
        } = node
        else {
            output.push(node.clone());
            continue;
        };
        if tag == "slot" {
            let name = attrs
                .get("name")
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
                .unwrap_or_default();
            if let Some(projected) = buckets.get(name).filter(|children| !children.is_empty()) {
                output.extend(projected.iter().cloned());
            } else {
                // Fallback content can itself contain a nested slot.  This is
                // useful for wrappers that provide a named outlet and a
                // default outlet inside its fallback tree.
                output.extend(project_slot_nodes(children, buckets));
            }
            continue;
        }
        let mut cloned = node.clone();
        if let WxmlNode::Element { children, .. } = &mut cloned {
            *children = project_slot_nodes(children, buckets);
        }
        output.push(cloned);
    }
    output
}

#[derive(Clone, Debug)]
struct TemplateDefinition {
    nodes: Vec<WxmlNode>,
    source_path: Option<String>,
}

fn collect_template_definitions(
    nodes: &[WxmlNode],
    source_path: Option<&str>,
    definitions: &mut BTreeMap<String, TemplateDefinition>,
) {
    for node in nodes {
        if let WxmlNode::Element {
            tag,
            attrs,
            children,
            ..
        } = node
        {
            if tag == "template" {
                if let Some(name) = attrs.get("name").filter(|name| !name.trim().is_empty()) {
                    definitions.insert(
                        name.clone(),
                        TemplateDefinition {
                            nodes: children.clone(),
                            source_path: source_path.map(str::to_owned),
                        },
                    );
                }
            }
            collect_template_definitions(children, source_path, definitions);
        }
    }
}

/// Collect the template names visible from one WXML document.
///
/// `<template name="...">` declarations belong to the document that contains
/// them.  Other documents enter the scope only through `<import>` or
/// `<include>` declarations.  `templates` is a package-wide blob map, so it
/// is especially important that this walk does not iterate over every map
/// value: doing that would silently accept a missing import and make a
/// manifest render differently from the WeChat runtime.
fn collect_template_scope_definitions(
    nodes: &[WxmlNode],
    templates: &BTreeMap<String, WxmlAst>,
    source_path: Option<&str>,
    definitions: &mut BTreeMap<String, TemplateDefinition>,
    stack: &mut Vec<String>,
) -> Result<(), MarkupError> {
    // Definitions in the current file are available to all of that file's
    // descendants, including declarations that appear after a call site.
    collect_template_definitions(nodes, source_path, definitions);

    for node in nodes {
        let WxmlNode::Element {
            tag,
            attrs,
            children,
            ..
        } = node
        else {
            continue;
        };

        let imported = match tag.as_str() {
            "import" | "include" => attrs.get("src"),
            _ => None,
        };
        if let Some(source) = imported {
            let (resolved_source, template) =
                template_lookup_with_source(templates, source_path, source).ok_or_else(|| {
                    MarkupError::InvalidSyntax {
                        offset: 0,
                        message: format!("WXML {tag} target not found: {source}"),
                    }
                })?;
            let key = format!("{tag}:{resolved_source}");
            if stack.contains(&key) {
                // `validate_import_graph` already reports import cycles with
                // its canonical diagnostic.  Includes can participate in the
                // same graph, however, and need a deterministic guard here
                // before recursively collecting definitions.
                return Err(MarkupError::InvalidSyntax {
                    offset: 0,
                    message: format!("WXML {tag} cycle detected at {source}"),
                });
            }
            stack.push(key);
            collect_template_scope_definitions(
                &template.nodes,
                templates,
                Some(&resolved_source),
                definitions,
                stack,
            )?;
            stack.pop();
        }

        // Imports/includes can be nested below a conditional or a named
        // template declaration.  The package graph is validated before data
        // evaluation, so their declarations are visible independently of
        // which branch happens to render for this snapshot.
        collect_template_scope_definitions(children, templates, source_path, definitions, stack)?;
    }
    Ok(())
}

/// Resolve a WXML import/include relative to the file that declares it and
/// return the canonical package path alongside the AST.  The old lookup only
/// normalized `./`, so an import nested in `pages/home/index.wxml` incorrectly
/// searched the package root for `../shared/item.wxml`.  WeChat resolves these
/// references from the declaring WXML file's directory.
fn template_lookup_with_source<'a>(
    templates: &'a BTreeMap<String, WxmlAst>,
    source_path: Option<&str>,
    source: &str,
) -> Option<(String, &'a WxmlAst)> {
    let source = source.trim();
    // Strip the manifest alias before joining with the declaring file, while
    // retaining leading `..` segments.  Normalizing the relative source in
    // isolation would discard a leading parent segment before it can be
    // applied to the base directory.
    let relative_source = source
        .trim_start_matches("./")
        .strip_prefix("template:")
        .unwrap_or_else(|| source.trim_start_matches("./"));
    let normalized = normalize_template_source(source);
    let mut candidates = Vec::new();
    if let Some(base) = source_path {
        let base = normalize_template_source(base);
        let directory = base.rsplit_once('/').map(|(directory, _)| directory);
        let joined = if source.starts_with('/') {
            normalize_template_source(source.trim_start_matches('/'))
        } else if let Some(directory) = directory {
            normalize_template_source(&format!("{directory}/{relative_source}"))
        } else {
            normalized.clone()
        };
        candidates.push(joined);
    }
    candidates.push(normalized);

    for candidate in candidates {
        if let Some(ast) = templates.get(&candidate) {
            return Some((candidate, ast));
        }
        let alias = format!("template:{candidate}");
        if let Some(ast) = templates.get(&alias) {
            return Some((candidate, ast));
        }
    }
    None
}

fn normalize_template_source(source: &str) -> String {
    let source = source
        .trim()
        .trim_start_matches("./")
        // Manifest maps commonly expose both `pages/foo.wxml` and
        // `template:pages/foo.wxml` aliases.  Keep the graph key canonical so
        // alternating aliases cannot bypass the recursive import/include
        // guard.
        .strip_prefix("template:")
        .unwrap_or_else(|| source.trim().trim_start_matches("./"));
    let mut parts = Vec::new();
    for part in source.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// Validate every WXML `<import src="..." />` declaration and reject cycles.
/// Imports contribute named template definitions to the caller's scope but do
/// not produce a render node.  Keeping this check separate from expansion
/// makes malformed package graphs deterministic even when a branch is not
/// selected by the current data snapshot.
fn validate_import_graph(
    nodes: &[WxmlNode],
    templates: &BTreeMap<String, WxmlAst>,
    source_path: Option<&str>,
    stack: &mut Vec<String>,
) -> Result<(), MarkupError> {
    for node in nodes {
        let WxmlNode::Element {
            tag,
            attrs,
            children,
            ..
        } = node
        else {
            continue;
        };
        if tag == "import" {
            let source = attrs.get("src").ok_or_else(|| MarkupError::InvalidSyntax {
                offset: 0,
                message: "WXML import requires src".into(),
            })?;
            let (resolved_source, imported) =
                template_lookup_with_source(templates, source_path, source).ok_or_else(|| {
                    MarkupError::InvalidSyntax {
                        offset: 0,
                        message: format!("WXML import target not found: {source}"),
                    }
                })?;
            let key = format!("import:{resolved_source}");
            if stack.contains(&key) {
                return Err(MarkupError::InvalidSyntax {
                    offset: 0,
                    message: format!("WXML import cycle detected at {source}"),
                });
            }
            stack.push(key);
            validate_import_graph(&imported.nodes, templates, Some(&resolved_source), stack)?;
            stack.pop();
        }
        // Imports may occur in a template body as well as at document root;
        // walking every child keeps the graph validation independent of
        // whether that template is selected at runtime.
        validate_import_graph(children, templates, source_path, stack)?;
    }
    Ok(())
}

/// File and invocation context carried alongside the current data scope.
/// Template/include expansion happens during evaluation, after a loop has
/// installed its aliases and after a conditional branch has been selected.
/// Keeping these in the same traversal avoids evaluating a template against
/// an outer page scope, or interpreting its rendered text a second time.
#[derive(Clone)]
struct TemplateEnvironment<'a> {
    templates: &'a BTreeMap<String, WxmlAst>,
    definitions: &'a BTreeMap<String, TemplateDefinition>,
    source_path: Option<String>,
    stack: Vec<String>,
}

impl TemplateEnvironment<'_> {
    fn enter(&self, key: String, source_path: Option<&str>) -> Result<Self, MarkupError> {
        if let Some(document) = source_path {
            WxmlLexicalOrigin::from_document(document)?;
        }
        if self.stack.len() >= 32 {
            return Err(MarkupError::InvalidSyntax {
                offset: 0,
                message: "WXML template expansion exceeded the maximum depth".into(),
            });
        }
        let mut nested = self.clone();
        nested.stack.push(key);
        nested.source_path = source_path.map(str::to_owned);
        Ok(nested)
    }
}

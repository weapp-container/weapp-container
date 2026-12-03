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

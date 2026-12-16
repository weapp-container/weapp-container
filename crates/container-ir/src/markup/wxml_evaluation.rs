fn evaluate_nodes(
    nodes: &[WxmlNode],
    context: &EvaluationContext,
    environment: Option<&TemplateEnvironment<'_>>,
    source_site: &str,
    preserve_text_whitespace: bool,
) -> Result<Vec<WxmlNode>, MarkupError> {
    let mut output = Vec::new();
    let mut conditional_chain = false;
    let mut branch_taken = false;
    for (source_index, node) in nodes.iter().enumerate() {
        let node_site = evaluation_source_site(source_site, "node", &source_index.to_string());
        // Formatting whitespace (and comments) between sibling conditional
        // elements does not terminate a wx:if/wx:elif/wx:else chain in the
        // DevTools runtime. Preserve the chain state, then let evaluate_node
        // omit source formatting after its original position was assigned.
        let formatting_separator = match node {
            WxmlNode::Comment { .. } => true,
            WxmlNode::Text { value, .. } => value.trim().is_empty(),
            WxmlNode::Element { .. } => false,
        };
        if formatting_separator {
            output.extend(evaluate_node(
                node,
                context,
                environment,
                &node_site,
                preserve_text_whitespace,
            )?);
            continue;
        }
        let Some(directives) = element_directives(node) else {
            conditional_chain = false;
            branch_taken = false;
            output.extend(evaluate_node(
                node,
                context,
                environment,
                &node_site,
                preserve_text_whitespace,
            )?);
            continue;
        };
        // A loop introduces the item/index scope before a same-node wx:if
        // or template invocation can read it. Each iteration evaluates its
        // own conditional; sibling branch state never leaks across items.
        if directives.for_expr.is_some() {
            conditional_chain = false;
            branch_taken = false;
            output.extend(evaluate_node(
                node,
                context,
                environment,
                &node_site,
                preserve_text_whitespace,
            )?);
            continue;
        }
        let is_conditional = directives.if_expr.is_some()
            || directives.elif_expr.is_some()
            || directives.else_branch;
        if !is_conditional {
            conditional_chain = false;
            branch_taken = false;
            output.extend(evaluate_node(
                node,
                context,
                environment,
                &node_site,
                preserve_text_whitespace,
            )?);
            continue;
        }
        if directives.if_expr.is_some() {
            conditional_chain = true;
            branch_taken = false;
        } else if !conditional_chain {
            return Err(MarkupError::InvalidSyntax {
                offset: 0,
                message: "wx:elif/wx:else must follow wx:if in the same sibling list".into(),
            });
        }
        if branch_taken {
            continue;
        }
        let matches = if let Some(expression) = directives.if_expr.as_deref() {
            evaluate_expression(expression, context).map(|value| truthy(&value))?
        } else if let Some(expression) = directives.elif_expr.as_deref() {
            evaluate_expression(expression, context).map(|value| truthy(&value))?
        } else {
            true
        };
        if matches {
            branch_taken = true;
            output.extend(evaluate_node(
                node,
                context,
                environment,
                &node_site,
                preserve_text_whitespace,
            )?);
        }
    }
    Ok(output)
}

fn element_directives(node: &WxmlNode) -> Option<&WxmlDirectives> {
    match node {
        WxmlNode::Element { directives, .. } => Some(directives),
        _ => None,
    }
}

fn evaluate_node(
    node: &WxmlNode,
    context: &EvaluationContext,
    environment: Option<&TemplateEnvironment<'_>>,
    source_site: &str,
    preserve_text_whitespace: bool,
) -> Result<Vec<WxmlNode>, MarkupError> {
    // Known source documents always generate their own provenance. Anonymous
    // fragments can retain already evaluated metadata for callers which clone
    // and project trees without a source-document evaluation environment.
    let lexical_origin = environment
        .and_then(|environment| environment.source_path.as_deref())
        .map(|document| WxmlLexicalOrigin {
            document_id: document.into(),
        })
        .or_else(|| node.lexical_origin().cloned());
    match node {
        WxmlNode::Comment { value, .. } => Ok(vec![WxmlNode::Comment {
            value: value.clone(),
            lexical_origin,
        }]),
        WxmlNode::Text {
            value, bindings, ..
        } if !preserve_text_whitespace
            && bindings.is_empty()
            && value.trim().is_empty()
            && (value.contains('\r') || value.contains('\n')) =>
        {
            // The parser keeps source indentation lossless. It is not a
            // renderable text block, but must be removed only after
            // evaluate_nodes assigns identities from original source indices.
            // Text-element subtrees, single-line spaces, and binding results
            // remain explicit text. Retained binding metadata distinguishes
            // a previously evaluated newline from source formatting.
            Ok(Vec::new())
        }
        WxmlNode::Text {
            value, bindings, ..
        } => Ok(vec![WxmlNode::Text {
            value: interpolate(value, context)?,
            // Retain source bindings for dependency tracking; rendered data
            // is never interpreted again as binding source.
            bindings: merge_bindings(bindings, bindings_in(value)),
            lexical_origin,
        }]),
        WxmlNode::Element {
            tag,
            attrs,
            bound_values,
            bindings,
            directives,
            key,
            key_scope,
            source_site: existing_source_site,
            children,
            ..
        } => {
            // Projection and component expansion may reuse an evaluated
            // subtree in another render position. Its declaration identity
            // must follow that subtree rather than the new sibling index.
            let source_site = existing_source_site.as_deref().unwrap_or(source_site);
            if let Some(expression) = directives.for_expr.as_deref() {
                let collection_origin = source_origin(expression, context, false);
                let collection = evaluate_expression(expression, context)?;
                let collection_is_array = collection.is_array();
                let entries = match collection {
                    Value::Array(values) => values
                        .into_iter()
                        .enumerate()
                        .map(|(index, value)| (Value::from(index), value))
                        .collect::<Vec<_>>(),
                    Value::Object(values) => values
                        .into_iter()
                        .map(|(key, value)| (Value::String(key), value))
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                };
                let item_name = directives.for_item.as_deref().unwrap_or("item");
                let index_name = directives.for_index.as_deref().unwrap_or("index");
                let mut expanded = Vec::new();
                for (index, item) in entries {
                    let loop_context = context
                        .with_origin(
                            item_name,
                            item.clone(),
                            collection_origin.member(&value_to_string(&index), collection_is_array),
                        )
                        .with(index_name, index.clone());
                    let mut clean = directives.clone();
                    clean.for_expr = None;
                    clean.for_item = None;
                    clean.for_index = None;
                    clean.for_key = None;
                    let resolved_key = directives
                        .for_key
                        .as_deref()
                        .map(|expression| evaluate_loop_key(expression, &item, &loop_context))
                        .transpose()?
                        .flatten();
                    let iteration_site = if let Some(key) = &resolved_key {
                        evaluation_source_site(source_site, "repeat-key", key)
                    } else {
                        evaluation_source_site(
                            source_site,
                            "repeat-index",
                            &value_to_string(&index),
                        )
                    };
                    let rendered = WxmlNode::Element {
                        tag: tag.clone(),
                        lexical_origin: lexical_origin.clone(),
                        // Preserve the original binding until the node's
                        // own evaluation. Interpolating here and recursing
                        // would reinterpret a data string such as {{name}}.
                        attrs: attrs.clone(),
                        bound_values: bound_values.clone(),
                        bindings: bindings_in_attrs(attrs),
                        directives: clean,
                        key_scope: resolved_key.as_ref().map(|_| source_site.to_owned()),
                        key: resolved_key,
                        // The recursion assigns this iteration's occurrence
                        // below its key/index before evaluating descendants.
                        source_site: None,
                        children: children.clone(),
                    };
                    expanded.extend(evaluate_nodes(
                        std::slice::from_ref(&rendered),
                        &loop_context,
                        environment,
                        &iteration_site,
                        preserve_text_whitespace,
                    )?);
                }
                return Ok(expanded);
            }
            if let Some(environment) = environment {
                if let Some(rendered) = evaluate_template_node(
                    tag,
                    attrs,
                    context,
                    environment,
                    source_site,
                    preserve_text_whitespace,
                )? {
                    if key.is_some() && !rendered.is_empty() {
                        // A template/include can yield several roots. Keep
                        // their shared repeat identity on a transparent block
                        // so every root inherits the same stable key prefix.
                        return Ok(vec![WxmlNode::Element {
                            tag: "block".into(),
                            lexical_origin,
                            attrs: BTreeMap::new(),
                            bound_values: BTreeMap::new(),
                            bindings: Vec::new(),
                            directives: WxmlDirectives::default(),
                            key: key.clone(),
                            key_scope: key_scope.clone(),
                            source_site: Some(source_site.to_owned()),
                            children: rendered,
                        }]);
                    }
                    return Ok(rendered);
                }
            }
            let mut rendered_attrs = BTreeMap::new();
            let mut rendered_bound_values = BTreeMap::new();
            for (name, source) in attrs {
                let rendered = if name.starts_with("wx:") {
                    source.clone()
                } else if let Some(value) = bound_values.get(name) {
                    // An evaluated binding can itself contain mustache text.
                    // Preserve its value instead of executing that text when
                    // an evaluated subtree is passed through another scope.
                    rendered_bound_values.insert(name.clone(), value.clone());
                    // Reused evaluated light content keeps its original task's
                    // sidecar; source-supplied boundValues gain no provenance.
                    binding_provenance::record(
                        context,
                        source_site,
                        name,
                        BindingOrigin::unsupported(),
                    );
                    source.clone()
                } else if let Some(expression) = single_mustache_expression(source) {
                    // Resolve once in the current loop/template scope, using
                    // the same value for the legacy string and typed channel.
                    let value = evaluate_expression(expression, context)?;
                    binding_provenance::record(
                        context,
                        source_site,
                        name,
                        source_origin(expression, context, false),
                    );
                    let rendered = value_to_string(&value);
                    rendered_bound_values.insert(name.clone(), value);
                    rendered
                } else {
                    interpolate(source, context)?
                };
                rendered_attrs.insert(name.clone(), rendered);
            }
            let rendered_children = evaluate_nodes(
                children,
                context,
                environment,
                source_site,
                preserve_text_whitespace || tag == "text",
            )?;
            Ok(vec![WxmlNode::Element {
                tag: tag.clone(),
                lexical_origin,
                bindings: merge_bindings(bindings, bindings_in_attrs(&rendered_attrs)),
                attrs: rendered_attrs,
                bound_values: rendered_bound_values,
                directives: directives.clone(),
                key: key.clone(),
                key_scope: key_scope.clone(),
                source_site: Some(source_site.to_owned()),
                children: rendered_children,
            }])
        }
    }
}

fn bindings_in_attrs(attrs: &BTreeMap<String, String>) -> Vec<String> {
    attrs
        .values()
        .flat_map(|value| bindings_in(value))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn merge_bindings(existing: &[String], discovered: Vec<String>) -> Vec<String> {
    existing
        .iter()
        .cloned()
        .chain(discovered)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Locate a mustache terminator outside strings and object literals. The
/// expression parser owns grammar validation; this scanner only preserves
/// the complete binding source for it, including `'}}'` and nested objects.
fn find_mustache_end(source: &str) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    let mut braces = 0usize;
    for (offset, character) in source.char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' => quote = Some(character),
            '{' => braces += 1,
            '}' if braces > 0 => braces -= 1,
            '}' if source[offset..].starts_with("}}") => return Some(offset),
            _ => {}
        }
    }
    None
}

fn single_mustache_expression(source: &str) -> Option<&str> {
    // Do not trim the attribute: surrounding whitespace and mixed literal
    // text are meaningful string content, not a typed binding.
    let after = source.strip_prefix("{{")?;
    let end = find_mustache_end(after)?;
    after[end + 2..].is_empty().then(|| after[..end].trim())
}

fn interpolate(source: &str, context: &EvaluationContext) -> Result<String, MarkupError> {
    let mut output = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("{{") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = find_mustache_end(after) else {
            return Err(MarkupError::InvalidSyntax {
                offset: 0,
                message: "unterminated WXML mustache expression".into(),
            });
        };
        let expression = after[..end].trim();
        let value = evaluate_expression(expression, context)?;
        output.push_str(&value_to_string(&value));
        rest = &after[end + 2..];
    }
    output.push_str(rest);
    Ok(output)
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value
            .as_f64()
            .map(expression_number_string)
            .unwrap_or_else(|| value.to_string()),
        Value::String(value) => value.clone(),
        Value::Array(_) | Value::Object(_) => expression_json_string(value),
    }
}

/// JSON data inside a WXML string uses the same JavaScript number formatting
/// as a scalar binding. serde_json retains an internal integer/float variant;
/// serializing an evaluated object directly would expose `1.0` for a literal
/// `1`, even though both are the same JavaScript Number.
fn expression_json_string(value: &Value) -> String {
    match value {
        Value::Number(_) => value_to_string(value),
        Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(expression_json_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        Value::Object(values) => format!(
            "{{{}}}",
            values
                .iter()
                .map(|(key, value)| format!(
                    "{}:{}",
                    serde_json::to_string(key).expect("a string always serializes as JSON"),
                    expression_json_string(value)
                ))
                .collect::<Vec<_>>()
                .join(",")
        ),
        _ => serde_json::to_string(value).expect("a JSON value always serializes"),
    }
}

/// Resolve a repeated item's `wx:key` value.  WeChat treats `*this` as the
/// item itself and otherwise reads the named property from an object item.  A
/// dotted expression is also accepted for compiler-generated WXML; it is
/// evaluated against the loop context so `item.id` remains useful when the
/// caller explicitly names the loop variable.
///
/// A missing object property returns `Ok(None)` so the repeat keeps its index
/// identity. An explicit null is still an empty key and can collide with
/// another empty key; that is a present value, not an absent field.
fn evaluate_loop_key(
    expression: &str,
    item: &Value,
    context: &EvaluationContext,
) -> Result<Option<String>, MarkupError> {
    let expression = expression.trim();
    if expression.is_empty() {
        return Err(MarkupError::InvalidSyntax {
            offset: 0,
            message: "WXML wx:key expression cannot be empty".into(),
        });
    }
    let value = if expression == "*this" {
        item.clone()
    } else if !expression.contains('.') {
        match item {
            Value::Object(values) => match values.get(expression) {
                Some(value) => value.clone(),
                None => return Ok(None),
            },
            _ => evaluate_expression(expression, context)?,
        }
    } else {
        evaluate_expression(expression, context)?
    };
    Ok(Some(value_to_string(&value)))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
        Value::String(value) => !value.is_empty(),
        // JavaScript objects are truthy, including empty arrays/objects.
        Value::Array(_) | Value::Object(_) => true,
    }
}

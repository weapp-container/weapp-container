fn evaluate_template_node(
    tag: &str,
    attrs: &BTreeMap<String, String>,
    context: &EvaluationContext,
    environment: &TemplateEnvironment<'_>,
    source_site: &str,
    preserve_text_whitespace: bool,
) -> Result<Option<Vec<WxmlNode>>, MarkupError> {
    let source_path = environment.source_path.as_deref();
    match tag {
        "include" | "import" => {
            let source = attrs.get("src").ok_or_else(|| MarkupError::InvalidSyntax {
                offset: 0,
                message: format!("WXML {tag} requires src"),
            })?;
            let (resolved_source, document) =
                template_lookup_with_source(environment.templates, source_path, source)
                    .ok_or_else(|| MarkupError::InvalidSyntax {
                        offset: 0,
                        message: format!("WXML {tag} target not found: {source}"),
                    })?;
            if tag == "import" {
                return Ok(Some(Vec::new()));
            }
            let key = format!("include:{resolved_source}");
            if environment.stack.contains(&key) {
                return Err(MarkupError::InvalidSyntax {
                    offset: 0,
                    message: format!("WXML include cycle detected at {source}"),
                });
            }
            let nested = environment.enter(key, Some(&resolved_source))?;
            Ok(Some(evaluate_nodes(
                &document.nodes,
                context,
                Some(&nested),
                &evaluation_source_site(source_site, "include", &resolved_source),
                preserve_text_whitespace,
            )?))
        }
        "template" => {
            if attrs.contains_key("name") {
                return Ok(Some(Vec::new()));
            }
            let Some(template_name) = attrs.get("is") else {
                return Ok(None);
            };
            let name = interpolate(template_name, context)?;
            let name = name.trim();
            let definition =
                environment
                    .definitions
                    .get(name)
                    .ok_or_else(|| MarkupError::InvalidSyntax {
                        offset: 0,
                        message: format!("WXML template target not found: {name}"),
                    })?;
            let defining_source = definition.source_path.as_deref().or(source_path);
            let key = format!("template:{}:{name}", defining_source.unwrap_or(""));
            if environment.stack.contains(&key) {
                return Err(MarkupError::InvalidSyntax {
                    offset: 0,
                    message: format!("WXML template cycle detected at {name}"),
                });
            }
            let template_context = template_data_context(attrs, context)?;
            let nested = environment.enter(key.clone(), defining_source)?;
            Ok(Some(strip_control_directives(evaluate_nodes(
                &definition.nodes,
                &template_context,
                Some(&nested),
                &evaluation_source_site(source_site, "template", &key),
                preserve_text_whitespace,
            )?)))
        }
        _ => Ok(None),
    }
}

/// Resolve the `data` attribute of a named template invocation.  WeChat
/// templates pass object members into the template scope; both
/// `data="{{item}}"` and the documented spread form
/// `data="{{...item}}"` are accepted.  Keeping the caller's values as a
/// fallback preserves the existing behavior for invocations without `data`
/// while allowing passed members to override them.
fn template_data_context(
    attrs: &BTreeMap<String, String>,
    context: &EvaluationContext,
) -> Result<EvaluationContext, MarkupError> {
    let Some(raw) = attrs.get("data") else {
        return Ok(context.clone());
    };
    let expression = raw.trim();
    let expression = expression
        .strip_prefix("{{")
        .and_then(|value| value.strip_suffix("}}"))
        .map(str::trim)
        .unwrap_or(expression);
    if expression.is_empty() {
        return Err(MarkupError::InvalidSyntax {
            offset: 0,
            message: "WXML template data expression cannot be empty".into(),
        });
    }
    let value = evaluate_template_data(expression, context)?;
    let Value::Object(values) = value else {
        return Err(MarkupError::InvalidSyntax {
            offset: 0,
            message: "WXML template data must evaluate to an object".into(),
        });
    };
    let origin = binding_provenance::template_origin(expression, context);
    let mut next = context.clone();
    for (key, value) in values {
        let member = origin.member(&key, false);
        let member =
            if origin.direct() || ((value.is_object() || value.is_array()) && member.direct()) {
                member
            } else {
                BindingOrigin::unsupported()
            };
        next.origins.insert(key.clone(), member);
        next.values.insert(key, value);
    }
    Ok(next)
}

/// Evaluate ordinary expressions and the unbraced object shorthand accepted
/// by WXML template data. Both forms use the expression grammar: a colon in
/// a conditional or quoted string must never be mistaken for a property key.
fn evaluate_template_data(source: &str, context: &EvaluationContext) -> Result<Value, MarkupError> {
    let tokens = ExpressionLexer::new(source).tokenize()?;
    let ordinary_error = match ExpressionParser::new(tokens.clone()).parse() {
        Ok(expression) => return expression.evaluate(&context.values, 0)?.into_json(),
        Err(error) => error,
    };

    // Only a source which is not an ordinary expression can be shorthand.
    // Wrap its tokens instead of splitting on punctuation, preserving nested
    // objects, ternaries, computed keys, escapes and the original offsets.
    let mut tokens = tokens;
    tokens.insert(
        0,
        ExpressionToken {
            kind: ExpressionTokenKind::Symbol("{"),
            offset: 0,
        },
    );
    let end = tokens.pop().expect("the lexer always emits an end token");
    tokens.push(ExpressionToken {
        kind: ExpressionTokenKind::Symbol("}"),
        offset: end.offset,
    });
    tokens.push(end);
    let expression = ExpressionParser::new(tokens)
        .parse()
        .map_err(|_| ordinary_error)?;
    let Expression::Object(entries) = expression else {
        unreachable!("a wrapped shorthand parses as an object literal")
    };
    let mut values = BTreeMap::new();
    for entry in entries {
        match entry {
            ExpressionObjectEntry::Value(key, value) => {
                values.insert(
                    key.evaluate(&context.values, 0)?.string(),
                    value.evaluate(&context.values, 0)?,
                );
            }
            ExpressionObjectEntry::Spread(value) => match value.evaluate(&context.values, 0)? {
                ExpressionValue::Json(Value::Object(entries)) => {
                    values.extend(
                        entries
                            .iter()
                            .map(|(key, value)| (key.clone(), ExpressionValue::from_json(value))),
                    );
                }
                ExpressionValue::Object(entries) => {
                    values.extend(
                        entries
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone())),
                    );
                }
                _ => {
                    return Err(expression_error(
                        0,
                        "WXML template data spread must evaluate to an object",
                    ))
                }
            },
        }
    }
    ExpressionValue::Object(std::rc::Rc::new(values)).into_json()
}

/// Remove directives that have already been evaluated in a named template.
/// Event directives remain intact because they are consumed by the view/event
/// layer after expansion.
fn strip_control_directives(nodes: Vec<WxmlNode>) -> Vec<WxmlNode> {
    nodes
        .into_iter()
        .map(|mut node| {
            if let WxmlNode::Element {
                directives,
                children,
                ..
            } = &mut node
            {
                directives.if_expr = None;
                directives.elif_expr = None;
                directives.else_branch = false;
                directives.for_expr = None;
                directives.for_item = None;
                directives.for_index = None;
                directives.for_key = None;
                *children = strip_control_directives(std::mem::take(children));
            }
            node
        })
        .collect()
}

#[derive(Clone, Debug)]
struct EvaluationContext {
    values: Map<String, Value>,
    origins: BTreeMap<String, BindingOrigin>,
    attribute_sources: std::rc::Rc<std::cell::RefCell<Vec<WxmlAttributeSource>>>,
}

impl EvaluationContext {
    fn new(data: &Value) -> Self {
        let values = match data {
            Value::Object(values) => values.clone(),
            _ => Map::new(),
        };
        let origins = values
            .keys()
            .map(|name| (name.clone(), BindingOrigin::root(name)))
            .collect();
        Self {
            values,
            origins,
            attribute_sources: Default::default(),
        }
    }

    fn with(&self, key: &str, value: Value) -> Self {
        self.with_origin(key, value, BindingOrigin::literal())
    }

    fn with_origin(&self, key: &str, value: Value, origin: BindingOrigin) -> Self {
        let mut next = self.clone();
        next.values.insert(key.to_owned(), value);
        next.origins.insert(key.to_owned(), origin);
        next
    }
}

fn evaluation_source_site(parent: &str, kind: &str, value: &str) -> String {
    format!("{parent}/{kind}{}:{value}", value.len())
}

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
                        .transpose()?;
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
fn evaluate_loop_key(
    expression: &str,
    item: &Value,
    context: &EvaluationContext,
) -> Result<String, MarkupError> {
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
            Value::Object(values) => values.get(expression).cloned().unwrap_or(Value::Null),
            _ => evaluate_expression(expression, context)?,
        }
    } else {
        evaluate_expression(expression, context)?
    };
    Ok(value_to_string(&value))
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

/// Parse the complete portable expression before evaluating it. Parsing and
/// evaluation are separate so short-circuited branches retain syntax checking
/// without evaluating their values. No function calls or host code execute.
fn evaluate_expression(
    expression: &str,
    context: &EvaluationContext,
) -> Result<Value, MarkupError> {
    let tokens = ExpressionLexer::new(expression).tokenize()?;
    let ast = ExpressionParser::new(tokens).parse()?;
    ast.evaluate(&context.values, 0)?.into_json()
}

const MAX_EXPRESSION_DEPTH: usize = 256;

fn expression_error(offset: usize, message: impl Into<String>) -> MarkupError {
    MarkupError::InvalidSyntax {
        offset,
        message: message.into(),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum ExpressionTokenKind {
    Identifier(String),
    Number(f64),
    String(String),
    Symbol(&'static str),
    End,
}

#[derive(Clone, Debug)]
struct ExpressionToken {
    kind: ExpressionTokenKind,
    offset: usize,
}

struct ExpressionLexer<'a> {
    source: &'a str,
    offset: usize,
}

impl<'a> ExpressionLexer<'a> {
    fn new(source: &'a str) -> Self {
        Self { source, offset: 0 }
    }

    fn tokenize(mut self) -> Result<Vec<ExpressionToken>, MarkupError> {
        let mut tokens = Vec::new();
        while let Some(character) = self.peek() {
            if character.is_whitespace() {
                self.advance();
                continue;
            }
            let offset = self.offset;
            let kind = if character == '\'' || character == '"' {
                ExpressionTokenKind::String(self.string(character)?)
            } else if character.is_ascii_digit()
                || (character == '.'
                    && self
                        .source
                        .as_bytes()
                        .get(offset + 1)
                        .is_some_and(u8::is_ascii_digit))
            {
                ExpressionTokenKind::Number(self.number()?)
            } else if is_expression_identifier_start(character) {
                self.advance();
                while self.peek().is_some_and(is_expression_identifier_continue) {
                    self.advance();
                }
                ExpressionTokenKind::Identifier(self.source[offset..self.offset].to_owned())
            } else {
                let rest = &self.source[offset..];
                let symbol = [
                    "===", "!==", "...", "++", "--", "==", "!=", "<=", ">=", "&&", "||", "+", "-",
                    "*", "/", "%", "!", "<", ">", "?", ":", ".", ",", "(", ")", "[", "]", "{", "}",
                ]
                .into_iter()
                .find(|symbol| rest.starts_with(symbol))
                .ok_or_else(|| {
                    expression_error(
                        offset,
                        format!("unsupported WXML expression token: {character}"),
                    )
                })?;
                self.offset += symbol.len();
                ExpressionTokenKind::Symbol(symbol)
            };
            tokens.push(ExpressionToken { kind, offset });
        }
        tokens.push(ExpressionToken {
            kind: ExpressionTokenKind::End,
            offset: self.source.len(),
        });
        Ok(tokens)
    }

    fn peek(&self) -> Option<char> {
        self.source[self.offset..].chars().next()
    }

    fn advance(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.offset += character.len_utf8();
        Some(character)
    }

    fn string(&mut self, quote: char) -> Result<String, MarkupError> {
        let start = self.offset;
        self.advance();
        let mut value = String::new();
        while let Some(character) = self.advance() {
            match character {
                character if character == quote => return Ok(value),
                '\n' | '\r' => {
                    return Err(expression_error(
                        self.offset,
                        "unescaped newline in WXML string",
                    ))
                }
                '\\' => {
                    let escaped = self.advance().ok_or_else(|| {
                        expression_error(start, "unterminated WXML string escape")
                    })?;
                    match escaped {
                        '\n' => {}
                        '\r' => {
                            if self.peek() == Some('\n') {
                                self.advance();
                            }
                        }
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        'b' => value.push('\u{0008}'),
                        'f' => value.push('\u{000c}'),
                        'v' => value.push('\u{000b}'),
                        '0' if !self.peek().is_some_and(|next| next.is_ascii_digit()) => {
                            value.push('\0')
                        }
                        '0'..='9' => {
                            return Err(expression_error(
                                self.offset,
                                "legacy numeric escapes are unsupported in WXML strings",
                            ))
                        }
                        'x' => {
                            let code = self.hex_escape(2)?;
                            value.push(
                                char::from_u32(code)
                                    .expect("two hexadecimal digits form a Unicode scalar"),
                            );
                        }
                        'u' => {
                            let code = if self.peek() == Some('{') {
                                self.advance();
                                let digits = self.offset;
                                while self.peek().is_some_and(|next| next.is_ascii_hexdigit()) {
                                    self.advance();
                                }
                                if digits == self.offset
                                    || self.offset - digits > 6
                                    || self.advance() != Some('}')
                                {
                                    return Err(expression_error(
                                        digits,
                                        "invalid WXML Unicode escape",
                                    ));
                                }
                                u32::from_str_radix(&self.source[digits..self.offset - 1], 16)
                                    .map_err(|_| {
                                        expression_error(digits, "invalid WXML Unicode escape")
                                    })?
                            } else {
                                self.hex_escape(4)?
                            };
                            let code = if (0xd800..=0xdbff).contains(&code) {
                                if !self.source[self.offset..].starts_with("\\u") {
                                    return Err(expression_error(self.offset, "unpaired UTF-16 surrogate cannot be represented in WXML JSON"));
                                }
                                self.offset += 2;
                                let low = self.hex_escape(4)?;
                                if !(0xdc00..=0xdfff).contains(&low) {
                                    return Err(expression_error(
                                        self.offset,
                                        "invalid WXML UTF-16 surrogate pair",
                                    ));
                                }
                                0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00)
                            } else {
                                code
                            };
                            value.push(char::from_u32(code).ok_or_else(|| {
                                expression_error(
                                    self.offset,
                                    "Unicode escape cannot be represented in WXML JSON",
                                )
                            })?);
                        }
                        other => value.push(other),
                    }
                }
                other => value.push(other),
            }
        }
        Err(expression_error(start, "unterminated WXML string"))
    }

    fn hex_escape(&mut self, count: usize) -> Result<u32, MarkupError> {
        let start = self.offset;
        for _ in 0..count {
            if !self
                .peek()
                .is_some_and(|character| character.is_ascii_hexdigit())
            {
                return Err(expression_error(
                    start,
                    "invalid hexadecimal WXML string escape",
                ));
            }
            self.advance();
        }
        u32::from_str_radix(&self.source[start..self.offset], 16)
            .map_err(|_| expression_error(start, "invalid hexadecimal WXML string escape"))
    }

    fn number(&mut self) -> Result<f64, MarkupError> {
        let start = self.offset;
        let rest = &self.source[start..];
        let radix = if rest.starts_with("0x") || rest.starts_with("0X") {
            Some(16)
        } else if rest.starts_with("0b") || rest.starts_with("0B") {
            Some(2)
        } else if rest.starts_with("0o") || rest.starts_with("0O") {
            Some(8)
        } else {
            None
        };
        if let Some(radix) = radix {
            self.offset += 2;
            let digits = self.offset;
            let mut value = 0.0;
            while let Some(digit) = self.peek().and_then(|character| character.to_digit(radix)) {
                self.advance();
                value = value * f64::from(radix) + f64::from(digit);
            }
            if digits == self.offset || self.peek().is_some_and(is_expression_identifier_continue) {
                return Err(expression_error(start, "invalid WXML numeric literal"));
            }
            return Ok(value);
        }
        while self
            .peek()
            .is_some_and(|character| character.is_ascii_digit())
        {
            self.advance();
        }
        if self.peek() == Some('.') {
            self.advance();
            while self
                .peek()
                .is_some_and(|character| character.is_ascii_digit())
            {
                self.advance();
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.advance();
            if matches!(self.peek(), Some('+' | '-')) {
                self.advance();
            }
            let digits = self.offset;
            while self
                .peek()
                .is_some_and(|character| character.is_ascii_digit())
            {
                self.advance();
            }
            if digits == self.offset {
                return Err(expression_error(start, "invalid WXML numeric exponent"));
            }
        }
        if self.peek().is_some_and(is_expression_identifier_start) {
            return Err(expression_error(start, "invalid WXML numeric literal"));
        }
        self.source[start..self.offset]
            .parse::<f64>()
            .map_err(|_| expression_error(start, "invalid WXML numeric literal"))
    }
}

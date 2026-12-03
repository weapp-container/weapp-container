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

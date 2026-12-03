/// Parse WXML into a deterministic AST.
pub fn parse_wxml(source: &str) -> Result<WxmlAst, MarkupError> {
    let mut parser = WxmlParser::new(source);
    let nodes = parser.parse_nodes(None)?;
    if parser.pos < source.len() {
        return Err(MarkupError::InvalidSyntax {
            offset: parser.pos,
            message: "unexpected trailing markup".into(),
        });
    }
    Ok(WxmlAst {
        version: WXML_IR_VERSION,
        nodes,
    })
}

/// Parse WXSS into a deterministic selector/declaration IR.
pub fn parse_wxss(source: &str) -> Result<WxssIr, MarkupError> {
    // Match the packer's comment normalization before recording preludes.
    // Quoted comment markers remain literal string content.
    let source = strip_wxss_comments(source)?;
    let mut parser = CssParser::new(&source);
    parser.parse_document()
}

/// Decode and validate an AST blob emitted by the manifest packer.
pub fn decode_wxml(bytes: &[u8]) -> Result<WxmlAst, MarkupError> {
    let decode = || -> Result<WxmlAst, serde_json::Error> {
        let mut value: Value = serde_json::from_slice(bytes)?;
        if let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) {
            normalize_legacy_wxml_directives(nodes)?;
        }
        serde_json::from_value(value)
    };
    let ast = decode().map_err(|error| MarkupError::InvalidSyntax {
        offset: 0,
        message: format!("invalid WXML IR JSON: {error}"),
    })?;
    if ast.version != WXML_IR_VERSION {
        return Err(MarkupError::InvalidVersion {
            kind: "WXML",
            version: ast.version,
        });
    }
    validate_wxml(&ast)?;
    Ok(ast)
}

/// Earlier v1 packers emitted source attributes without the optional
/// structured directive view. Normalize those source nodes at the wire
/// boundary, before validation. An explicit directive view and evaluated
/// nodes stay authoritative: rebuilding a cleared repeat from its retained
/// source attributes would expand it twice and lose its lexical scope.
fn normalize_legacy_wxml_directives(nodes: &mut [Value]) -> Result<(), serde_json::Error> {
    for node in nodes {
        let Some(object) = node.as_object_mut() else {
            continue;
        };
        if object.get("kind").and_then(Value::as_str) != Some("element") {
            continue;
        }
        let evaluated = [
            "sourceSite",
            "source_site",
            "key",
            "keyScope",
            "key_scope",
            "boundValues",
            "bound_values",
        ]
        .iter()
        .any(|field| object.get(*field).is_some_and(|value| !value.is_null()));
        if !object.contains_key("directives") && !evaluated {
            if let Some(attrs) = object.get("attrs") {
                let attrs = serde_json::from_value(attrs.clone())?;
                let directives = WxmlDirectives::from_attrs(&attrs);
                if !directives.is_empty() {
                    object.insert("directives".into(), serde_json::to_value(directives)?);
                }
            }
        }
        if let Some(children) = object.get_mut("children").and_then(Value::as_array_mut) {
            normalize_legacy_wxml_directives(children)?;
        }
    }
    Ok(())
}

/// Decode and validate a WXSS blob emitted by the manifest packer.
pub fn decode_wxss(bytes: &[u8]) -> Result<WxssIr, MarkupError> {
    let ir: WxssIr = serde_json::from_slice(bytes).map_err(|error| MarkupError::InvalidSyntax {
        offset: 0,
        message: format!("invalid WXSS IR JSON: {error}"),
    })?;
    validate_wxss(&ir)?;
    Ok(ir)
}

pub fn validate_wxml(ast: &WxmlAst) -> Result<(), MarkupError> {
    if ast.version != WXML_IR_VERSION {
        return Err(MarkupError::InvalidVersion {
            kind: "WXML",
            version: ast.version,
        });
    }
    fn visit(node: &WxmlNode) -> Result<(), MarkupError> {
        if let Some(origin) = node.lexical_origin() {
            WxmlLexicalOrigin::from_document(&origin.document_id)?;
        }
        match node {
            WxmlNode::Element {
                tag,
                attrs,
                bindings,
                directives,
                children,
                ..
            } => {
                if tag.is_empty() || tag.chars().any(char::is_whitespace) {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "element tag must be non-empty and contain no whitespace".into(),
                    });
                }
                if attrs
                    .keys()
                    .any(|key| key.is_empty() || key.chars().any(char::is_whitespace))
                {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "WXML attribute names must be non-empty and contain no whitespace"
                            .into(),
                    });
                }
                if has_duplicate_bindings(bindings) || bindings.iter().any(|value| value.is_empty())
                {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "WXML bindings must be unique and non-empty".into(),
                    });
                }
                if directives.if_expr.is_some() && directives.elif_expr.is_some() {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "WXML element cannot contain both wx:if and wx:elif".into(),
                    });
                }
                if directives.else_branch
                    && (directives.if_expr.is_some() || directives.elif_expr.is_some())
                {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "wx:else cannot be combined with wx:if or wx:elif".into(),
                    });
                }
                if directives.for_item.is_some() && directives.for_expr.is_none() {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "wx:for-item requires wx:for".into(),
                    });
                }
                if directives.for_index.is_some() && directives.for_expr.is_none() {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "wx:for-index requires wx:for".into(),
                    });
                }
                children.iter().try_for_each(visit)
            }
            WxmlNode::Text {
                value: _, bindings, ..
            } => {
                if has_duplicate_bindings(bindings) || bindings.iter().any(|value| value.is_empty())
                {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "WXML bindings must be unique and non-empty".into(),
                    });
                }
                Ok(())
            }
            WxmlNode::Comment { .. } => Ok(()),
        }
    }
    ast.nodes.iter().try_for_each(visit)
}

pub fn validate_wxss(ir: &WxssIr) -> Result<(), MarkupError> {
    if !matches!(ir.version, 1 | WXSS_IR_VERSION) {
        return Err(MarkupError::InvalidVersion {
            kind: "WXSS",
            version: ir.version,
        });
    }
    if ir.version == WXSS_IR_VERSION && !ir.imports.is_empty() {
        return Err(MarkupError::InvalidSyntax {
            offset: 0,
            message: "WXSS IR v2 requires source-ordered import rules, not the legacy imports list"
                .into(),
        });
    }
    fn visit(rule: &WxssRule, version: u32) -> Result<(), MarkupError> {
        if rule.at_rule.is_none() && rule.selectors.is_empty() {
            return Err(MarkupError::InvalidSyntax {
                offset: 0,
                message: "style rule must contain a selector".into(),
            });
        }
        if rule.at_rule.is_some() && !rule.selectors.is_empty() {
            return Err(MarkupError::InvalidSyntax {
                offset: 0,
                message: "at-rule cannot contain normal selectors".into(),
            });
        }
        if let Some(prelude) = &rule.at_rule {
            let Some(keyword) = wxss_at_keyword(prelude) else {
                return Err(MarkupError::InvalidSyntax {
                    offset: 0,
                    message: "at-rule requires a valid at-keyword".into(),
                });
            };
            if version == WXSS_IR_VERSION && keyword.eq_ignore_ascii_case("import") {
                if prelude[7..].trim().is_empty() {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "WXSS @import requires a prelude".into(),
                    });
                }
                if !rule.declarations.is_empty() || !rule.nested.is_empty() {
                    return Err(MarkupError::InvalidSyntax {
                        offset: 0,
                        message: "WXSS @import cannot have a body".into(),
                    });
                }
            }
        }
        for selector in &rule.selectors {
            if selector.trim().is_empty() {
                return Err(MarkupError::InvalidSyntax {
                    offset: 0,
                    message: "selector must be non-empty".into(),
                });
            }
        }
        for declaration in &rule.declarations {
            if declaration.property.trim().is_empty() || declaration.value.trim().is_empty() {
                return Err(MarkupError::InvalidSyntax {
                    offset: 0,
                    message: "CSS declarations require property and value".into(),
                });
            }
        }
        rule.nested.iter().try_for_each(|rule| visit(rule, version))
    }
    ir.rules.iter().try_for_each(|rule| visit(rule, ir.version))
}

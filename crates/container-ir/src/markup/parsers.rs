fn bindings_in(value: &str) -> Vec<String> {
    let mut output = std::collections::BTreeSet::new();
    let mut rest = value;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = find_mustache_end(after) else {
            break;
        };
        let expression = after[..end].trim();
        if !expression.is_empty() {
            output.insert(expression.to_owned());
        }
        rest = &after[end + 2..];
    }
    output.into_iter().collect()
}

struct WxmlParser<'a> {
    source: &'a str,
    pos: usize,
}

impl<'a> WxmlParser<'a> {
    fn new(source: &'a str) -> Self {
        Self { source, pos: 0 }
    }

    fn parse_nodes(&mut self, closing: Option<&str>) -> Result<Vec<WxmlNode>, MarkupError> {
        let mut nodes = Vec::new();
        while self.pos < self.source.len() {
            if self.source[self.pos..].starts_with("</") {
                let (name, end) = self.parse_close_tag()?;
                if let Some(expected) = closing {
                    if name != expected {
                        return Err(MarkupError::MismatchedClosing {
                            expected: expected.to_owned(),
                            actual: name,
                        });
                    }
                    self.pos = end;
                    return Ok(nodes);
                }
                return Err(MarkupError::InvalidSyntax {
                    offset: self.pos,
                    message: format!("unexpected closing tag </{name}>"),
                });
            }
            if self.source.as_bytes()[self.pos] == b'<' {
                if self.source[self.pos..].starts_with("<!--") {
                    let start = self.pos + 4;
                    let Some(relative) = self.source[start..].find("-->") else {
                        return Err(MarkupError::UnexpectedEof {
                            context: "WXML comment",
                        });
                    };
                    let end = start + relative;
                    nodes.push(WxmlNode::Comment {
                        value: self.source[start..end].to_owned(),
                        lexical_origin: None,
                    });
                    self.pos = end + 3;
                    continue;
                }
                let (tag, attrs, self_closing, end) = self.parse_open_tag()?;
                self.pos = end;
                let bindings = attrs
                    .values()
                    .flat_map(|value| bindings_in(value))
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let directives = WxmlDirectives::from_attrs(&attrs);
                let children = if self_closing {
                    Vec::new()
                } else if is_void_wxml_tag(&tag) {
                    // WeChat accepts paired forms for native controls even
                    // though their contents are ignored by the renderer.
                    if self.source[self.pos..].starts_with(&format!("</{tag}")) {
                        let (close, close_end) = self.parse_close_tag()?;
                        if close != tag {
                            return Err(MarkupError::MismatchedClosing {
                                expected: tag.clone(),
                                actual: close,
                            });
                        }
                        self.pos = close_end;
                    }
                    Vec::new()
                } else if tag == "wxs" {
                    self.parse_raw_text(&tag)?
                } else {
                    self.parse_nodes(Some(&tag))?
                };
                nodes.push(WxmlNode::Element {
                    tag,
                    lexical_origin: None,
                    attrs,
                    bound_values: BTreeMap::new(),
                    bindings,
                    directives,
                    key: None,
                    key_scope: None,
                    source_site: None,
                    children,
                });
            } else {
                let start = self.pos;
                let end = self.source[self.pos..]
                    .find('<')
                    .map(|offset| self.pos + offset)
                    .unwrap_or(self.source.len());
                self.pos = end;
                let value = self.source[start..end].to_owned();
                if !value.is_empty() {
                    nodes.push(WxmlNode::Text {
                        bindings: bindings_in(&value),
                        value,
                        lexical_origin: None,
                    });
                }
            }
        }
        if let Some(expected) = closing {
            return Err(MarkupError::UnexpectedEof {
                context: if expected.is_empty() {
                    "WXML"
                } else {
                    "WXML element"
                },
            });
        }
        Ok(nodes)
    }

    fn parse_raw_text(&mut self, closing: &str) -> Result<Vec<WxmlNode>, MarkupError> {
        let start = self.pos;
        let bytes = self.source.as_bytes();
        let mut search = start;
        while let Some(relative) = self.source[search..].find("</") {
            let end = search + relative;
            let mut cursor = end + 2;
            while cursor < bytes.len() && is_markup_whitespace(bytes[cursor]) {
                cursor += 1;
            }
            if self.source[cursor..].starts_with(closing) {
                cursor += closing.len();
                while cursor < bytes.len() && is_markup_whitespace(bytes[cursor]) {
                    cursor += 1;
                }
                if bytes.get(cursor) == Some(&b'>') {
                    // WXS has a raw-text boundary: apparent tags and moustache
                    // expressions in its source are not WXML nodes or bindings.
                    let value = self.source[start..end].to_owned();
                    self.pos = cursor + 1;
                    return Ok(if value.is_empty() {
                        Vec::new()
                    } else {
                        vec![WxmlNode::Text {
                            value,
                            bindings: Vec::new(),
                            lexical_origin: None,
                        }]
                    });
                }
            }
            search = end + 2;
        }
        Err(MarkupError::UnexpectedEof {
            context: "WXML raw text element",
        })
    }

    fn parse_open_tag(
        &self,
    ) -> Result<(String, BTreeMap<String, String>, bool, usize), MarkupError> {
        let bytes = self.source.as_bytes();
        let mut cursor = self.pos + 1;
        while cursor < bytes.len() && is_markup_whitespace(bytes[cursor]) {
            cursor += 1;
        }
        let name_start = cursor;
        while cursor < bytes.len() && !is_tag_delimiter(bytes[cursor]) {
            cursor += 1;
        }
        if name_start == cursor {
            return Err(MarkupError::InvalidSyntax {
                offset: self.pos,
                message: "missing WXML tag name".into(),
            });
        }
        let tag = self.source[name_start..cursor].to_owned();
        let mut attrs = BTreeMap::new();
        let mut self_closing = false;
        loop {
            while cursor < bytes.len() && is_markup_whitespace(bytes[cursor]) {
                cursor += 1;
            }
            if cursor >= bytes.len() {
                return Err(MarkupError::UnexpectedEof {
                    context: "WXML opening tag",
                });
            }
            if bytes[cursor] == b'>' {
                cursor += 1;
                break;
            }
            if bytes[cursor] == b'/' && cursor + 1 < bytes.len() && bytes[cursor + 1] == b'>' {
                self_closing = true;
                cursor += 2;
                break;
            }
            let attr_start = cursor;
            while cursor < bytes.len() && !is_attr_delimiter(bytes[cursor]) {
                cursor += 1;
            }
            if attr_start == cursor {
                return Err(MarkupError::InvalidSyntax {
                    offset: cursor,
                    message: "invalid WXML attribute".into(),
                });
            }
            let name = self.source[attr_start..cursor].to_owned();
            while cursor < bytes.len() && is_markup_whitespace(bytes[cursor]) {
                cursor += 1;
            }
            let value = if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && is_markup_whitespace(bytes[cursor]) {
                    cursor += 1;
                }
                if cursor >= bytes.len() {
                    return Err(MarkupError::UnexpectedEof {
                        context: "WXML attribute value",
                    });
                }
                let quote = bytes[cursor];
                if quote == b'\'' || quote == b'"' {
                    cursor += 1;
                    let value_start = cursor;
                    while cursor < bytes.len() && bytes[cursor] != quote {
                        cursor += 1;
                    }
                    if cursor >= bytes.len() {
                        return Err(MarkupError::UnexpectedEof {
                            context: "WXML quoted attribute",
                        });
                    }
                    let value = self.source[value_start..cursor].to_owned();
                    cursor += 1;
                    value
                } else {
                    let value_start = cursor;
                    while cursor < bytes.len()
                        && !is_markup_whitespace(bytes[cursor])
                        && bytes[cursor] != b'>'
                    {
                        cursor += 1;
                    }
                    self.source[value_start..cursor].to_owned()
                }
            } else {
                String::new()
            };
            if attrs.insert(name.clone(), value).is_some() {
                return Err(MarkupError::DuplicateAttribute(name));
            }
        }
        Ok((tag, attrs, self_closing, cursor))
    }

    fn parse_close_tag(&self) -> Result<(String, usize), MarkupError> {
        let bytes = self.source.as_bytes();
        let mut cursor = self.pos + 2;
        while cursor < bytes.len() && is_markup_whitespace(bytes[cursor]) {
            cursor += 1;
        }
        let start = cursor;
        while cursor < bytes.len() && bytes[cursor] != b'>' && !is_markup_whitespace(bytes[cursor])
        {
            cursor += 1;
        }
        let name = self.source[start..cursor].to_owned();
        while cursor < bytes.len() && bytes[cursor] != b'>' {
            cursor += 1;
        }
        if start == cursor || cursor >= bytes.len() {
            return Err(MarkupError::UnexpectedEof {
                context: "WXML closing tag",
            });
        }
        Ok((name, cursor + 1))
    }
}

fn is_markup_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\n' | b'\r' | b'\t')
}

fn is_tag_delimiter(byte: u8) -> bool {
    is_markup_whitespace(byte) || matches!(byte, b'/' | b'>')
}

fn is_attr_delimiter(byte: u8) -> bool {
    is_markup_whitespace(byte) || matches!(byte, b'=' | b'/' | b'>')
}

fn is_void_wxml_tag(tag: &str) -> bool {
    matches!(
        tag,
        "input"
            | "image"
            | "icon"
            | "progress"
            | "checkbox"
            | "radio"
            | "switch"
            | "slider"
            | "camera"
            | "live-player"
            | "live-pusher"
    )
}

struct CssParser<'a> {
    source: &'a str,
    pos: usize,
}

impl<'a> CssParser<'a> {
    fn new(source: &'a str) -> Self {
        Self { source, pos: 0 }
    }

    fn parse_document(&mut self) -> Result<WxssIr, MarkupError> {
        Ok(WxssIr {
            rules: self.parse_rules()?,
            ..WxssIr::default()
        })
    }

    fn parse_rules(&mut self) -> Result<Vec<WxssRule>, MarkupError> {
        let mut rules = Vec::new();
        while self.pos < self.source.len() {
            self.skip_ws_comments()?;
            if self.pos >= self.source.len() {
                break;
            }
            let start = self.pos;
            let Some((delimiter, index)) = self.find_top_level(b"{;}") else {
                return Err(MarkupError::UnexpectedEof {
                    context: "WXSS rule",
                });
            };
            let prelude = self.source[start..index].trim().to_owned();
            self.pos = index + 1;
            match delimiter {
                b'}' => {
                    return Err(MarkupError::InvalidSyntax {
                        offset: index,
                        message: "unexpected closing brace".into(),
                    });
                }
                b';' => {
                    if prelude.is_empty() {
                        continue;
                    }
                    let Some(keyword) = wxss_at_keyword(&prelude) else {
                        return Err(MarkupError::InvalidSyntax {
                            offset: start,
                            message: format!("unsupported top-level WXSS statement: {prelude}"),
                        });
                    };
                    if keyword.eq_ignore_ascii_case("import") && prelude[7..].trim().is_empty() {
                        return Err(MarkupError::InvalidSyntax {
                            offset: start,
                            message: "WXSS @import requires a prelude".into(),
                        });
                    }
                    rules.push(WxssRule {
                        selectors: Vec::new(),
                        declarations: Vec::new(),
                        nested: Vec::new(),
                        at_rule: Some(prelude),
                    });
                }
                b'{' => {
                    let block_start = self.pos;
                    let block_end = find_matching_brace(self.source, block_start)?;
                    let body = &self.source[block_start..block_end];
                    if prelude.starts_with('@') {
                        let Some(keyword) = wxss_at_keyword(&prelude) else {
                            return Err(MarkupError::InvalidSyntax {
                                offset: start,
                                message: format!("invalid WXSS at-rule: {prelude}"),
                            });
                        };
                        if keyword.eq_ignore_ascii_case("import") {
                            return Err(MarkupError::InvalidSyntax {
                                offset: start,
                                message: "WXSS @import cannot have a block".into(),
                            });
                        }
                        // Group bodies retain nested statements, even when
                        // they contain only an import or another semicolon
                        // at-rule. Descriptor bodies such as @font-face must
                        // never go through the rule-list parser first.
                        let is_group = is_wxss_group_at_rule(keyword)
                            || has_top_level_brace(body)
                            || body.trim_start().starts_with('@');
                        let (declarations, nested) = if is_group {
                            (Vec::new(), CssParser::new(body).parse_rules()?)
                        } else {
                            (parse_declarations(body)?, Vec::new())
                        };
                        rules.push(WxssRule {
                            selectors: Vec::new(),
                            declarations,
                            nested,
                            at_rule: Some(prelude),
                        });
                    } else {
                        let declarations = parse_declarations(body)?;
                        rules.push(WxssRule {
                            selectors: split_selectors(&prelude),
                            declarations,
                            nested: Vec::new(),
                            at_rule: None,
                        });
                    }
                    self.pos = block_end + 1;
                }
                _ => unreachable!(),
            }
        }
        Ok(rules)
    }

    fn skip_ws_comments(&mut self) -> Result<(), MarkupError> {
        loop {
            while self.pos < self.source.len()
                && self.source.as_bytes()[self.pos].is_ascii_whitespace()
            {
                self.pos += 1;
            }
            if self.source[self.pos..].starts_with("/*") {
                if let Some(end) = self.source[self.pos + 2..].find("*/") {
                    self.pos += end + 4;
                    continue;
                }
                return Err(MarkupError::UnexpectedEof {
                    context: "WXSS comment",
                });
            }
            break;
        }
        Ok(())
    }

    fn find_top_level(&self, delimiters: &[u8]) -> Option<(u8, usize)> {
        let bytes = self.source.as_bytes();
        let mut quote = None;
        let mut paren_depth = 0usize;
        let mut index = self.pos;
        while index < bytes.len() {
            let byte = bytes[index];
            if let Some(current) = quote {
                if byte == b'\\' {
                    index += 2;
                    continue;
                }
                if byte == current {
                    quote = None;
                }
            } else if byte == b'\'' || byte == b'"' {
                quote = Some(byte);
            } else if byte == b'(' {
                paren_depth += 1;
            } else if byte == b')' {
                paren_depth = paren_depth.saturating_sub(1);
            } else if paren_depth == 0 && delimiters.contains(&byte) {
                return Some((byte, index));
            }
            index += 1;
        }
        None
    }
}

/// Read exactly the at-keyword's identifier, not an arbitrary @import prefix.
/// This intentionally matches the manifest packer's preserved keyword subset.
fn wxss_at_keyword(prelude: &str) -> Option<&str> {
    let bytes = prelude.as_bytes();
    if bytes.first() != Some(&b'@')
        || !bytes
            .get(1)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || matches!(*byte, b'_' | b'-'))
    {
        return None;
    }
    let mut end = 2;
    while bytes
        .get(end)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'))
    {
        end += 1;
    }
    Some(&prelude[1..end])
}

fn is_wxss_group_at_rule(keyword: &str) -> bool {
    matches!(
        keyword.to_ascii_lowercase().as_str(),
        "media"
            | "supports"
            | "container"
            | "layer"
            | "document"
            | "scope"
            | "keyframes"
            | "-webkit-keyframes"
            | "starting-style"
    )
}

fn strip_wxss_comments(source: &str) -> Result<String, MarkupError> {
    let mut output = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut quote = None;
    while let Some(character) = chars.next() {
        if let Some(current) = quote {
            output.push(character);
            if character == '\\' {
                if let Some(escaped) = chars.next() {
                    output.push(escaped);
                }
            } else if character == current {
                quote = None;
            }
        } else if character == '\'' || character == '"' {
            quote = Some(character);
            output.push(character);
        } else if character == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut terminated = false;
            while let Some(comment_character) = chars.next() {
                if comment_character == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    terminated = true;
                    break;
                }
            }
            if !terminated {
                return Err(MarkupError::UnexpectedEof {
                    context: "WXSS comment",
                });
            }
            output.push(' ');
        } else {
            output.push(character);
        }
    }
    Ok(output)
}

fn find_matching_brace(source: &str, start: usize) -> Result<usize, MarkupError> {
    let bytes = source.as_bytes();
    let mut depth = 1usize;
    let mut quote = None;
    let mut index = start;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(current) = quote {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == current {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if bytes[index..].starts_with(b"/*") {
            if let Some(end) = source[index + 2..].find("*/") {
                index += end + 4;
                continue;
            }
            return Err(MarkupError::UnexpectedEof {
                context: "WXSS comment",
            });
        } else if byte == b'{' {
            depth += 1;
        } else if byte == b'}' {
            depth -= 1;
            if depth == 0 {
                return Ok(index);
            }
        }
        index += 1;
    }
    Err(MarkupError::UnexpectedEof {
        context: "WXSS block",
    })
}

fn split_selectors(prelude: &str) -> Vec<String> {
    let mut selectors = Vec::new();
    let mut start = 0usize;
    let mut quote = None;
    let mut parens = 0usize;
    for (index, byte) in prelude.as_bytes().iter().copied().enumerate() {
        if let Some(current) = quote {
            if byte == current {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if byte == b'(' {
            parens += 1;
        } else if byte == b')' {
            parens = parens.saturating_sub(1);
        } else if byte == b',' && parens == 0 {
            let selector = prelude[start..index].trim();
            if !selector.is_empty() {
                selectors.push(selector.to_owned());
            }
            start = index + 1;
        }
    }
    let selector = prelude[start..].trim();
    if !selector.is_empty() {
        selectors.push(selector.to_owned());
    }
    selectors
}

fn has_top_level_brace(source: &str) -> bool {
    let bytes = source.as_bytes();
    let mut quote = None;
    let mut parens = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(current) = quote {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == current {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if byte == b'(' {
            parens += 1;
        } else if byte == b')' {
            parens = parens.saturating_sub(1);
        } else if parens == 0 && byte == b'{' {
            return true;
        }
        index += 1;
    }
    false
}

/// Parse an inline style declaration list with CSS-style error recovery.
/// Invalid declarations are ignored individually, while quoted strings,
/// functions, escapes and comments cannot split a declaration prematurely.
pub fn parse_inline_wxss(source: &str) -> Vec<WxssDeclaration> {
    let mut declarations = Vec::new();
    for fragment in declaration_fragments(source, false).unwrap_or_default() {
        let _ = push_declaration(&fragment, &mut declarations);
    }
    declarations
}

fn parse_declarations(source: &str) -> Result<Vec<WxssDeclaration>, MarkupError> {
    let mut declarations = Vec::new();
    for fragment in declaration_fragments(source, true)? {
        push_declaration(&fragment, &mut declarations)?;
    }
    Ok(declarations)
}

fn declaration_fragments(source: &str, strict: bool) -> Result<Vec<String>, MarkupError> {
    let mut fragments = Vec::new();
    let mut fragment = String::new();
    let mut quote = None;
    let mut parens = 0usize;
    let mut chars = source.chars().peekable();
    while let Some(character) = chars.next() {
        if let Some(current) = quote {
            fragment.push(character);
            if character == '\\' {
                if let Some(escaped) = chars.next() {
                    fragment.push(escaped);
                }
            } else if character == current {
                quote = None;
            }
        } else if character == '/' && chars.peek() == Some(&'*') {
            chars.next();
            // A comment separates CSS tokens; deleting it outright would
            // turn `solid/**/red` into a different identifier and join RGB
            // channels separated by comments.
            fragment.push(' ');
            let mut closed = false;
            while let Some(comment) = chars.next() {
                if comment == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    closed = true;
                    break;
                }
            }
            if !closed && strict {
                return Err(MarkupError::UnexpectedEof {
                    context: "WXSS comment",
                });
            }
        } else if character == '\\' {
            fragment.push(character);
            if let Some(escaped) = chars.next() {
                fragment.push(escaped);
            }
        } else if character == ';' && parens == 0 {
            fragments.push(std::mem::take(&mut fragment));
        } else {
            fragment.push(character);
            match character {
                '\'' | '"' => quote = Some(character),
                '(' => parens += 1,
                ')' => parens = parens.saturating_sub(1),
                _ => {}
            }
        }
    }
    if quote.is_none() && parens == 0 {
        fragments.push(fragment);
    } else if strict {
        return Err(MarkupError::UnexpectedEof {
            context: "WXSS declaration",
        });
    }
    Ok(fragments)
}

fn push_declaration(source: &str, output: &mut Vec<WxssDeclaration>) -> Result<(), MarkupError> {
    let source = source.trim();
    if source.is_empty() {
        return Ok(());
    }
    let Some(colon) = source.find(':') else {
        return Err(MarkupError::InvalidSyntax {
            offset: 0,
            message: format!("WXSS declaration has no colon: {source}"),
        });
    };
    let property = source[..colon].trim();
    if !property
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return Err(MarkupError::InvalidSyntax {
            offset: 0,
            message: "invalid WXSS property".into(),
        });
    }
    let mut value = source[colon + 1..].trim().to_owned();
    if property.is_empty() || value.is_empty() {
        return Err(MarkupError::InvalidSyntax {
            offset: 0,
            message: "WXSS declaration requires property and value".into(),
        });
    }
    let important_start = value
        .rfind('!')
        .filter(|index| value[index + 1..].trim().eq_ignore_ascii_case("important"));
    let important = important_start.is_some();
    if let Some(index) = important_start {
        value.truncate(index);
        value = value.trim_end().to_owned();
    }
    if value.is_empty() {
        return Err(MarkupError::InvalidSyntax {
            offset: 0,
            message: "WXSS declaration requires value".into(),
        });
    }
    output.push(WxssDeclaration {
        property: if property.starts_with("--") {
            property.to_owned()
        } else {
            property.to_ascii_lowercase()
        },
        value,
        important,
    });
    Ok(())
}

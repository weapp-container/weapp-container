#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvaluatedWxml {
    pub ast: WxmlAst,
    pub attribute_sources: Vec<WxmlAttributeSource>,
}

pub const WXML_IR_VERSION: u32 = 1;
pub const WXSS_IR_VERSION: u32 = 2;

/// A parsed WXML document.  `version` belongs to the blob format and is
/// independent from the enclosing container-manifest schema version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WxmlAst {
    pub version: u32,
    pub nodes: Vec<WxmlNode>,
}

impl Default for WxmlAst {
    fn default() -> Self {
        Self {
            version: WXML_IR_VERSION,
            nodes: Vec::new(),
        }
    }
}

impl WxmlAst {
    /// Serialize with the same recursively UTF-8-key-sorted JSON rules used
    /// by the JavaScript packer.  Hosts may use this when deriving a blob or
    /// comparing a generated IR document with a manifest blob.
    pub fn canonical_json(&self) -> Result<Vec<u8>, MarkupError> {
        let value = serde_json::to_value(self).map_err(|error| MarkupError::InvalidSyntax {
            offset: 0,
            message: format!("cannot serialize WXML IR: {error}"),
        })?;
        Ok(super::canonicalize_value(&value).into_bytes())
    }
}

/// The verified document a node was evaluated from. Occurrence identity,
/// component configuration and listener ownership use separate metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WxmlLexicalOrigin {
    /// Canonical package-relative WXML path. This names lexical WXS bindings,
    /// not a component configuration, listener owner or physical parent.
    pub document_id: String,
}

impl WxmlLexicalOrigin {
    pub fn from_document(document: &str) -> Result<Self, MarkupError> {
        if document.is_empty()
            || !document.ends_with(".wxml")
            || document.chars().any(|character| {
                character.is_control() || matches!(character, '\\' | '#' | '?' | ':')
            })
            || document
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(MarkupError::InvalidSyntax {
                offset: 0,
                message: "WXML lexical origin requires a canonical package-relative .wxml path"
                    .into(),
            });
        }
        Ok(Self {
            document_id: document.into(),
        })
    }
}

/// WXML nodes use a tagged representation so that a renderer does not have
/// to infer whether a string is markup or text. `attrs` is a sorted map in
/// the serialized form, making output deterministic across hosts.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WxmlNode {
    Element {
        tag: String,
        #[serde(
            rename = "lexicalOrigin",
            alias = "lexical_origin",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        lexical_origin: Option<WxmlLexicalOrigin>,
        attrs: BTreeMap<String, String>,
        /// Evaluated JSON values for attributes consisting of one complete
        /// mustache binding. `attrs` retains its string representation for
        /// existing renderers, while consumers such as component properties
        /// can use this map without guessing a type from a rendered string.
        /// Parsed source and older v1 blobs omit this optional wire field.
        #[serde(
            rename = "boundValues",
            alias = "bound_values",
            default,
            skip_serializing_if = "BTreeMap::is_empty"
        )]
        bound_values: BTreeMap<String, Value>,
        bindings: Vec<String>,
        #[serde(default, skip_serializing_if = "WxmlDirectives::is_empty")]
        directives: WxmlDirectives,
        /// Stable identity assigned by a `wx:for`/`wx:key` evaluation.
        ///
        /// Source AST nodes keep this field empty.  The evaluator fills it
        /// with the serialized key for every repeated instance so a host can
        /// reconcile state when an array is reordered.  It is optional on the
        /// wire to keep v1 AST blobs produced before keyed-repeat support
        /// backwards compatible.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        /// Source occurrence of the repeat which assigned `key`. Unlike an
        /// expanded sibling index, this stays stable when items reorder and
        /// distinguishes independent repeat/template/include declarations.
        /// Source AST blobs omit it; older v1 evaluated blobs remain readable.
        #[serde(
            rename = "keyScope",
            alias = "key_scope",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        key_scope: Option<String>,
        /// Stable source occurrence after evaluation, independent of filtered
        /// sibling positions. Includes template/include invocations and loop
        /// identity so unkeyed child instances can retain their own state.
        /// Source AST blobs and older v1 blobs omit this optional field.
        #[serde(
            rename = "sourceSite",
            alias = "source_site",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        source_site: Option<String>,
        children: Vec<WxmlNode>,
    },
    Text {
        value: String,
        bindings: Vec<String>,
        #[serde(
            rename = "lexicalOrigin",
            alias = "lexical_origin",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        lexical_origin: Option<WxmlLexicalOrigin>,
    },
    Comment {
        value: String,
        #[serde(
            rename = "lexicalOrigin",
            alias = "lexical_origin",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        lexical_origin: Option<WxmlLexicalOrigin>,
    },
}

impl WxmlNode {
    pub fn lexical_origin(&self) -> Option<&WxmlLexicalOrigin> {
        match self {
            Self::Element { lexical_origin, .. }
            | Self::Text { lexical_origin, .. }
            | Self::Comment { lexical_origin, .. } => lexical_origin.as_ref(),
        }
    }
}

/// Structured WXML directives extracted from the attribute map.
///
/// The original attributes remain lossless in `WxmlNode::Element::attrs`; this
/// normalized view lets a host implement control flow and event dispatch
/// without reparsing attribute names on every render.  All fields are
/// optional so documents without directives serialize exactly as they did in
/// the v1 IR.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WxmlDirectives {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub if_expr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elif_expr: Option<String>,
    #[serde(default)]
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub else_branch: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub for_expr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub for_item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub for_index: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub for_key: Option<String>,
    /// Event attributes are keyed by their original WXML spelling, for
    /// example `bindtap` or `capture-catch:longpress`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub events: BTreeMap<String, String>,
}

impl WxmlDirectives {
    pub fn is_empty(&self) -> bool {
        self.if_expr.is_none()
            && self.elif_expr.is_none()
            && !self.else_branch
            && self.for_expr.is_none()
            && self.for_item.is_none()
            && self.for_index.is_none()
            && self.for_key.is_none()
            && self.events.is_empty()
    }

    /// Build a normalized directive view while preserving unknown attributes.
    pub fn from_attrs(attrs: &BTreeMap<String, String>) -> Self {
        let mut directives = Self::default();
        for (name, value) in attrs {
            match name.as_str() {
                "wx:if" => directives.if_expr = directive_expression(value),
                "wx:elif" => directives.elif_expr = directive_expression(value),
                "wx:else" => directives.else_branch = true,
                "wx:for" => directives.for_expr = directive_expression(value),
                "wx:for-item" => directives.for_item = non_empty(value),
                "wx:for-index" => directives.for_index = non_empty(value),
                "wx:key" => directives.for_key = directive_key(value),
                name if is_event_attribute(name) => {
                    directives.events.insert(name.to_owned(), value.clone());
                }
                _ => {}
            }
        }
        directives
    }
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn directive_expression(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value
        .strip_prefix("{{")
        .and_then(|value| value.strip_suffix("}}"))
        .unwrap_or(value)
        .trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Normalize the value of `wx:key` while preserving the two forms accepted by
/// the WeChat template compiler: a property name (for object entries) and the
/// special `*this` marker (for primitive entries).  Mustache delimiters are
/// accepted as a convenience by some generated WXML even though the documented
/// form is unwrapped.
fn directive_key(value: &str) -> Option<String> {
    let value = value.trim();
    let value = value
        .strip_prefix("{{")
        .and_then(|value| value.strip_suffix("}}"))
        .map(str::trim)
        .unwrap_or(value);
    (!value.is_empty()).then(|| value.to_owned())
}

fn is_event_attribute(name: &str) -> bool {
    name.starts_with("bind")
        || name.starts_with("catch")
        || name.starts_with("capture-bind")
        || name.starts_with("capture-catch")
}

/// A parsed WXSS document.  Nested at-rules are represented by `nested`; this
/// retains media/supports/keyframes blocks without asking a host to parse CSS
/// again. Version 2 stores imports as empty-bodied at-rules at their source
/// position, including their original nesting; `imports` must be empty.
/// Legacy version 1 stores imports in a separate list and cannot recover their
/// source position or conditional context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WxssIr {
    pub version: u32,
    pub imports: Vec<String>,
    pub rules: Vec<WxssRule>,
}

impl Default for WxssIr {
    fn default() -> Self {
        Self {
            version: WXSS_IR_VERSION,
            imports: Vec::new(),
            rules: Vec::new(),
        }
    }
}

impl WxssIr {
    /// Serialize with the same canonical JSON representation as the manifest
    /// packer.  The bytes are therefore suitable for SHA-256 content
    /// addressing without depending on struct field declaration order.
    pub fn canonical_json(&self) -> Result<Vec<u8>, MarkupError> {
        let value = serde_json::to_value(self).map_err(|error| MarkupError::InvalidSyntax {
            offset: 0,
            message: format!("cannot serialize WXSS IR: {error}"),
        })?;
        Ok(super::canonicalize_value(&value).into_bytes())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WxssRule {
    /// Normal style rules have one or more selectors.  At-rules leave this
    /// empty and carry their prelude in `at_rule`.
    pub selectors: Vec<String>,
    pub declarations: Vec<WxssDeclaration>,
    pub nested: Vec<WxssRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_rule: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WxssDeclaration {
    pub property: String,
    pub value: String,
    pub important: bool,
}

/// A CSS/WXSS length with its original unit preserved until a host supplies a
/// viewport.  WXSS uses a 750 design-width `rpx` grid; keeping this conversion
/// out of the parser prevents device-specific values from leaking into the
/// portable IR.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WxssLengthUnit {
    Px,
    Rpx,
    Rem,
    Vw,
    Vh,
    Percent,
    Number,
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WxssLength {
    pub value: f32,
    pub unit: WxssLengthUnit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WxssLengthError {
    Empty,
    Invalid(String),
    Unsupported(String),
}

impl fmt::Display for WxssLengthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("WXSS length cannot be empty"),
            Self::Invalid(value) => write!(f, "invalid WXSS length: {value}"),
            Self::Unsupported(value) => write!(f, "unsupported WXSS length: {value}"),
        }
    }
}

impl std::error::Error for WxssLengthError {}

impl WxssLength {
    /// Convert a length to physical CSS pixels for the given viewport.
    pub fn to_px(
        self,
        viewport_width: f32,
        viewport_height: f32,
        root_font_size: f32,
    ) -> Option<f32> {
        if !viewport_width.is_finite()
            || !viewport_height.is_finite()
            || !root_font_size.is_finite()
        {
            return None;
        }
        Some(match self.unit {
            WxssLengthUnit::Px | WxssLengthUnit::Number => self.value,
            WxssLengthUnit::Rpx => self.value * viewport_width / 750.0,
            WxssLengthUnit::Rem => self.value * root_font_size,
            WxssLengthUnit::Vw => self.value * viewport_width / 100.0,
            WxssLengthUnit::Vh => self.value * viewport_height / 100.0,
            WxssLengthUnit::Percent => self.value * viewport_width / 100.0,
            WxssLengthUnit::Auto => return None,
        })
    }
}

/// Parse a WXSS single length token. Compound values such as `margin: 1px 2px`
/// remain lossless in [`WxssDeclaration::value`] and can be split by a host.
pub fn parse_wxss_length(source: &str) -> Result<WxssLength, WxssLengthError> {
    let source = source.trim();
    if source.is_empty() {
        return Err(WxssLengthError::Empty);
    }
    if source.eq_ignore_ascii_case("auto") {
        return Ok(WxssLength {
            value: 0.0,
            unit: WxssLengthUnit::Auto,
        });
    }
    let lower = source.to_ascii_lowercase();
    let (number, unit) = ["rpx", "rem", "px", "vw", "vh", "%"]
        .iter()
        .find_map(|unit| lower.strip_suffix(unit).map(|number| (number, *unit)))
        .unwrap_or((lower.as_str(), ""));
    let value = number
        .trim()
        .parse::<f32>()
        .map_err(|_| WxssLengthError::Invalid(source.to_owned()))?;
    if !value.is_finite() {
        return Err(WxssLengthError::Invalid(source.to_owned()));
    }
    let unit = match unit {
        "rpx" => WxssLengthUnit::Rpx,
        "rem" => WxssLengthUnit::Rem,
        "px" => WxssLengthUnit::Px,
        "vw" => WxssLengthUnit::Vw,
        "vh" => WxssLengthUnit::Vh,
        "%" => WxssLengthUnit::Percent,
        "" => WxssLengthUnit::Number,
        _ => return Err(WxssLengthError::Unsupported(source.to_owned())),
    };
    Ok(WxssLength { value, unit })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkupError {
    UnexpectedEof { context: &'static str },
    InvalidSyntax { offset: usize, message: String },
    MismatchedClosing { expected: String, actual: String },
    DuplicateAttribute(String),
    InvalidVersion { kind: &'static str, version: u32 },
}

impl fmt::Display for MarkupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof { context } => {
                write!(f, "unexpected end of input while parsing {context}")
            }
            Self::InvalidSyntax { offset, message } => {
                write!(f, "invalid markup at byte {offset}: {message}")
            }
            Self::MismatchedClosing { expected, actual } => {
                write!(
                    f,
                    "mismatched closing tag: expected </{expected}>, got </{actual}>"
                )
            }
            Self::DuplicateAttribute(name) => write!(f, "duplicate WXML attribute: {name}"),
            Self::InvalidVersion { kind, version } => {
                write!(f, "unsupported {kind} IR version {version}")
            }
        }
    }
}

impl std::error::Error for MarkupError {}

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

/// Match a simple WXSS selector against one render node identity. Compound
/// descendant and attribute selectors still require the ancestry-aware API;
/// positional pseudo-classes require render-tree metadata and therefore do
/// not match through this identity-only helper.
pub fn matches_wxss_selector(
    selector: &str,
    tag: Option<&str>,
    id: Option<&str>,
    classes: &[&str],
) -> bool {
    let node = WxssSelectorNode {
        tag: tag.map(str::to_owned),
        id: id.map(str::to_owned),
        classes: classes.iter().map(|class| (*class).to_owned()).collect(),
        child_index: None,
        sibling_count: None,
    };
    matches_wxss_compound_selector(selector, &node)
}

/// Match a simple selector against a node carrying positional information.
/// This is kept separate from [`matches_wxss_selector`] so existing callers
/// that only have tag/id/class identity retain the v1 API while renderers can
/// opt into structural pseudo-classes.
fn matches_wxss_compound_selector(selector: &str, node: &WxssSelectorNode) -> bool {
    let selector = selector.trim();
    if selector.is_empty()
        || selector.chars().any(|character| {
            character.is_whitespace() || matches!(character, '>' | '+' | '~' | '[' | ']' | ',')
        })
    {
        return false;
    }
    let bytes = selector.as_bytes();
    let mut index = 0;
    let mut expected_tag = None;
    if bytes
        .first()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        let start = index;
        index += 1;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'-' | b'_'))
        {
            index += 1;
        }
        expected_tag = Some(&selector[start..index]);
    }
    let mut expected_id = None;
    let mut expected_classes = Vec::new();
    let mut pseudo_matches = Vec::new();
    while index < bytes.len() {
        let prefix = bytes[index];
        if prefix != b'#' && prefix != b'.' && prefix != b':' {
            return false;
        }
        index += 1;
        let start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'-' | b'_' | b'@'))
        {
            index += 1;
        }
        if start == index {
            return false;
        }
        if prefix == b':' {
            let pseudo = &selector[start..index];
            let argument = if bytes.get(index) == Some(&b'(') {
                let Some(end) = find_selector_function_end(selector, index) else {
                    return false;
                };
                let argument = selector[index + 1..end].trim();
                index = end + 1;
                Some(argument)
            } else {
                None
            };
            pseudo_matches.push((pseudo, argument));
        } else if prefix == b'#' {
            if expected_id.replace(&selector[start..index]).is_some() {
                return false;
            }
        } else {
            expected_classes.push(&selector[start..index]);
        }
    }
    if !expected_tag.is_none_or(|expected| node.tag.as_deref() == Some(expected))
        || !expected_id.is_none_or(|expected| node.id.as_deref() == Some(expected))
        || !expected_classes
            .into_iter()
            .all(|expected| node.classes.iter().any(|class| class == expected))
    {
        return false;
    }
    pseudo_matches
        .into_iter()
        .all(|(pseudo, argument)| matches_wxss_pseudo(pseudo, argument, node))
}

fn find_selector_function_end(selector: &str, open: usize) -> Option<usize> {
    let bytes = selector.as_bytes();
    let mut depth = 1usize;
    let mut quote = None;
    let mut index = open + 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(current) = quote {
            if byte == b'\\' {
                index = index.saturating_add(2);
                continue;
            }
            if byte == current {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if byte == b'(' {
            depth += 1;
        } else if byte == b')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

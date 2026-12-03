pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
/// Unpacked mini-game manifests use a distinct schema so page hosts cannot
/// silently interpret a game package as a route-based mini-program.
pub const GAME_MANIFEST_SCHEMA_VERSION: u32 = 4;
pub const VIEW_COMPILER_NAME: &str = "weapp-container-wxs";
pub const VIEW_COMPILER_VERSION: &str = "1.0.0";
pub const VIEW_COMPILER_ABI: &str = "1.0";
pub type Capabilities = BTreeMap<String, CapabilitySupport>;

fn valid_protocol_version(value: &str) -> bool {
    let mut parts = value.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    !major.is_empty()
        && !minor.is_empty()
        && parts.next().is_none()
        && major.bytes().all(|byte| byte.is_ascii_digit())
        && minor.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerManifestV1 {
    #[serde(rename = "schemaVersion", alias = "schema_version")]
    pub schema_version: u32,
    #[serde(rename = "protocolVersion", alias = "protocol_version")]
    pub protocol_version: String,
    pub compiler: CompilerInfo,
    pub app: AppInfo,
    #[serde(default)]
    pub routes: Vec<Route>,
    #[serde(default)]
    pub modules: Vec<Module>,
    /// View-only WXS factories. They never enter the AppService module graph.
    #[serde(
        rename = "viewScripts",
        alias = "view_scripts",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub view_scripts: Vec<ViewScriptModule>,
    /// Versioned executable View programs, separate from their original sources.
    /// Older v1 packs omit this field and retain their original wire format.
    #[serde(
        rename = "viewCompilation",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub view_compilation: Option<ViewCompilation>,
    /// Optional synchronous ECMAScript programs. Schema v2 makes this a
    /// required execution feature rather than something old loaders ignore.
    #[serde(
        rename = "modernView",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub modern_view: Option<ModernViewCompilation>,
    /// Explicit renderer requirements use schema v3 so older runtimes reject
    /// them instead of silently loading a browser page through Skia.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendering: Option<RendererProfiles>,
    #[serde(default)]
    pub templates: Vec<Template>,
    #[serde(default)]
    pub styles: Vec<Style>,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub assets: Vec<Asset>,
    #[serde(default)]
    pub capabilities: Capabilities,
    pub integrity: Integrity,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompilerInfo {
    pub name: String,
    pub commit: String,
    pub platform: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    #[serde(rename = "appJson", alias = "app_json")]
    pub app_json: String,
    #[serde(rename = "entryModule", alias = "entry_module")]
    pub entry_module: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub id: String,
    pub path: String,
    pub kind: RouteKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    #[serde(rename = "entryModule", alias = "entry_module")]
    pub entry_module: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RouteKind {
    Page,
    Tab,
    Subpage,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Module {
    pub id: String,
    pub sha256: String,
    pub format: ModuleFormat,
    pub scope: ModuleScope,
    /// Statically resolved module IDs referenced by this module.
    ///
    /// The field is optional on the wire for backwards compatibility with
    /// manifests produced before dependency graph extraction was available.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
}

/// Content-addressed WXS source and its complete, separately verified graph.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewScriptModule {
    pub id: String,
    pub sha256: String,
    pub dependencies: Vec<String>,
}

/// Identity and complete source-to-executable mapping of a View compilation.
/// Original WXS bytes and WXML ASTs stay in `viewScripts` and `templates`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewCompilation {
    pub compiler: String,
    pub version: String,
    pub abi: String,
    pub modules: Vec<CompiledViewModule>,
    pub documents: Vec<CompiledViewDocument>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompiledViewModule {
    pub id: String,
    pub source_sha256: String,
    pub executable_sha256: String,
    pub helper: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompiledViewDocument {
    pub document_id: String,
    pub wxml_ast: String,
    /// Source-keyed programs. Manifest metadata cannot prove AST coverage;
    /// consumers must reject a missing lookup instead of evaluating raw source.
    pub expressions: Vec<CompiledViewExpression>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompiledViewExpression {
    pub source: String,
    pub shorthand: bool,
    pub executable_sha256: String,
    pub helper: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModuleFormat {
    Commonjs,
    Esm,
    Json,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModuleScope {
    App,
    Page,
    Component,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    #[serde(rename = "wxmlAst", alias = "wxml_ast")]
    pub wxml_ast: String,
    #[serde(default)]
    pub bindings: Vec<String>,
    /// WXS aliases belong to their declaring WXML document, not page data.
    #[serde(
        rename = "wxsModules",
        alias = "wxs_modules",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub wxs_modules: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Style {
    pub id: String,
    #[serde(rename = "wxssIr", alias = "wxss_ir")]
    pub wxss_ir: String,
    pub scope: StyleScope,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    pub owner: String,
    #[serde(rename = "usingComponents", alias = "using_components", default)]
    pub using_components: BTreeMap<String, String>,
    /// Whether the component opts into named `<slot name="...">` outlets.
    ///
    /// WeChat defaults this option to `false`; keeping it optional preserves
    /// the manifest v1 wire form for older packers while allowing newer packs
    /// to distinguish an explicit `multipleSlots` declaration.
    #[serde(
        rename = "multipleSlots",
        alias = "multiple_slots",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub multiple_slots: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StyleScope {
    App,
    Page,
    Component,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub path: String,
    pub sha256: String,
    pub mime: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilitySupport {
    Full,
    Partial,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Integrity {
    pub algorithm: String,
    pub root: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    InvalidField { field: &'static str, reason: String },
    DuplicateId(String),
    DuplicatePath(String),
    InvalidHash { field: String, value: String },
    InvalidIntegrity(String),
    Serialization(String),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidField { field, reason } => write!(f, "invalid {field}: {reason}"),
            Self::DuplicateId(id) => write!(f, "duplicate IR id: {id}"),
            Self::DuplicatePath(path) => write!(f, "duplicate asset path: {path}"),
            Self::InvalidHash { field, value } => write!(f, "invalid SHA-256 in {field}: {value}"),
            Self::InvalidIntegrity(msg) => write!(f, "invalid integrity: {msg}"),
            Self::Serialization(msg) => write!(f, "manifest serialization failed: {msg}"),
        }
    }
}

impl std::error::Error for ManifestError {}

impl Default for ContainerManifestV1 {
    fn default() -> Self {
        Self {
            schema_version: MANIFEST_SCHEMA_VERSION,
            protocol_version: "1.0".into(),
            compiler: CompilerInfo {
                name: "weapp-vite".into(),
                commit: String::new(),
                platform: "weapp".into(),
            },
            app: AppInfo {
                app_json: String::new(),
                entry_module: String::new(),
            },
            routes: Vec::new(),
            modules: Vec::new(),
            view_scripts: Vec::new(),
            view_compilation: None,
            modern_view: None,
            rendering: None,
            templates: Vec::new(),
            styles: Vec::new(),
            components: Vec::new(),
            assets: Vec::new(),
            capabilities: BTreeMap::new(),
            integrity: Integrity {
                algorithm: "sha256".into(),
                root: String::new(),
            },
        }
    }
}


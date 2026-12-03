impl ContainerManifestV1 {
    pub fn is_game(&self) -> bool {
        self.schema_version == GAME_MANIFEST_SCHEMA_VERSION
    }

    /// Manifest-level prerequisite for retaining a live execution session.
    /// Compiler provenance and presentation resources may change; registrations,
    /// module graphs, configuration and declared capabilities must stay fixed.
    /// Callers still validate the candidate's blobs and component topology before
    /// publishing a frame. A `true` result alone does not accept a portable pack.
    pub fn can_replace_presentation_with(&self, next: &Self) -> bool {
        let bindings = |manifest: &Self| {
            manifest
                .templates
                .iter()
                .filter(|template| !template.wxs_modules.is_empty())
                .map(|template| (template.id.clone(), template.wxs_modules.clone()))
                .collect::<BTreeMap<_, _>>()
        };
        // Older v1 producers retained external WXS as ordinary assets. Those
        // bytes are executable input even without a viewScripts module table.
        let legacy_wxs = |manifest: &Self| {
            manifest
                .assets
                .iter()
                .filter(|asset| asset.path.ends_with(".wxs"))
                .cloned()
                .collect::<Vec<_>>()
        };
        let has_stateful_view_code = |manifest: &Self| {
            manifest.modern_view.is_some()
                || !manifest.view_scripts.is_empty()
                || manifest
                    .templates
                    .iter()
                    .any(|template| !template.wxs_modules.is_empty())
                || manifest
                    .assets
                    .iter()
                    .any(|asset| asset.path.ends_with(".wxs"))
        };
        let documents = |manifest: &Self| {
            manifest
                .templates
                .iter()
                .map(|template| (template.id.clone(), template.wxml_ast.clone()))
                .collect::<BTreeMap<_, _>>()
        };
        let has_stateful_view_code = has_stateful_view_code(self) || has_stateful_view_code(next);
        // Compiler/ABI and WXS executable identities are execution inputs.
        // Compiled document expressions alone have no module-owned state:
        // the host may validate them in an isolated presentation candidate.
        let same_compilation = match (&self.view_compilation, &next.view_compilation) {
            (None, None) => true,
            (Some(current), Some(next)) => {
                current.compiler == next.compiler
                    && current.version == next.version
                    && current.abi == next.abi
                    && current.modules == next.modules
                    && (!has_stateful_view_code || current.documents == next.documents)
            }
            _ => false,
        };
        // WXML chooses when/how often stateful View modules execute. Until a
        // native View heap can be forked, changed documents require a fresh
        // session when WXS state exists, even if module bytes are unchanged.
        let same_view_inputs = !has_stateful_view_code || documents(self) == documents(next);
        self.schema_version == next.schema_version
            && same_view_inputs
            && self.protocol_version == next.protocol_version
            && self.app == next.app
            && self.routes == next.routes
            && self.modules == next.modules
            && self.view_scripts == next.view_scripts
            && self.modern_view == next.modern_view
            && self.rendering == next.rendering
            && same_compilation
            && bindings(self) == bindings(next)
            && legacy_wxs(self) == legacy_wxs(next)
            && self.components == next.components
            && self.capabilities == next.capabilities
    }

    /// Validate the schema and references before handing the manifest to a host.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.schema_version != MANIFEST_SCHEMA_VERSION
            && self.schema_version != MODERN_MANIFEST_SCHEMA_VERSION
            && self.schema_version != RENDERING_MANIFEST_SCHEMA_VERSION
            && self.schema_version != GAME_MANIFEST_SCHEMA_VERSION
        {
            return Err(ManifestError::InvalidField {
                field: "schema_version",
                reason: format!(
                    "expected manifest schema 1, 2, 3 or 4, got {}",
                    self.schema_version
                ),
            });
        }
        if (self.schema_version == MANIFEST_SCHEMA_VERSION && self.modern_view.is_some())
            || (self.schema_version == MODERN_MANIFEST_SCHEMA_VERSION && self.modern_view.is_none())
        {
            return Err(ManifestError::InvalidField {
                field: "modernView",
                reason:
                    "modern View requires schemaVersion 2 or 3; schemaVersion 2 requires modernView"
                        .into(),
            });
        }
        if (self.schema_version == RENDERING_MANIFEST_SCHEMA_VERSION) != self.rendering.is_some() {
            return Err(ManifestError::InvalidField {
                field: "rendering",
                reason: "rendering requires schemaVersion 3 and schemaVersion 3 requires rendering"
                    .into(),
            });
        }
        if self.schema_version == GAME_MANIFEST_SCHEMA_VERSION {
            if self.app.app_json != "game.json" || self.app.entry_module != "game.js" {
                return Err(ManifestError::InvalidField {
                    field: "app",
                    reason: "game manifests require game.json and game.js".into(),
                });
            }
            if !self.routes.is_empty() {
                return Err(ManifestError::InvalidField {
                    field: "routes",
                    reason: "game manifests cannot declare page routes".into(),
                });
            }
            if !self.templates.is_empty()
                || !self.styles.is_empty()
                || !self.components.is_empty()
                || !self.view_scripts.is_empty()
                || self.view_compilation.is_some()
                || self.modern_view.is_some()
                || self.rendering.is_some()
            {
                return Err(ManifestError::InvalidField {
                    field: "game",
                    reason: "game manifests cannot carry page View resources".into(),
                });
            }
            if self.assets.iter().any(|asset| {
                let path = asset.path.to_ascii_lowercase();
                [".wxml", ".wxss", ".wxs"]
                    .iter()
                    .any(|extension| path.ends_with(extension))
            }) {
                return Err(ManifestError::InvalidField {
                    field: "assets",
                    reason: "game manifests cannot carry page View resources".into(),
                });
            }
            let game_modules = self
                .modules
                .iter()
                .filter(|module| module.id == "module:game.json" || module.id == "module:game.js")
                .count();
            if game_modules != 2 {
                return Err(ManifestError::InvalidField {
                    field: "modules",
                    reason: "game manifests require module:game.json and module:game.js".into(),
                });
            }
            if self
                .modules
                .iter()
                .any(|module| module.scope != ModuleScope::App)
            {
                return Err(ManifestError::InvalidField {
                    field: "modules.scope",
                    reason: "game modules must be app-scoped".into(),
                });
            }
            let game_json = self
                .modules
                .iter()
                .find(|module| module.id == "module:game.json");
            let game_js = self
                .modules
                .iter()
                .find(|module| module.id == "module:game.js");
            if game_json.is_none_or(|module| {
                module.format != ModuleFormat::Json || module.scope != ModuleScope::App
            }) || game_js.is_none_or(|module| {
                !matches!(module.format, ModuleFormat::Commonjs | ModuleFormat::Esm)
                    || module.scope != ModuleScope::App
            }) {
                return Err(ManifestError::InvalidField {
                    field: "modules",
                    reason: "game entry modules must be app-scoped game.json and game.js".into(),
                });
            }
        }
        self.validate_rendering()?;
        self.validate_modern_view()?;
        if !valid_protocol_version(&self.protocol_version) {
            return Err(ManifestError::InvalidField {
                field: "protocol_version",
                reason: "must use the major.minor form".into(),
            });
        }
        if self.compiler.name != "weapp-vite" {
            return Err(ManifestError::InvalidField {
                field: "compiler.name",
                reason: "must be weapp-vite".into(),
            });
        }
        if self.compiler.platform != "weapp" {
            return Err(ManifestError::InvalidField {
                field: "compiler.platform",
                reason: "must be weapp".into(),
            });
        }
        if self.compiler.commit.is_empty() {
            return Err(ManifestError::InvalidField {
                field: "compiler.commit",
                reason: "cannot be empty".into(),
            });
        }
        if !valid_relative_path(&self.app.app_json) || !valid_relative_path(&self.app.entry_module)
        {
            return Err(ManifestError::InvalidField {
                field: "app",
                reason: "app_json and entry_module are required".into(),
            });
        }
        if self.integrity.algorithm != "sha256" {
            return Err(ManifestError::InvalidIntegrity(
                "algorithm must be sha256".into(),
            ));
        }
        if !self.integrity.root.is_empty() && !is_sha256(&self.integrity.root) {
            return Err(ManifestError::InvalidHash {
                field: "integrity.root".into(),
                value: self.integrity.root.clone(),
            });
        }

        let mut ids = std::collections::HashSet::new();
        for id in self
            .routes
            .iter()
            .map(|x| &x.id)
            .chain(self.modules.iter().map(|x| &x.id))
            .chain(self.view_scripts.iter().map(|x| &x.id))
            .chain(self.templates.iter().map(|x| &x.id))
            .chain(self.styles.iter().map(|x| &x.id))
            .chain(self.components.iter().map(|x| &x.id))
        {
            if id.is_empty() || !ids.insert(id) {
                return Err(ManifestError::DuplicateId(id.clone()));
            }
        }
        for route in &self.routes {
            if !route.id.starts_with("route:")
                || !valid_relative_path(&route.path)
                || !valid_relative_path(&route.entry_module)
                || route
                    .config
                    .as_deref()
                    .is_some_and(|path| !valid_relative_path(path))
            {
                return Err(ManifestError::InvalidField {
                    field: "routes",
                    reason: format!("invalid route {}", route.id),
                });
            }
        }
        for module in &self.modules {
            if !module.id.starts_with("module:") || module.id.ends_with(".wxs") {
                return Err(ManifestError::InvalidField {
                    field: "modules",
                    reason: format!("invalid module id {}", module.id),
                });
            }
            if has_duplicates(&module.dependencies)
                || module
                    .dependencies
                    .iter()
                    .any(|dependency| !dependency.starts_with("module:"))
            {
                return Err(ManifestError::InvalidField {
                    field: "modules.dependencies",
                    reason: format!("invalid dependencies for {}", module.id),
                });
            }
        }
        let module_ids = self
            .modules
            .iter()
            .map(|module| module.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        for module in &self.modules {
            if let Some(dependency) = module
                .dependencies
                .iter()
                .find(|dependency| !module_ids.contains(dependency.as_str()))
            {
                return Err(ManifestError::InvalidField {
                    field: "modules.dependencies",
                    reason: format!("{} references undeclared module {dependency}", module.id),
                });
            }
        }
        let view_ids = self
            .view_scripts
            .iter()
            .map(|module| module.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        for module in &self.view_scripts {
            if !valid_view_script_id(&module.id) {
                return Err(ManifestError::InvalidField {
                    field: "viewScripts",
                    reason: format!("invalid WXS module id {}", module.id),
                });
            }
            if !is_sha256(&module.sha256) {
                return Err(ManifestError::InvalidHash {
                    field: format!("view script {}", module.id),
                    value: module.sha256.clone(),
                });
            }
            if has_duplicates(&module.dependencies)
                || module.dependencies.iter().any(|dependency| {
                    !valid_external_wxs_id(dependency) || !view_ids.contains(dependency.as_str())
                })
            {
                return Err(ManifestError::InvalidField {
                    field: "viewScripts.dependencies",
                    reason: format!("invalid or undeclared WXS dependency for {}", module.id),
                });
            }
        }
        for template in &self.templates {
            if !template.id.starts_with("template:")
                || !is_blob_pointer(&template.wxml_ast)
                || has_duplicates(&template.bindings)
                || (!template.wxs_modules.is_empty()
                    && !template
                        .id
                        .strip_prefix("template:")
                        .is_some_and(|path| valid_wxs_source_path(path, ".wxml")))
            {
                return Err(ManifestError::InvalidField {
                    field: "templates",
                    reason: format!("invalid template {}", template.id),
                });
            }
            for (alias, target) in &template.wxs_modules {
                let inline_owner = target
                    .strip_prefix("wxs:")
                    .and_then(|id| id.split_once('#'));
                if !valid_wxs_module_name(alias)
                    || !view_ids.contains(target.as_str())
                    || inline_owner.is_some_and(|(owner, name)| {
                        template.id.strip_prefix("template:") != Some(owner) || alias != name
                    })
                {
                    return Err(ManifestError::InvalidField {
                        field: "templates.wxsModules",
                        reason: format!(
                            "invalid WXS binding {alias} -> {target} in {}",
                            template.id
                        ),
                    });
                }
            }
        }
        for module in &self.view_scripts {
            if let Some((owner, alias)) = module
                .id
                .strip_prefix("wxs:")
                .and_then(|id| id.split_once('#'))
            {
                if !self.templates.iter().any(|template| {
                    template.id.strip_prefix("template:") == Some(owner)
                        && template.wxs_modules.get(alias) == Some(&module.id)
                }) {
                    return Err(ManifestError::InvalidField {
                        field: "viewScripts",
                        reason: format!(
                            "inline WXS {} has no declaring template binding",
                            module.id
                        ),
                    });
                }
            }
        }
        if let Some(compilation) = &self.view_compilation {
            self.validate_view_compilation(compilation)?;
        }
        for style in &self.styles {
            if !style.id.starts_with("style:") || !is_blob_pointer(&style.wxss_ir) {
                return Err(ManifestError::InvalidField {
                    field: "styles",
                    reason: format!("invalid style {}", style.id),
                });
            }
        }
        for component in &self.components {
            if !component.id.starts_with("components:")
                || !valid_relative_path(&component.owner)
                || component
                    .using_components
                    .iter()
                    .any(|(name, target)| name.is_empty() || target.is_empty())
            {
                return Err(ManifestError::InvalidField {
                    field: "components",
                    reason: format!("invalid component {}", component.id),
                });
            }
        }
        let mut paths = std::collections::HashSet::new();
        for asset in &self.assets {
            if view_ids.contains(format!("wxs:{}", asset.path).as_str()) {
                return Err(ManifestError::InvalidField {
                    field: "assets",
                    reason: format!(
                        "WXS {} is declared as both a view script and an asset",
                        asset.path
                    ),
                });
            }
            if !valid_relative_path(&asset.path) || !paths.insert(&asset.path) {
                return Err(ManifestError::DuplicatePath(asset.path.clone()));
            }
            if !is_sha256(&asset.sha256) {
                return Err(ManifestError::InvalidHash {
                    field: format!("asset {}", asset.path),
                    value: asset.sha256.clone(),
                });
            }
        }
        for module in &self.modules {
            if !is_sha256(&module.sha256) {
                return Err(ManifestError::InvalidHash {
                    field: format!("module {}", module.id),
                    value: module.sha256.clone(),
                });
            }
        }
        for name in self.capabilities.keys() {
            if !valid_capability_name(name) {
                return Err(ManifestError::InvalidField {
                    field: "capabilities",
                    reason: format!("invalid capability name {name}"),
                });
            }
        }
        Ok(())
    }

    fn validate_view_compilation(
        &self,
        compilation: &ViewCompilation,
    ) -> Result<(), ManifestError> {
        for (field, actual, expected) in [
            (
                "viewCompilation.compiler",
                compilation.compiler.as_str(),
                VIEW_COMPILER_NAME,
            ),
            (
                "viewCompilation.version",
                compilation.version.as_str(),
                VIEW_COMPILER_VERSION,
            ),
            (
                "viewCompilation.abi",
                compilation.abi.as_str(),
                VIEW_COMPILER_ABI,
            ),
        ] {
            if actual != expected {
                return Err(ManifestError::InvalidField {
                    field,
                    reason: format!("expected {expected}, got {actual}"),
                });
            }
        }

        let source_modules = self
            .view_scripts
            .iter()
            .map(|module| (module.id.as_str(), module.sha256.as_str()))
            .collect::<BTreeMap<_, _>>();
        let mut modules = std::collections::HashSet::new();
        for module in &compilation.modules {
            if !valid_view_script_id(&module.id) || !modules.insert(module.id.as_str()) {
                return Err(ManifestError::InvalidField {
                    field: "viewCompilation.modules",
                    reason: format!("invalid or duplicate compiled module {}", module.id),
                });
            }
            for (field, hash) in [
                ("sourceSha256", &module.source_sha256),
                ("executableSha256", &module.executable_sha256),
            ] {
                if !is_sha256(hash) {
                    return Err(ManifestError::InvalidHash {
                        field: format!("viewCompilation.modules.{}.{field}", module.id),
                        value: hash.clone(),
                    });
                }
            }
            if source_modules.get(module.id.as_str()).copied()
                != Some(module.source_sha256.as_str())
            {
                return Err(ManifestError::InvalidField {
                    field: "viewCompilation.modules",
                    reason: format!(
                        "source mapping does not match viewScripts for {}",
                        module.id
                    ),
                });
            }
            if !valid_view_compilation_helper(&module.helper) {
                return Err(ManifestError::InvalidField {
                    field: "viewCompilation.modules.helper",
                    reason: format!("invalid or reserved helper {}", module.helper),
                });
            }
        }
        if modules.len() != source_modules.len() {
            return Err(ManifestError::InvalidField {
                field: "viewCompilation.modules",
                reason: "must compile every viewScripts module exactly once".into(),
            });
        }

        let source_documents = self
            .templates
            .iter()
            .filter(|template| !self.is_modern_document(&template.id))
            .map(|template| {
                (
                    template.id.strip_prefix("template:").unwrap_or_default(),
                    template.wxml_ast.as_str(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut documents = std::collections::HashSet::new();
        for document in &compilation.documents {
            if !valid_wxs_source_path(&document.document_id, ".wxml")
                || !documents.insert(document.document_id.as_str())
                || source_documents.get(document.document_id.as_str()).copied()
                    != Some(document.wxml_ast.as_str())
            {
                return Err(ManifestError::InvalidField {
                    field: "viewCompilation.documents",
                    reason: format!(
                        "invalid, duplicate or mismatched compiled document {}",
                        document.document_id
                    ),
                });
            }
            let mut expressions = std::collections::HashSet::new();
            for expression in &document.expressions {
                if expression.source.trim().is_empty()
                    || !expressions.insert((expression.source.as_str(), expression.shorthand))
                {
                    return Err(ManifestError::InvalidField {
                        field: "viewCompilation.documents.expressions",
                        reason: format!(
                            "empty or duplicate expression in {}",
                            document.document_id
                        ),
                    });
                }
                if !is_sha256(&expression.executable_sha256) {
                    return Err(ManifestError::InvalidHash {
                        field: format!(
                            "viewCompilation.documents.{}.expressions.executableSha256",
                            document.document_id
                        ),
                        value: expression.executable_sha256.clone(),
                    });
                }
                if !valid_view_compilation_helper(&expression.helper) {
                    return Err(ManifestError::InvalidField {
                        field: "viewCompilation.documents.expressions.helper",
                        reason: format!("invalid or reserved helper {}", expression.helper),
                    });
                }
            }
        }
        if documents.len() != source_documents.len() {
            return Err(ManifestError::InvalidField {
                field: "viewCompilation.documents",
                reason: "must compile every template document exactly once".into(),
            });
        }
        Ok(())
    }

    /// Return stable UTF-8 JSON with recursively sorted object keys. This
    /// matches the JavaScript packer's canonicalizer and is used for roots.
    pub fn canonical_json(&self) -> Result<Vec<u8>, ManifestError> {
        let value =
            serde_json::to_value(self).map_err(|e| ManifestError::Serialization(e.to_string()))?;
        Ok(canonicalize_value(&value).into_bytes())
    }

    /// Compute the content root with the root field blanked, avoiding a
    /// self-referential hash.
    pub fn computed_integrity_root(&self) -> Result<String, ManifestError> {
        let mut unsigned = self.clone();
        unsigned.integrity.root.clear();
        let bytes = unsigned.canonical_json()?;
        Ok(hex_digest(&bytes))
    }

    pub fn refresh_integrity(&mut self) -> Result<(), ManifestError> {
        self.integrity.algorithm = "sha256".into();
        self.integrity.root = self.computed_integrity_root()?;
        Ok(())
    }

    pub fn verify_integrity(&self) -> Result<(), ManifestError> {
        self.validate()?;
        let expected = self.computed_integrity_root()?;
        if self.integrity.root != expected {
            return Err(ManifestError::InvalidIntegrity(format!(
                "root mismatch: expected {expected}, got {}",
                self.integrity.root
            )));
        }
        Ok(())
    }
}

pub fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_relative_path(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('/')
        && !value.split('/').any(|part| part == ".." || part.is_empty())
}

fn valid_wxs_source_path(value: &str, suffix: &str) -> bool {
    valid_relative_path(value)
        && value.ends_with(suffix)
        && !value
            .chars()
            .any(|character| character.is_control() || matches!(character, '\\' | '#' | '?' | ':'))
        && !value.split('/').any(|part| part == ".")
}

fn valid_external_wxs_id(value: &str) -> bool {
    value
        .strip_prefix("wxs:")
        .is_some_and(|path| valid_wxs_source_path(path, ".wxs"))
}

fn valid_view_script_id(value: &str) -> bool {
    let Some(source) = value.strip_prefix("wxs:") else {
        return false;
    };
    match source.split_once('#') {
        Some((owner, alias)) => {
            valid_wxs_source_path(owner, ".wxml") && valid_wxs_module_name(alias)
        }
        None => valid_wxs_source_path(source, ".wxs"),
    }
}

fn valid_wxs_module_name(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_alphabetic()
                || byte == b'_'
                || byte == b'$'
                || (index > 0 && byte.is_ascii_digit())
        })
        && !matches!(
            value,
            "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "package"
                | "private"
                | "protected"
                | "public"
                | "return"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typeof"
                | "var"
                | "void"
                | "while"
                | "with"
                | "yield"
                | "await"
        )
}

fn valid_view_compilation_helper(value: &str) -> bool {
    value.starts_with("__wc")
        && valid_wxs_module_name(value)
        && !matches!(
            value,
            "eval"
                | "arguments"
                | "require"
                | "module"
                | "exports"
                | "undefined"
                | "NaN"
                | "Infinity"
                | "getDate"
                | "getRegExp"
        )
}

/// Capability keys cover wx APIs, Page/Component instance methods, and global
/// runtime helpers. Instance methods have one identifier, not an arbitrary
/// namespace chain; other globals remain single JavaScript identifiers.
fn valid_capability_name(value: &str) -> bool {
    let identifier = |value: &str| {
        !value.is_empty()
            && value.bytes().enumerate().all(|(index, byte)| {
                byte.is_ascii_alphabetic()
                    || byte == b'_'
                    || byte == b'$'
                    || (index > 0 && byte.is_ascii_digit())
            })
    };
    if let Some(value) = value.strip_prefix("object:") {
        let parts = value.split('.').collect::<Vec<_>>();
        return parts.len() == 2 && parts.iter().all(|part| identifier(part));
    }
    if let Some(value) = value.strip_prefix("component:") {
        return !value.is_empty()
            && value
                .split('.')
                .all(|part| !part.is_empty() && part.split('-').all(identifier));
    }
    if let Some(value) = value.strip_prefix("weappContainer.") {
        return !value.is_empty() && value.split('.').all(identifier);
    }
    if let Some(name) = value.strip_prefix("wx.") {
        return !name.is_empty()
            && name.split('.').all(|segment| {
                !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_alphanumeric())
            });
    }
    let value = value
        .strip_prefix("Page.")
        .or_else(|| value.strip_prefix("Component."))
        .unwrap_or(value);
    !value.is_empty()
        && value.bytes().enumerate().all(|(index, byte)| {
            (index == 0 && (byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'))
                || (index > 0 && (byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'))
        })
}

fn is_blob_pointer(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(is_sha256)
}

fn has_duplicates(values: &[String]) -> bool {
    let mut seen = std::collections::HashSet::new();
    values.iter().any(|value| !seen.insert(value))
}

fn canonicalize_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".into(),
        serde_json::Value::Bool(value) => value.to_string(),
        serde_json::Value::Number(value) => value.to_string(),
        serde_json::Value::String(value) => {
            serde_json::to_string(value).expect("JSON string serialization cannot fail")
        }
        serde_json::Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(canonicalize_value)
                .collect::<Vec<_>>()
                .join(",")
        ),
        serde_json::Value::Object(values) => {
            let mut entries = values.iter().collect::<Vec<_>>();
            entries.sort_by(|(left, _), (right, _)| left.as_bytes().cmp(right.as_bytes()));
            let values = entries
                .into_iter()
                .map(|(key, value)| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(key).expect("JSON key serialization cannot fail"),
                        canonicalize_value(value)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{values}}}")
        }
    }
}

pub fn hex_digest(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_encode(&digest)
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

#[cfg(test)]
#[cfg(test)]
#[path = "../manifest_contract_tests.rs"]
mod tests;


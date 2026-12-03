impl Drop for ViewExecution {
    fn drop(&mut self) {
        if let Some(engine) = &mut self.engine {
            engine.dispose();
        }
        if let Some(engine) = &mut self.modern_engine {
            engine.dispose();
        }
    }
}

#[cfg(test)]
#[path = "../view_execution_policy_tests.rs"]
mod policy_tests;

pub(crate) fn remaining_budget(
    started: Instant,
    budget: &ViewExecutionBudget,
) -> Result<ViewExecutionBudget, BridgeError> {
    if budget
        .cancellation
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(view_error(&ViewEngineError::new(
            ViewEngineErrorCode::Cancelled,
            "View frontier was cancelled before native entry",
        )));
    }
    let timeout = budget
        .timeout
        .checked_sub(started.elapsed())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| {
            view_error(&ViewEngineError::new(
                ViewEngineErrorCode::Timeout,
                "View frontier deadline expired",
            ))
        })?;
    Ok(ViewExecutionBudget {
        timeout,
        cancellation: budget.cancellation.clone(),
    })
}

fn native_provider(kind: EngineKind, modern: bool) -> Result<Box<dyn ViewEngine>, BridgeError> {
    let _ = modern;
    match kind {
        #[cfg(feature = "quickjs-native")]
        EngineKind::Quickjs => (if modern {
            container_engine_quickjs::QuickJsViewEngine::new_modern(
                container_engine_quickjs::QuickJsConfig::default(),
            )
        } else {
            container_engine_quickjs::QuickJsViewEngine::new(
                container_engine_quickjs::QuickJsConfig::default(),
            )
        })
        .map(|engine| Box::new(engine) as Box<dyn ViewEngine>)
        .map_err(|error| view_error(&error)),
        #[cfg(feature = "v8-native")]
        EngineKind::V8 => (if modern {
            container_engine_v8::V8ViewEngine::new_modern(container_engine_v8::V8Config::default())
        } else {
            container_engine_v8::V8ViewEngine::new(container_engine_v8::V8Config::default())
        })
        .map(|engine| Box::new(engine) as Box<dyn ViewEngine>)
        .map_err(|error| view_error(&error)),
        #[allow(unreachable_patterns)]
        _ => Err(view_error(&unavailable())),
    }
}

pub(crate) fn modern_modules(
    manifest: &ContainerManifestV1,
    blobs: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<ViewModuleSource>, BridgeError> {
    let Some(modern) = &manifest.modern_view else {
        return Ok(Vec::new());
    };
    for hash in modern.blob_hashes() {
        let bytes = crate::lookup_render_blob(blobs, &format!("sha256:{hash}"))?;
        if container_ir::hex_digest(bytes) != hash {
            return Err(invalid_batch("modern View blob SHA-256 mismatch"));
        }
        std::str::from_utf8(bytes).map_err(|_| invalid_batch("modern View source is not UTF-8"))?;
    }
    crate::modern_source_map::ModernSourceMaps::load(manifest, blobs).map_err(invalid_batch)?;
    modern
        .units
        .iter()
        .map(|unit| {
            let source =
                crate::lookup_render_blob(blobs, &format!("sha256:{}", unit.executable_sha256))?;
            Ok(ViewModuleSource {
                id: unit.id.clone(),
                source: String::from_utf8(source.to_vec())
                    .map_err(|_| invalid_batch("modern executable is not UTF-8"))?,
                dependencies: Vec::new(),
                compilation: None,
            })
        })
        .collect()
}

fn modern_bindings(
    manifest: &ContainerManifestV1,
    document_id: &str,
) -> Option<BTreeMap<String, String>> {
    let unit = manifest
        .modern_view
        .as_ref()?
        .unit_for_document(document_id)?;
    let document = unit
        .documents
        .iter()
        .find(|entry| entry.document_id == document_id)?;
    Some(
        document
            .aliases
            .iter()
            .map(|alias| (alias.clone(), unit.id.clone()))
            .collect(),
    )
}

fn validate_document_profiles(
    manifest: &ContainerManifestV1,
    templates: &BTreeMap<String, WxmlAst>,
) -> Result<(), BridgeError> {
    fn visit(
        manifest: &ContainerManifestV1,
        owner: &str,
        nodes: &[container_ir::WxmlNode],
    ) -> Result<(), BridgeError> {
        for node in nodes {
            if let container_ir::WxmlNode::Element {
                tag,
                attrs,
                children,
                ..
            } = node
            {
                if tag == "wxs" && manifest.is_modern_document(owner) {
                    return Err(invalid_batch("modern documents cannot declare WXS"));
                }
                if tag == "include" || tag == "import" {
                    let request = attrs
                        .get("src")
                        .ok_or_else(|| invalid_batch("missing template dependency"))?;
                    let request = request.strip_prefix("template:").unwrap_or(request);
                    let mut parts = if request.starts_with('/') {
                        Vec::new()
                    } else {
                        owner.split('/').collect::<Vec<_>>()
                    };
                    if !request.starts_with('/') {
                        parts.pop();
                    }
                    for part in request.split('/') {
                        match part {
                            "" | "." => {}
                            ".." => {
                                if parts.pop().is_none() {
                                    return Err(invalid_batch("template dependency escapes root"));
                                }
                            }
                            part => parts.push(part),
                        }
                    }
                    let resolved = parts.join("/");
                    let direct = request.trim_start_matches("./").trim_start_matches('/');
                    let target = if manifest
                        .templates
                        .iter()
                        .any(|entry| entry.id == format!("template:{resolved}"))
                    {
                        resolved.as_str()
                    } else {
                        direct
                    };
                    if manifest.is_modern_document(owner) != manifest.is_modern_document(target) {
                        return Err(invalid_batch(
                            "WXML import/include cannot cross View profiles",
                        ));
                    }
                    if let Some(modern) = &manifest.modern_view {
                        if let (Some(source), Some(target)) = (
                            modern.unit_for_document(owner),
                            modern.unit_for_document(target),
                        ) {
                            if source.id != target.id {
                                return Err(invalid_batch(
                                    "one modern template graph must use one execution unit",
                                ));
                            }
                        }
                    }
                }
                visit(manifest, owner, children)?;
            }
        }
        Ok(())
    }
    for (id, ast) in templates {
        visit(manifest, canonical_document(id)?, &ast.nodes)?;
    }
    Ok(())
}

fn validate_manifest(manifest: &ContainerManifestV1) -> Result<(), BridgeError> {
    manifest
        .validate()
        .map_err(|error| BridgeError::new(BridgeErrorCode::InvalidManifest, error.to_string()))
}

fn program_digest(manifest: &ContainerManifestV1) -> Result<String, BridgeError> {
    let mut modules = manifest
        .view_scripts
        .iter()
        .map(|module| {
            let mut dependencies = module.dependencies.clone();
            dependencies.sort();
            (module.id.clone(), module.sha256.clone(), dependencies)
        })
        .collect::<Vec<_>>();
    modules.sort_by(|left, right| left.0.cmp(&right.0));
    // Lexical bindings are fixed per (scope, document) in the native realm.
    // Changing them also changes the executable View program, even when all
    // source hashes are unchanged. Ordinary WXML edits do not reset caches.
    let bindings = manifest
        .templates
        .iter()
        .filter(|template| !template.wxs_modules.is_empty())
        .map(|template| (template.id.clone(), template.wxs_modules.clone()))
        .collect::<BTreeMap<_, _>>();
    let bytes = serde_json::to_vec(&(
        modules,
        bindings,
        &manifest.view_compilation,
        &manifest.modern_view,
    ))
    .map_err(|error| {
        BridgeError::new(
            BridgeErrorCode::Render,
            format!("cannot fingerprint View module program: {error}"),
        )
    })?;
    Ok(container_ir::hex_digest(&bytes))
}

pub(crate) fn compiled_source(
    blobs: &BTreeMap<String, Vec<u8>>,
    sha256: &str,
    helper: &str,
    abi: &str,
) -> Result<ViewCompiledSource, BridgeError> {
    let bytes = crate::lookup_render_blob(blobs, &format!("sha256:{sha256}"))?;
    if container_ir::hex_digest(bytes) != sha256 {
        return Err(BridgeError::new(
            BridgeErrorCode::Render,
            "compiled View source SHA-256 mismatch",
        ));
    }
    let code = std::str::from_utf8(bytes).map_err(|error| {
        BridgeError::new(
            BridgeErrorCode::Render,
            format!("compiled View source is not UTF-8: {error}"),
        )
    })?;
    Ok(ViewCompiledSource {
        code: code.into(),
        helper: helper.into(),
        abi: abi.into(),
    })
}

fn canonical_document(template: &str) -> Result<&str, BridgeError> {
    let document = template.strip_prefix("template:").unwrap_or(template);
    WxmlLexicalOrigin::from_document(document).map_err(|error| invalid_batch(error.to_string()))?;
    Ok(document)
}

fn unavailable() -> ViewEngineError {
    ViewEngineError::new(
        ViewEngineErrorCode::Unavailable,
        "selected native View provider is unavailable; no fallback is permitted",
    )
}

fn invalid_view_receipt(message: impl Into<String>) -> ViewEngineError {
    ViewEngineError::new(ViewEngineErrorCode::InvalidBatch, message)
}

fn invalid_batch(message: impl Into<String>) -> BridgeError {
    view_error(&invalid_view_receipt(message))
}

fn elapsed_ns(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

fn view_error(error: &ViewEngineError) -> BridgeError {
    let code = match error.code {
        ViewEngineErrorCode::Unavailable | ViewEngineErrorCode::RequiresReset => {
            BridgeErrorCode::Engine
        }
        ViewEngineErrorCode::Timeout => BridgeErrorCode::Timeout,
        ViewEngineErrorCode::Cancelled => BridgeErrorCode::Cancelled,
        ViewEngineErrorCode::Module => BridgeErrorCode::ModuleLoad,
        ViewEngineErrorCode::Execution
        | ViewEngineErrorCode::UnsupportedValue
        | ViewEngineErrorCode::InvalidBatch => BridgeErrorCode::Render,
    };
    let message = match &error.stack {
        Some(stack) => format!("{}: {}\n{stack}", error.code.as_str(), error.message),
        None => format!("{}: {}", error.code.as_str(), error.message),
    };
    BridgeError::new(code, message)
}

#[cfg(test)]
#[path = "../view_execution_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../view_lazy_tests.rs"]
mod lazy_provider_tests;

#[cfg(test)]
#[path = "../view_first_fault_tests.rs"]
mod first_fault_tests;


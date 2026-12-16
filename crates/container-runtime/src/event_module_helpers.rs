use super::*;

/// Native event records expose public WXML ids to JS, whereas the core route
/// uses unique occurrence identities. The submitted dispatch index is their
/// shared address, including the extra capture listener at a target. Never
/// resolve a public id back to the first matching rendered node.
pub(super) fn event_control_dispatch_index(
    record: &Map<String, Value>,
    dispatches: &[EventDispatch],
) -> Option<usize> {
    let phase = record.get("phase").and_then(Value::as_str)?;
    record
        .get("dispatchIndex")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .filter(|index| {
            dispatches
                .get(*index)
                .is_some_and(|dispatch| event_phase_name(dispatch.phase) == phase)
        })
        .or_else(|| {
            // Legacy records without an index can still name an exact core
            // identity. Public ids are deliberately not searched here.
            let current = record.get("currentTarget").and_then(Value::as_str)?;
            dispatches.iter().position(|dispatch| {
                dispatch.current_target == current && event_phase_name(dispatch.phase) == phase
            })
        })
}

pub(super) fn event_phase_name(phase: container_core::EventPhase) -> &'static str {
    match phase {
        container_core::EventPhase::Capture => "capture",
        container_core::EventPhase::Target => "target",
        container_core::EventPhase::Bubble => "bubble",
    }
}

pub(super) fn module_value_len(value: &Value) -> usize {
    match value {
        Value::Array(values) => values.len(),
        Value::Object(object) => object
            .get("modules")
            .and_then(Value::as_array)
            .map_or(0, Vec::len),
        _ => 0,
    }
}

pub(super) fn visit_module_load_order(
    id: &str,
    pending: &BTreeMap<String, (ModuleFormat, String, Vec<u8>)>,
    loaded: &BTreeMap<String, LoadedModule>,
    manifest: &ContainerManifestV1,
    state: &mut BTreeMap<String, u8>,
    order: &mut Vec<String>,
    visiting: &mut Vec<String>,
) -> Result<(), BridgeError> {
    match state.get(id).copied() {
        Some(2) => return Ok(()),
        Some(1) => {
            let cycle_start = visiting.iter().position(|active| active == id).unwrap_or(0);
            if visiting[cycle_start..].iter().any(|active| {
                pending
                    .get(active)
                    .is_some_and(|(format, _, _)| *format == ModuleFormat::Esm)
            }) {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("ESM module dependency cycle includes {id}"),
                ));
            }
            return Ok(());
        }
        _ => {}
    }
    state.insert(id.to_owned(), 1);
    visiting.push(id.to_owned());
    let declaration = manifest
        .modules
        .iter()
        .find(|module| module.id == id)
        .ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {id} is not declared in the manifest"),
            )
        })?;
    for dependency in &declaration.dependencies {
        if pending.contains_key(dependency) {
            visit_module_load_order(
                dependency, pending, loaded, manifest, state, order, visiting,
            )?;
        } else if !loaded.contains_key(dependency) {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {dependency} must be supplied before {id}"),
            ));
        }
    }
    visiting.pop();
    state.insert(id.to_owned(), 2);
    order.push(id.to_owned());
    Ok(())
}

#[derive(Debug)]
pub(super) struct EsmImportDeclaration {
    pub(super) specifier: String,
    pub(super) default: Option<String>,
    pub(super) namespace: Option<String>,
    pub(super) named: Vec<(String, String)>,
}

#[derive(Debug)]
pub(super) struct EsmExportFromDeclaration {
    pub(super) specifier: String,
    pub(super) names: Vec<(String, String)>,
}

pub(super) fn is_js_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first == '$' || first.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch == '$' || ch.is_ascii_alphanumeric())
}

pub(super) fn decode_js_string(value: &str, quote: char) -> Option<String> {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            output.push(ch);
            continue;
        }
        let escaped = chars.next()?;
        output.push(match escaped {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'b' => '\u{0008}',
            'f' => '\u{000c}',
            '0' => '\0',
            '\\' => '\\',
            '\'' => '\'',
            '"' => '"',
            other => other,
        });
    }
    if quote == '\'' || quote == '"' {
        Some(output)
    } else {
        None
    }
}

pub(super) fn parse_js_string_prefix<'a>(
    input: &'a str,
    module_id: &str,
) -> Result<(String, &'a str), BridgeError> {
    let input = input.trim_start();
    let quote = input.as_bytes().first().copied().ok_or_else(|| {
        BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} has a missing ESM module specifier"),
        )
    })? as char;
    if quote != '\'' && quote != '"' {
        return Err(BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} ESM specifier must be a string literal"),
        ));
    }
    let bytes = input.as_bytes();
    let mut escaped = false;
    let mut end = None;
    for (index, byte) in bytes.iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if *byte == b'\\' {
            escaped = true;
            continue;
        }
        if *byte == quote as u8 {
            end = Some(index);
            break;
        }
    }
    let end = end.ok_or_else(|| {
        BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} has an unterminated ESM string literal"),
        )
    })?;
    let specifier = decode_js_string(&input[1..end], quote).ok_or_else(|| {
        BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} has an invalid ESM string literal"),
        )
    })?;
    Ok((specifier, &input[end + 1..]))
}

pub(super) fn keyword_boundary(byte: Option<u8>) -> bool {
    byte.is_none_or(|byte| !(byte as char).is_ascii_alphanumeric() && byte != b'_' && byte != b'$')
}

pub(super) fn find_esm_keyword(value: &str, keyword: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut quote = None;
    let mut escaped = false;
    let mut brace_depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(current_quote) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == current_quote {
                quote = None;
            }
            index += 1;
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
            index += 1;
            continue;
        }
        match byte {
            b'{' => brace_depth = brace_depth.saturating_add(1),
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            _ => {}
        }
        if brace_depth == 0
            && bytes[index..].starts_with(keyword.as_bytes())
            && keyword_boundary(index.checked_sub(1).and_then(|i| bytes.get(i).copied()))
            && keyword_boundary(bytes.get(index + keyword.len()).copied())
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

pub(super) fn parse_binding_list(
    value: &str,
    module_id: &str,
) -> Result<Vec<(String, String)>, BridgeError> {
    let mut result = Vec::new();
    for item in value.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let parts = item.split_whitespace().collect::<Vec<_>>();
        let (imported, local) = match parts.as_slice() {
            [name] => (*name, *name),
            [name, "as", alias] => (*name, *alias),
            _ => {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {module_id} has an invalid ESM binding: {item}"),
                ));
            }
        };
        if !is_js_identifier(imported) || !is_js_identifier(local) {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {module_id} has an invalid ESM binding: {item}"),
            ));
        }
        result.push((imported.to_owned(), local.to_owned()));
    }
    if result.is_empty() {
        return Err(BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} has an empty ESM binding list"),
        ));
    }
    Ok(result)
}

pub(super) fn strip_statement_terminator(value: &str) -> &str {
    value
        .trim()
        .strip_suffix(';')
        .unwrap_or_else(|| value.trim())
        .trim()
}

pub(super) fn parse_esm_import_statement(
    value: &str,
    module_id: &str,
) -> Result<Option<EsmImportDeclaration>, BridgeError> {
    let trimmed = value.trim();
    let Some(rest) = trimmed.strip_prefix("import") else {
        return Ok(None);
    };
    if !rest
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'(' || *byte == b'.')
    {
        return Ok(None);
    }
    let rest = rest.trim_start();
    if rest.starts_with('(') || rest.starts_with('.') {
        return Err(BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} uses dynamic import or import.meta, which is unsupported"),
        ));
    }
    if rest.starts_with('\'') || rest.starts_with('"') {
        let (specifier, tail) = parse_js_string_prefix(rest, module_id)?;
        if !strip_statement_terminator(tail).is_empty() {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {module_id} has trailing tokens after an ESM side-effect import"),
            ));
        }
        return Ok(Some(EsmImportDeclaration {
            specifier,
            default: None,
            namespace: None,
            named: Vec::new(),
        }));
    }
    let from = find_esm_keyword(rest, "from").ok_or_else(|| {
        BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} ESM import is missing a from clause"),
        )
    })?;
    let clause = rest[..from].trim().trim_end_matches(',').trim();
    let (specifier, tail) = parse_js_string_prefix(&rest[from + "from".len()..], module_id)?;
    if !strip_statement_terminator(tail).is_empty() {
        return Err(BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} has unsupported tokens after ESM import"),
        ));
    }
    let mut default = None;
    let mut namespace = None;
    let mut named = Vec::new();
    if clause.starts_with('{') {
        let end = clause.rfind('}').ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {module_id} has an unterminated ESM named import"),
            )
        })?;
        if !clause[end + 1..].trim().is_empty() {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {module_id} has unsupported ESM import syntax"),
            ));
        }
        named = parse_binding_list(&clause[1..end], module_id)?;
    } else if clause.starts_with('*') {
        let parts = clause.split_whitespace().collect::<Vec<_>>();
        if parts.len() != 3 || parts[0] != "*" || parts[1] != "as" || !is_js_identifier(parts[2]) {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {module_id} has unsupported ESM namespace import syntax"),
            ));
        }
        namespace = Some(parts[2].to_owned());
    } else {
        let (name, remainder) = clause
            .split_once(',')
            .map(|(name, remainder)| (name.trim(), remainder.trim()))
            .unwrap_or((clause.trim(), ""));
        if !is_js_identifier(name) {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {module_id} has an invalid ESM default import"),
            ));
        }
        default = Some(name.to_owned());
        if remainder.is_empty() {
            // `import value from "module"` is a complete default import.
        } else if remainder.starts_with('{') {
            let end = remainder.rfind('}').ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {module_id} has an unterminated ESM named import"),
                )
            })?;
            if !remainder[end + 1..].trim().is_empty() {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {module_id} has unsupported ESM import syntax"),
                ));
            }
            named = parse_binding_list(&remainder[1..end], module_id)?;
        } else if remainder.starts_with('*') {
            let parts = remainder.split_whitespace().collect::<Vec<_>>();
            if parts.len() != 3
                || parts[0] != "*"
                || parts[1] != "as"
                || !is_js_identifier(parts[2])
            {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {module_id} has unsupported ESM namespace import syntax"),
                ));
            }
            namespace = Some(parts[2].to_owned());
        } else {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {module_id} has unsupported ESM import syntax"),
            ));
        }
    }
    Ok(Some(EsmImportDeclaration {
        specifier,
        default,
        namespace,
        named,
    }))
}

pub(super) fn parse_esm_export_from_statement(
    value: &str,
    module_id: &str,
) -> Result<Option<EsmExportFromDeclaration>, BridgeError> {
    let trimmed = value.trim();
    let Some(rest) = trimmed.strip_prefix("export") else {
        return Ok(None);
    };
    if !rest
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_whitespace())
    {
        return Ok(None);
    }
    let rest = rest.trim_start();
    if rest.starts_with('*') {
        return Err(BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} uses export * re-export, which is unsupported"),
        ));
    }
    if !rest.starts_with('{') {
        return Ok(None);
    }
    let end = rest.find('}').ok_or_else(|| {
        BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} has an unterminated ESM re-export"),
        )
    })?;
    let suffix = &rest[end + 1..];
    let Some(from) = find_esm_keyword(suffix, "from") else {
        // `export { local }` is handled by the existing local-export branch.
        return Ok(None);
    };
    let from = end + 1 + from;
    let (specifier, tail) = parse_js_string_prefix(&rest[from + "from".len()..], module_id)?;
    if !strip_statement_terminator(tail).is_empty() {
        return Err(BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} has unsupported tokens after ESM re-export"),
        ));
    }
    let names = parse_binding_list(&rest[1..end], module_id)?;
    Ok(Some(EsmExportFromDeclaration { specifier, names }))
}

// Existing portable packs use both source paths and already-prefixed module
// references for entryModule. Normalize the reference once before looking up
// a factory or its captured Page registration.
pub(super) fn module_reference_id(value: &str) -> String {
    format!("module:{}", value.strip_prefix("module:").unwrap_or(value))
}

pub(super) fn resolve_manifest_module_id(
    from_module: &str,
    specifier: &str,
    manifest: &ContainerManifestV1,
) -> Result<String, BridgeError> {
    let files = manifest
        .modules
        .iter()
        .filter_map(|module| module.id.strip_prefix("module:"))
        .collect::<Vec<_>>();
    let from_file = from_module.strip_prefix("module:").unwrap_or(from_module);
    let dirname = from_file.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
    let mut bases = Vec::new();
    if specifier.starts_with('.') {
        bases.push(format!("{dirname}/{specifier}"));
    } else if let Some(stripped) = specifier.strip_prefix('/') {
        bases.push(stripped.to_owned());
    } else {
        bases.push(specifier.to_owned());
        bases.push(format!("miniprogram_npm/{specifier}"));
        bases.push(format!("node_modules/{specifier}"));
    }
    let mut candidates = Vec::new();
    for base in bases {
        let base = normalize_module_path(&base);
        candidates.push(base.clone());
        // A TypeScript source satisfies the JavaScript specifier when the
        // compiled sibling is absent. `.mjs` and `.cjs` are checked before
        // `.js` because those names also end in `.js`.
        if let Some(twin) = typescript_module_twin(&base) {
            candidates.push(twin);
        }
        if !has_script_extension(&base) {
            for suffix in SCRIPT_MODULE_SUFFIXES {
                candidates.push(format!("{base}{suffix}"));
            }
            for suffix in SCRIPT_MODULE_SUFFIXES {
                candidates.push(format!("{base}/index{suffix}"));
            }
        }
    }
    for candidate in candidates {
        if files.iter().any(|file| *file == candidate) {
            return Ok(format!("module:{candidate}"));
        }
    }
    Err(BridgeError::new(
        BridgeErrorCode::ModuleLoad,
        format!("module {from_module} cannot resolve ESM dependency {specifier}"),
    ))
}

const SCRIPT_MODULE_SUFFIXES: &[&str] = &[".js", ".mjs", ".cjs", ".ts", ".mts", ".cts", ".json"];

fn has_script_extension(value: &str) -> bool {
    SCRIPT_MODULE_SUFFIXES
        .iter()
        .any(|suffix| value.ends_with(suffix))
}

fn typescript_module_twin(value: &str) -> Option<String> {
    if let Some(stem) = value.strip_suffix(".mjs") {
        Some(format!("{stem}.mts"))
    } else if let Some(stem) = value.strip_suffix(".cjs") {
        Some(format!("{stem}.cts"))
    } else {
        value.strip_suffix(".js").map(|stem| format!("{stem}.ts"))
    }
}

pub(super) fn normalize_module_path(value: &str) -> String {
    let mut parts = Vec::new();
    for part in value.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

pub(super) fn find_statement_semicolon(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut quote = None;
    let mut escaped = false;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut brace_depth = 0usize;
    for (index, byte) in bytes.iter().copied().enumerate() {
        if let Some(current_quote) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == current_quote {
                quote = None;
            }
        } else if byte == b'\'' || byte == b'"' || byte == b'`' {
            quote = Some(byte);
        } else {
            match byte {
                b'(' => paren_depth = paren_depth.saturating_add(1),
                b')' => paren_depth = paren_depth.saturating_sub(1),
                b'[' => bracket_depth = bracket_depth.saturating_add(1),
                b']' => bracket_depth = bracket_depth.saturating_sub(1),
                b'{' => brace_depth = brace_depth.saturating_add(1),
                b'}' => brace_depth = brace_depth.saturating_sub(1),
                b';' if paren_depth == 0 && bracket_depth == 0 && brace_depth == 0 => {
                    return Some(index);
                }
                _ => {}
            }
        }
    }
    None
}

pub(super) fn split_esm_statements(source: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for line in source.lines() {
        let mut remainder = line;
        loop {
            let trimmed = remainder.trim_start();
            let starts_esm = trimmed.starts_with("import ")
                || trimmed.starts_with("export {")
                || trimmed.starts_with("export *")
                || trimmed.starts_with("export const ")
                || trimmed.starts_with("export let ")
                || trimmed.starts_with("export var ")
                || (trimmed.starts_with("export default ")
                    && !trimmed.starts_with("export default function ")
                    && !trimmed.starts_with("export default class "));
            let Some(end) = (if starts_esm {
                find_statement_semicolon(remainder)
            } else {
                None
            }) else {
                lines.push(remainder.to_owned());
                break;
            };
            let split = end + 1;
            lines.push(remainder[..split].to_owned());
            remainder = &remainder[split..];
            if remainder.trim().is_empty() {
                break;
            }
        }
    }
    lines
}

/// Translate the static ESM subset emitted by portable fixtures into the
/// CommonJS wrapper understood by both native adapters. Dependency values use
/// the module-local JS cache by manifest ID, without provider allocation
/// assumptions or per-module FFI calls. Dynamic imports, export-star and
/// unsupported syntax return the stable module-load bridge error.
pub(super) fn transpile_esm_to_commonjs<F>(
    bytes: &[u8],
    module_id: &str,
    mut resolve_dependency: F,
) -> Result<Vec<u8>, BridgeError>
where
    F: FnMut(&str) -> Result<String, BridgeError>,
{
    let source = std::str::from_utf8(bytes).map_err(|error| {
        BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} ESM is not UTF-8: {error}"),
        )
    })?;
    if source.contains("import(") || source.contains("import (") {
        return Err(BridgeError::new(
            BridgeErrorCode::ModuleLoad,
            format!("module {module_id} uses dynamic import, which is unsupported"),
        ));
    }
    let mut output = String::with_capacity(source.len() + 256);
    let mut exports = Vec::new();
    let mut re_exports = Vec::new();
    let mut dependency_aliases: Vec<(String, String)> = Vec::new();
    let mut next_dependency = 0usize;
    let mut pending_statement = String::new();
    let mut process_statement = |statement: &str,
                                 output: &mut String,
                                 re_exports: &mut Vec<(String, String, String)>,
                                 dependency_aliases: &mut Vec<(String, String)>,
                                 next_dependency: &mut usize|
     -> Result<bool, BridgeError> {
        let statement = statement.trim();
        if let Some(import) = parse_esm_import_statement(statement, module_id)? {
            let target = resolve_dependency(&import.specifier)?;
            let alias =
                if let Some((_, alias)) = dependency_aliases.iter().find(|(id, _)| id == &target) {
                    alias.clone()
                } else {
                    let alias = format!("__container_esm_dep_{}", *next_dependency);
                    *next_dependency += 1;
                    dependency_aliases.push((target.clone(), alias.clone()));
                    alias
                };
            if let Some(default) = import.default {
                output.push_str(&format!(
                    "const {default} = {alias} != null && Object.prototype.hasOwnProperty.call({alias}, \"default\") ? {alias}.default : {alias};\n"
                ));
            }
            if let Some(namespace) = import.namespace {
                output.push_str(&format!("const {namespace} = {alias};\n"));
            }
            for (imported, local) in import.named {
                output.push_str(&format!(
                    "const {local} = {alias}[{}];\n",
                    serde_json::to_string(&imported).unwrap_or_else(|_| format!("\"{imported}\""))
                ));
            }
            return Ok(true);
        }
        if let Some(export) = parse_esm_export_from_statement(statement, module_id)? {
            let target = resolve_dependency(&export.specifier)?;
            if !dependency_aliases.iter().any(|(id, _)| id == &target) {
                let alias = format!("__container_esm_dep_{}", *next_dependency);
                *next_dependency += 1;
                dependency_aliases.push((target.clone(), alias));
            }
            for (imported, exported) in export.names {
                re_exports.push((exported, imported, target.clone()));
            }
            return Ok(true);
        }
        Ok(false)
    };
    for line in split_esm_statements(source) {
        let trimmed = line.trim_start();
        let starts_esm = trimmed.starts_with("import")
            || trimmed.starts_with("export {")
            || trimmed.starts_with("export *");
        if !pending_statement.is_empty() {
            pending_statement.push('\n');
            pending_statement.push_str(trimmed);
            let complete_import = matches!(
                parse_esm_import_statement(&pending_statement, module_id),
                Ok(Some(_))
            );
            let complete_re_export = matches!(
                parse_esm_export_from_statement(&pending_statement, module_id),
                Ok(Some(_))
            );
            if pending_statement.contains(';') || complete_import || complete_re_export {
                let handled = process_statement(
                    &pending_statement,
                    &mut output,
                    &mut re_exports,
                    &mut dependency_aliases,
                    &mut next_dependency,
                )?;
                if !handled {
                    output.push_str(&pending_statement);
                    output.push('\n');
                }
                pending_statement.clear();
            }
            continue;
        }
        if starts_esm {
            match process_statement(
                &line,
                &mut output,
                &mut re_exports,
                &mut dependency_aliases,
                &mut next_dependency,
            ) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    if trimmed.starts_with("import ") && !trimmed.contains(" from ") {
                        pending_statement.push_str(&line);
                        continue;
                    }
                    return Err(error);
                }
            }
        }
        if let Some(rest) = trimmed.strip_prefix("export default").map(str::trim_start) {
            if let Some(named) = rest
                .strip_prefix("function ")
                .or_else(|| rest.strip_prefix("class "))
                .and_then(|value| {
                    value
                        .split(|ch: char| ch == '(' || ch == '{' || ch.is_whitespace())
                        .next()
                })
                .filter(|name| !name.is_empty())
            {
                let indent = &line[..line.len() - trimmed.len()];
                output.push_str(indent);
                output.push_str(rest);
                output.push('\n');
                // A default class/function can span several lines. Keep the
                // export assignment outside its declaration so the generated
                // CommonJS source remains syntactically valid.
                exports.push(("default".into(), named.to_owned()));
            } else {
                output.push_str("module.exports.default = ");
                output.push_str(rest);
                output.push('\n');
            }
            continue;
        }
        let mut declaration = trimmed;
        let mut exported_name = None;
        for keyword in ["export const ", "export let ", "export var "] {
            if let Some(rest) = trimmed.strip_prefix(keyword) {
                declaration = &trimmed["export ".len()..];
                exported_name = rest
                    .split(|ch: char| ch == '=' || ch.is_whitespace())
                    .next()
                    .filter(|name| !name.is_empty());
                break;
            }
        }
        if exported_name.is_none() {
            for keyword in ["export function ", "export class "] {
                if let Some(rest) = trimmed.strip_prefix(keyword) {
                    declaration = &trimmed["export ".len()..];
                    exported_name = rest
                        .split(|ch: char| ch == '(' || ch == '{' || ch.is_whitespace())
                        .next()
                        .filter(|name| !name.is_empty());
                    break;
                }
            }
        }
        if let Some(rest) = trimmed.strip_prefix("export {") {
            if trimmed.contains(" from ") {
                return Err(BridgeError::new(
                    BridgeErrorCode::ModuleLoad,
                    format!("module {module_id} has malformed ESM re-export"),
                ));
            }
            let names = rest.split('}').next().unwrap_or_default();
            for item in names.split(',') {
                let mut parts = item.split(" as ").map(str::trim);
                let local = parts.next().filter(|name| !name.is_empty());
                let alias = parts.next().or(local);
                if let (Some(local), Some(alias)) = (local, alias) {
                    exports.push((alias.to_owned(), local.to_owned()));
                }
            }
            continue;
        }
        let indent = &line[..line.len() - trimmed.len()];
        output.push_str(indent);
        output.push_str(declaration);
        output.push('\n');
        if let Some(name) = exported_name {
            exports.push((name.to_owned(), name.to_owned()));
        }
    }
    if !pending_statement.trim().is_empty() {
        let handled = process_statement(
            &pending_statement,
            &mut output,
            &mut re_exports,
            &mut dependency_aliases,
            &mut next_dependency,
        )?;
        if !handled {
            return Err(BridgeError::new(
                BridgeErrorCode::ModuleLoad,
                format!("module {module_id} has an incomplete ESM declaration"),
            ));
        }
    }
    let mut dependency_prefix = String::new();
    for (target, alias) in dependency_aliases {
        dependency_prefix.push_str(&format!(
            "const {alias} = require({});\n",
            serde_json::to_string(&target).expect("string serialization cannot fail")
        ));
    }
    output = format!("{dependency_prefix}{output}");
    for (exported, imported, target) in re_exports {
        output.push_str("module.exports[");
        output.push_str(
            &serde_json::to_string(&exported).unwrap_or_else(|_| format!("\"{exported}\"")),
        );
        output.push_str("] = require(");
        output.push_str(&serde_json::to_string(&target).expect("string serialization cannot fail"));
        output.push_str(")[");
        output.push_str(
            &serde_json::to_string(&imported).unwrap_or_else(|_| format!("\"{imported}\"")),
        );
        output.push_str("];\n");
    }
    for (exported, local) in exports {
        output.push_str("module.exports[");
        output.push_str(
            &serde_json::to_string(&exported).unwrap_or_else(|_| format!("\"{exported}\"")),
        );
        output.push_str("] = ");
        output.push_str(&local);
        output.push_str(";\n");
    }
    Ok(output.into_bytes())
}

pub(super) fn parse_page_id(value: Option<&Value>) -> Result<PageId, BridgeError> {
    let value = value.ok_or_else(|| BridgeError::invalid("pageId is required"))?;
    let number = value
        .as_u64()
        .ok_or_else(|| BridgeError::invalid("pageId must be an unsigned integer"))?;
    Ok(PageId(number))
}

// Direct bridge navigation must reject malformed input before hiding or
// retiring any live receiver. Core stack validation alone runs too late.
pub(super) fn validate_page_input(
    path: &str,
    payload: &Map<String, Value>,
) -> Result<(), BridgeError> {
    if path.trim().is_empty() {
        return Err(BridgeError::invalid("page path cannot be empty"));
    }
    if payload.get("data").is_some_and(|data| !data.is_object()) {
        return Err(BridgeError::invalid("page initial data must be an object"));
    }
    if payload.get("query").is_some_and(|query| !query.is_object()) {
        return Err(BridgeError::invalid("query must be an object"));
    }
    Ok(())
}

pub(super) fn set_query(
    runtime: &mut ContainerRuntime,
    page_id: PageId,
    value: Option<&Value>,
) -> Result<(), BridgeError> {
    let Some(value) = value else { return Ok(()) };
    let object = value
        .as_object()
        .ok_or_else(|| BridgeError::invalid("query must be an object"))?;
    let page = runtime
        .pages_mut()
        .get_mut(page_id)
        .ok_or_else(|| BridgeError::invalid("page not found after navigation"))?;
    page.query = object
        .iter()
        .map(|(key, value)| {
            (
                key.clone(),
                value
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| value.to_string()),
            )
        })
        .collect();
    Ok(())
}

#[cfg(test)]
mod script_resolution_tests {
    use super::resolve_manifest_module_id;
    use container_ir::{ContainerManifestV1, Module, ModuleFormat, ModuleScope};

    fn module(id: &str) -> Module {
        Module {
            id: id.into(),
            sha256: "abc".into(),
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::Page,
            dependencies: vec![],
        }
    }

    #[test]
    fn javascript_specifiers_resolve_esm_cjs_and_typescript_siblings() {
        let manifest = ContainerManifestV1 {
            modules: vec![
                module("module:utils/label.ts"),
                module("module:utils/format.mjs"),
                module("module:utils/count.cjs"),
                module("module:utils/kept.js"),
                module("module:utils/kept.ts"),
            ],
            ..Default::default()
        };
        assert_eq!(
            resolve_manifest_module_id("module:app.ts", "./utils/label", &manifest).unwrap(),
            "module:utils/label.ts"
        );
        assert_eq!(
            resolve_manifest_module_id("module:app.ts", "./utils/label.js", &manifest).unwrap(),
            "module:utils/label.ts"
        );
        assert_eq!(
            resolve_manifest_module_id("module:app.ts", "./utils/format", &manifest).unwrap(),
            "module:utils/format.mjs"
        );
        assert_eq!(
            resolve_manifest_module_id("module:app.ts", "./utils/count", &manifest).unwrap(),
            "module:utils/count.cjs"
        );
        assert_eq!(
            resolve_manifest_module_id("module:app.ts", "./utils/kept", &manifest).unwrap(),
            "module:utils/kept.js"
        );
    }
}

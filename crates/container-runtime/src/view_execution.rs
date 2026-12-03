//! Session-owned, thread-affine View execution. The AppService engine is never
//! borrowed here: native providers own a separate runtime/isolate and heap.

use container_bridge::{BridgeError, BridgeErrorCode};
use container_core::{
    validate_view_render_provenance, EngineKind, ViewCompiledExpression, ViewCompiledSource,
    ViewDocumentHandle, ViewDocumentProgram, ViewEngine, ViewEngineError, ViewEngineErrorCode,
    ViewEngineTimings, ViewExecutionBudget, ViewModuleSource, ViewRenderDocument, ViewRenderTask,
};
use container_ir::{validate_wxml, ContainerManifestV1, WxmlAst, WxmlLexicalOrigin};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
use std::time::Instant;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use web_time::Instant;

/// A finite per-batch limit for the isolated View realm. AppService host-turn
/// and bridge deadlines may shorten this allowance, never extend it.
fn validate_attribute_sources(
    ast: &WxmlAst,
    sources: &[container_ir::WxmlAttributeSource],
) -> Result<(), ViewEngineError> {
    fn sites(nodes: &[container_ir::WxmlNode], output: &mut BTreeSet<(String, String)>) {
        for node in nodes {
            if let container_ir::WxmlNode::Element {
                source_site: Some(site),
                bound_values,
                children,
                ..
            } = node
            {
                for name in bound_values.keys() {
                    output.insert((site.clone(), name.clone()));
                }
                sites(children, output);
            }
        }
    }
    if sources.len() > 100_000 {
        return Err(invalid_view_receipt(
            "View attribute provenance budget exceeded",
        ));
    }
    let mut allowed = BTreeSet::new();
    sites(&ast.nodes, &mut allowed);
    let mut seen = BTreeSet::new();
    for source in sources {
        if !allowed.contains(&(source.source_site.clone(), source.attribute.clone()))
            || !seen.insert((source.source_site.clone(), source.attribute.clone()))
            || source.paths.len() > 4096
            || source.paths.iter().any(|path| path.len() > 256)
            || source
                .direct_path
                .as_ref()
                .is_some_and(|path| !source.paths.contains(path))
        {
            return Err(invalid_view_receipt(
                "invalid View attribute provenance receipt",
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewExecutionPolicy {
    pub batch_timeout_ms: u64,
}

include!("view_execution_modules/default_implementation_default.rs");
include!("view_execution_modules/view_execution_implementation_begin_measured_operation.rs");
include!("view_execution_modules/drop_implementation_drop.rs");

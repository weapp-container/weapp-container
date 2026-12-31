//! Lower an already evaluated declaration tree into native layout inputs.
//! No source templates, page data, expressions or component planner metadata
//! are available here. The runtime projection already flattened WXML blocks.

use crate::{
    apply_render_declarations,
    node_metadata::{project_dataset, project_mark},
};
use container_bridge::BridgeError;
use container_ir::{
    markup::resolve_wxss_style_with_generated, parse_inline_wxss, ViewNode, WxssIr, WxssSelectorNode,
};
use container_render_skia::{Rect, RenderNode};

/// Preserve the existing generated native ids. The occurrence suffix is an
/// opaque identity: keyed scopes/values may contain dots and colons, so never
/// parse or reconstruct it from the flattened physical tree.
fn legacy_id(prefix: &str, occurrence: &str) -> String {
    format!(
        "{prefix}:{}",
        occurrence.strip_prefix("event:").unwrap_or(occurrence)
    )
}

// State defaults precede author sheets, so explicit disabled styles and
// inline declarations can override them without changing event semantics.
static DISABLED_BUTTON: std::sync::LazyLock<WxssIr> = std::sync::LazyLock::new(|| {
    container_ir::parse_wxss(
        concat!(
            "button[disabled],button[disabled]:not([type]),button[disabled][type=default]",
            "{color:rgba(0,0,0,0.3);background:#f7f7f7}"
        ),
    )
    .expect("native button defaults")
});

pub(super) fn materialize_nodes(
    nodes: &[ViewNode],
    styles: &WxssIr,
    viewport: Rect,
    ancestors: &[WxssSelectorNode],
    controls: &crate::text_controls::TextControls,
    sites: &crate::text_controls::InputSites,
    page: Option<u64>,
) -> Result<Vec<RenderNode>, BridgeError> {
    let sibling_count = nodes
        .iter()
        .filter(|node| matches!(node, ViewNode::Element { .. }))
        .count();
    let mut element_index = 0;
    let mut output = Vec::with_capacity(nodes.len());
    for node in nodes {
        let render = match node {
            ViewNode::Text {
                occurrence_id,
                value,
                ownership,
            } => {
                let mut render = RenderNode::new(legacy_id("text", occurrence_id), empty_bounds())
                    .with_text(value.clone());
                // Anonymous paint text is never a public event target.
                render.hit_testable = false;
                render.event_identity = Some(occurrence_id.clone());
                render.event_owner_scope_id = ownership.event_owner.clone();
                render
            }
            ViewNode::Element {
                occurrence_id,
                tag,
                attrs,
                typed_attrs,
                key,
                ownership,
                children,
                ..
            } => {
                element_index += 1;
                let id = attrs
                    .get("id")
                    .filter(|id| !id.is_empty())
                    .cloned()
                    .unwrap_or_else(|| legacy_id("node", occurrence_id));
                let classes: Vec<String> = attrs
                    .get("class")
                    .map(|value| value.split_whitespace().map(str::to_owned).collect())
                    .unwrap_or_default();
                let selector = WxssSelectorNode {
                    tag: Some(tag.clone()),
                    id: attrs.get("id").cloned(),
                    classes: classes.clone(),
                    child_index: Some(element_index),
                    sibling_count: Some(sibling_count),
                };
                let inline = attrs
                    .get("style")
                    .map(|style| parse_inline_wxss(style))
                    .unwrap_or_default();
                let defaults = if tag == "button" && attrs.contains_key("disabled") {
                    DISABLED_BUTTON.rules.as_slice()
                } else {
                    &[]
                };
                let [declarations, before, after] = resolve_wxss_style_with_generated(
                    styles, &selector, ancestors, &inline, Some(attrs), defaults,
                );
                let mut render = RenderNode::new(id, empty_bounds());
                render.key = key.clone();
                render.event_identity = Some(occurrence_id.clone());
                render.event_owner_scope_id = ownership.event_owner.clone();
                render.component_scope_id = ownership.component_scope.clone();
                render.tag = Some(tag.clone());
                render.classes = classes;
                render.dataset = project_dataset(attrs, typed_attrs);
                render.mark = project_mark(attrs, typed_attrs);
                render.attributes = attrs.clone();
                apply_render_declarations(&mut render, declarations, viewport);
                controls.project(page, sites, &mut render);
                let mut child_ancestors = ancestors.to_vec();
                child_ancestors.push(selector);
                render.children = materialize_nodes(
                    children, styles, viewport, &child_ancestors, controls, sites, page,
                )?;
                if let Some(node) = generated_box(occurrence_id, "before", before, viewport) {
                    render.children.insert(0, node);
                }
                if let Some(node) = generated_box(occurrence_id, "after", after, viewport) {
                    render.children.push(node);
                }
                render
            }
        };
        output.push(render);
    }
    Ok(output)
}

// A generated box participates in paint and layout only. It has no WXML
// selector, component, listener, or capture identity of its own.
fn generated_box(
    occurrence: &str,
    side: &str,
    mut declarations: std::collections::BTreeMap<String, container_ir::WxssDeclaration>,
    viewport: Rect,
) -> Option<RenderNode> {
    let content = declarations.get("content")?.value.trim();
    let quote = content.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let text = content.strip_prefix(quote)?.strip_suffix(quote)?;
    if text.contains([quote, '\\', '\n', '\r']) {
        return None;
    }
    let mut node = RenderNode::new(legacy_id(side, occurrence), empty_bounds());
    if !text.is_empty() {
        node.text = Some(text.to_owned());
    }
    node.hit_testable = false;
    // A flex item's outer display is blockified. Keep explicit none out of
    // the line altogether, including its margins.
    match declarations.get("display").map(|display| display.value.as_str()) {
        Some("none") => return None,
        Some("inline" | "inline-block") => {
            declarations.remove("display");
        }
        _ => {}
    }
    apply_render_declarations(&mut node, declarations, viewport);
    Some(node)
}
fn empty_bounds() -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{components::RenderOwnership, view_document, wxml_nodes_to_render_with_context};
    use container_ir::{parse_wxml, parse_wxss, ContainerManifestV1, WxmlNode};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn disabled_action_uses_native_colors_until_an_equally_specific_rule_or_inline_override() {
        let ast = parse_wxml(r#"<view class="bar"><button class="accent" disabled="true"/><button class="accent" disabled="false"/><button class="accent" disabled="true" style="color:green"/><button class="accent" type="default" disabled="true"/></view>"#).unwrap();
        let document = view_document::project_view_document(view_document::ViewDocumentInput {
            ast: &ast,
            ownership: &BTreeMap::new(),
            manifest: &ContainerManifestV1::default(),
            blobs: &BTreeMap::new(),
            style_roots: &[],
            session_id: "disabled-controls",
            page_id: 1,
            revision: 1,
            route_path: "pages/index/index",
        })
        .unwrap();
        let resolve = |extra: &str| {
            let mut styles = parse_wxss(".bar .accent{color:white;background:purple}").unwrap();
            styles.rules.extend(parse_wxss(extra).unwrap().rules);
            let mut nodes = materialize_nodes(
                &document.nodes,
                &styles,
                empty_bounds(),
                &[],
                &Default::default(),
                &Default::default(),
                None,
            )
            .unwrap();
            nodes.remove(0).children
        };
        let buttons = resolve("");
        assert_eq!(buttons[0].computed_style["background-color"], "#f7f7f7");
        assert_eq!(buttons[1].computed_style["background-color"], "purple");
        assert_eq!(buttons[2].computed_style["color"], "green");
        assert_eq!(buttons[3].computed_style["background-color"], "#f7f7f7");
        let overridden = resolve(".bar > button[disabled]{background:gray}");
        assert_eq!(overridden[0].computed_style["background-color"], "gray");
        assert_eq!(overridden[1].computed_style["background-color"], "purple");
    }
    #[test]
    fn generated_label_boxes_use_local_flow_without_becoming_controls() {
        let ast =
            parse_wxml(r#"<view><button id="toggle">speed</button><text>plain</text></view>"#).unwrap();
        let styles = parse_wxss(r#"
            button{height:44px;width:150px}
            button:before, button::after, text::before{content:'';display:inline-block;width:10px;height:10px;background:red}
            button::before{margin-right:4px}
            text::before{content:none}
            text:nth-child(2){color:blue}
        "#).unwrap();
        let document = view_document::project_view_document(view_document::ViewDocumentInput {
            ast: &ast,
            ownership: &BTreeMap::new(),
            manifest: &ContainerManifestV1::default(),
            blobs: &BTreeMap::new(),
            style_roots: &[],
            session_id: "generated-labels",
            page_id: 1,
            revision: 1,
            route_path: "pages/labels/index",
        })
        .unwrap();
        let viewport = Rect {
            width: 200.0,
            height: 100.0,
            ..empty_bounds()
        };
        let mut root = materialize_nodes(
            &document.nodes,
            &styles,
            viewport,
            &[],
            &Default::default(),
            &Default::default(),
            None,
        )
        .unwrap()
        .remove(0);
        crate::style_text::resolve_tree(&mut root, viewport).unwrap();
        crate::style_flex::resolve_tree(&mut root, viewport).unwrap();
        container_render_skia::layout_tree(&mut root, viewport);
        let button = &root.children[0];
        let [before, label, after] = button.children.as_slice() else {
            panic!("missing label decoration")
        };
        assert_eq!(before.bounds.width, 10.0);
        assert!(before.bounds.x + 13.9 <= label.bounds.x && label.bounds.x < after.bounds.x);
        assert_eq!(
            root.hit_test(before.bounds.x + 5.0, before.bounds.y + 5.0)
                .unwrap()
                .id,
            "toggle"
        );
        assert_eq!(root.children[1].children.len(), 1);
        assert_eq!(root.children[1].computed_style["color"], "blue");
    }

    #[test]
    fn flattened_document_preserves_keyed_ids_text_siblings_and_typed_metadata() {
        let mut ast = parse_wxml(
            r#"<!--before--><block><view id="a"/><!--gap--><text data-number="legacy" mark-active="legacy">label</text></block><view id="b"/>"#,
        )
        .unwrap();
        let WxmlNode::Element {
            key,
            key_scope,
            children,
            ..
        } = &mut ast.nodes[1]
        else {
            panic!("keyed block fixture");
        };
        *key = Some("dot.:value".into());
        *key_scope = Some("source.with:punctuation".into());
        let WxmlNode::Element { bound_values, .. } = &mut children[2] else {
            panic!("text element fixture");
        };
        bound_values.insert("data-number".into(), json!(7));
        bound_values.insert("mark-active".into(), json!(false));
        let block = crate::keyed_wxml_path_segment(Some("source.with:punctuation"), "dot.:value");
        let mut ownership = BTreeMap::new();
        for path in [
            "0".into(),
            block.clone(),
            format!("{block}.0"),
            format!("{block}.1"),
            format!("{block}.2"),
            format!("{block}.2.0"),
            "2".into(),
        ] {
            ownership.insert(
                path,
                RenderOwnership {
                    template: "pages/home/index.wxml".into(),
                    ..Default::default()
                },
            );
        }
        let manifest = ContainerManifestV1::default();
        let document = view_document::project_view_document(view_document::ViewDocumentInput {
            ast: &ast,
            ownership: &ownership,
            manifest: &manifest,
            blobs: &BTreeMap::new(),
            style_roots: &[],
            session_id: "document-lowering",
            page_id: 1,
            revision: 1,
            route_path: "pages/home/index",
        })
        .unwrap();
        let styles = parse_wxss(
            "view:first-child{width:11px} text:nth-child(2){width:22px} view:last-child{width:33px}",
        )
        .unwrap();
        let viewport = Rect {
            width: 120.0,
            height: 80.0,
            ..empty_bounds()
        };
        // The legacy AST adapter is test-only. This compares observable
        // lowering without making it a second production materialization path.
        let legacy = wxml_nodes_to_render_with_context(
            &ast.nodes,
            &styles,
            viewport,
            "",
            &[],
            None,
            &ownership,
        )
        .unwrap();
        let lowered = materialize_nodes(
            &document.nodes, &styles, viewport, &[], &Default::default(), &Default::default(), None,
        ).unwrap();
        assert_eq!(lowered, legacy);
        assert_eq!(lowered.len(), 3);
        assert_eq!(lowered[1].id, format!("node:{block}.2"));
        assert_eq!(lowered[1].dataset["number"], json!(7));
        assert_eq!(lowered[1].mark["active"], json!(false));
        let text = &lowered[1].children[0];
        assert_eq!(text.id, format!("text:{block}.2.0"));
        assert!(!text.hit_testable);
        assert_eq!(lowered[0].style.unwrap().width, Some(11.0));
        assert_eq!(lowered[1].style.unwrap().width, Some(22.0));
        assert_eq!(lowered[2].style.unwrap().width, Some(33.0));
    }
}

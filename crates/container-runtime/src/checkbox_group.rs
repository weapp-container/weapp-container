//! Local checkbox-group selection.
//!
//! A tap on a checkbox, or on a label that contains one, toggles that box and
//! reports the group's currently checked `value`s. The state lives on the
//! session so both the DOM presenter and CanvasKit go through the same event.
//! Disabled boxes do not toggle. Nothing here talks to an external account
//! service or draws a vendor icon.

use super::{RenderNode, Session};
use container_ir::ViewNode;
#[cfg(test)]
use container_ir::ViewOwnership;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CheckboxChange {
    pub group_id: String,
    pub values: Vec<String>,
}

struct ControlNode {
    id: String,
    alias: Option<String>,
    parent: Option<usize>,
    tag: String,
    value: String,
    checked: bool,
    disabled: bool,
    children: Vec<usize>,
}

impl ControlNode {
    fn matches(&self, target: &str) -> bool {
        self.id == target || self.alias.as_deref() == Some(target)
    }
}

fn preview_checkbox_change(
    nodes: &[ControlNode],
    checked: &BTreeMap<String, BTreeSet<String>>,
    target_id: &str,
) -> Option<CheckboxChange> {
    let target = nodes.iter().position(|node| node.matches(target_id))?;
    let checkbox = resolve_checkbox(nodes, target)?;
    if nodes[checkbox].disabled {
        return None;
    }
    let group = ancestor_tag(nodes, checkbox, "checkbox-group")?;
    let group_id = nodes[group].id.clone();
    let boxes = descendant_checkboxes(nodes, group);
    let present: BTreeSet<String> = boxes
        .iter()
        .map(|index| nodes[*index].value.clone())
        .collect();
    let mut selected = if let Some(stored) = checked.get(&group_id) {
        let mut selected = stored.clone();
        selected.retain(|value| present.contains(value));
        selected
    } else {
        boxes
            .iter()
            .filter(|index| nodes[**index].checked)
            .map(|index| nodes[*index].value.clone())
            .collect()
    };
    let value = nodes[checkbox].value.clone();
    if !selected.remove(&value) {
        selected.insert(value);
    }
    let values = boxes
        .into_iter()
        .map(|index| nodes[index].value.clone())
        .filter(|value| selected.contains(value))
        .collect();
    Some(CheckboxChange { group_id, values })
}

fn resolve_checkbox(nodes: &[ControlNode], mut index: usize) -> Option<usize> {
    loop {
        if nodes[index].tag == "checkbox" {
            return Some(index);
        }
        if nodes[index].tag == "label" {
            return first_checkbox_descendant(nodes, index);
        }
        index = nodes[index].parent?;
    }
}

fn ancestor_tag(nodes: &[ControlNode], mut index: usize, tag: &str) -> Option<usize> {
    while let Some(parent) = nodes[index].parent {
        if nodes[parent].tag == tag {
            return Some(parent);
        }
        index = parent;
    }
    None
}

fn first_checkbox_descendant(nodes: &[ControlNode], index: usize) -> Option<usize> {
    let mut stack: Vec<usize> = nodes[index].children.iter().rev().copied().collect();
    while let Some(current) = stack.pop() {
        if nodes[current].tag == "checkbox" {
            return Some(current);
        }
        stack.extend(nodes[current].children.iter().rev().copied());
    }
    None
}

fn descendant_checkboxes(nodes: &[ControlNode], group: usize) -> Vec<usize> {
    let mut found = Vec::new();
    let mut stack: Vec<usize> = nodes[group].children.iter().rev().copied().collect();
    while let Some(current) = stack.pop() {
        if nodes[current].tag == "checkbox-group" {
            continue;
        }
        if nodes[current].tag == "checkbox" {
            found.push(current);
        }
        stack.extend(nodes[current].children.iter().rev().copied());
    }
    found
}

fn flag(typed: &BTreeMap<String, Value>, attrs: &BTreeMap<String, String>, name: &str) -> bool {
    if let Some(value) = typed.get(name) {
        return match value {
            Value::Bool(value) => *value,
            Value::Number(value) => value.as_f64().is_some_and(|number| number != 0.0),
            Value::String(value) => string_flag(Some(value)),
            Value::Null => false,
            _ => true,
        };
    }
    string_flag(attrs.get(name).map(String::as_str))
}

fn string_flag(value: Option<&str>) -> bool {
    matches!(value, Some(value) if !value.is_empty() && value != "false" && value != "0")
}

fn control_value(typed: &BTreeMap<String, Value>, attrs: &BTreeMap<String, String>) -> String {
    if let Some(value) = typed.get("value") {
        return match value {
            Value::String(value) => value.clone(),
            Value::Number(value) => value.to_string(),
            Value::Bool(value) => value.to_string(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
    }
    attrs.get("value").cloned().unwrap_or_default()
}

struct ControlSpec {
    id: String,
    alias: Option<String>,
    tag: String,
    value: String,
    checked: bool,
    disabled: bool,
}

fn push_control(nodes: &mut Vec<ControlNode>, parent: Option<usize>, spec: ControlSpec) -> usize {
    let index = nodes.len();
    nodes.push(ControlNode {
        id: spec.id,
        alias: spec.alias,
        parent,
        tag: spec.tag,
        value: spec.value,
        checked: spec.checked,
        disabled: spec.disabled,
        children: Vec::new(),
    });
    if let Some(parent) = parent {
        nodes[parent].children.push(index);
    }
    index
}

fn checkbox_nodes_from_render(root: &RenderNode) -> Vec<ControlNode> {
    let mut nodes = Vec::new();
    fn walk(node: &RenderNode, parent: Option<usize>, nodes: &mut Vec<ControlNode>) {
        let identity = node
            .event_identity
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| node.id.clone());
        let alias = (node.id != identity).then(|| node.id.clone());
        let index = push_control(
            nodes,
            parent,
            ControlSpec {
                id: identity,
                alias,
                tag: node.tag.clone().unwrap_or_default(),
                value: node.attributes.get("value").cloned().unwrap_or_default(),
                checked: string_flag(node.attributes.get("checked").map(String::as_str)),
                disabled: string_flag(node.attributes.get("disabled").map(String::as_str)),
            },
        );
        for child in &node.children {
            walk(child, Some(index), nodes);
        }
    }
    walk(root, None, &mut nodes);
    nodes
}

pub(crate) fn preview_document_checkbox(
    roots: &[ViewNode],
    checked: &BTreeMap<String, BTreeSet<String>>,
    target_id: &str,
) -> Option<CheckboxChange> {
    preview_checkbox_change(&checkbox_nodes_from_document(roots), checked, target_id)
}

fn checkbox_nodes_from_document(roots: &[ViewNode]) -> Vec<ControlNode> {
    let mut nodes = Vec::new();
    fn walk(node: &ViewNode, parent: Option<usize>, nodes: &mut Vec<ControlNode>) {
        let ViewNode::Element {
            occurrence_id,
            tag,
            attrs,
            typed_attrs,
            children,
            ..
        } = node
        else {
            return;
        };
        let index = push_control(
            nodes,
            parent,
            ControlSpec {
                id: occurrence_id.clone(),
                alias: None,
                tag: tag.clone(),
                value: control_value(typed_attrs, attrs),
                checked: flag(typed_attrs, attrs, "checked"),
                disabled: flag(typed_attrs, attrs, "disabled"),
            },
        );
        for child in children {
            walk(child, Some(index), nodes);
        }
    }
    for root in roots {
        walk(root, None, &mut nodes);
    }
    nodes
}

impl Session {
    pub(super) fn current_page_id(&self) -> u64 {
        self.app_service
            .pages()
            .current()
            .map(|page| page.id.0)
            .unwrap_or(0)
    }

    pub(super) fn checkbox_groups_for_page(
        &self,
        page_id: u64,
    ) -> BTreeMap<String, BTreeSet<String>> {
        self.checkbox_checked
            .iter()
            .filter(|((page, _), _)| *page == page_id)
            .map(|((_, group), values)| (group.clone(), values.clone()))
            .collect()
    }

    pub(super) fn preview_render_checkbox(&self, target: &str) -> Option<CheckboxChange> {
        let frame = self.skia_backend.renderer.last_frame()?;
        let nodes = checkbox_nodes_from_render(&frame.root);
        let state = self.checkbox_groups_for_page(self.current_page_id());
        preview_checkbox_change(&nodes, &state, target)
    }

    pub(super) fn commit_checkbox(&mut self, page_id: u64, change: &CheckboxChange) {
        self.checkbox_checked.insert(
            (page_id, change.group_id.clone()),
            change.values.iter().cloned().collect(),
        );
    }
}

#[cfg(test)]
fn element(
    id: &str,
    tag: &str,
    attrs: &[(&str, &str)],
    typed: &[(&str, Value)],
    children: Vec<ViewNode>,
) -> ViewNode {
    ViewNode::Element {
        occurrence_id: id.into(),
        tag: tag.into(),
        attrs: attrs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
        typed_attrs: typed
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
        key: None,
        ownership: ViewOwnership {
            document_id: "pages/talents.wxml".into(),
            ..ViewOwnership::default()
        },
        events: Vec::new(),
        children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn render(value: Value) -> RenderNode {
        serde_json::from_value(value).expect("render node")
    }

    #[test]
    fn label_tap_toggles_the_first_checkbox_and_keeps_document_order() {
        let root = render(json!({
            "id": "group",
            "tag": "checkbox-group",
            "bounds": {"x": 0.0, "y": 0.0, "width": 100.0, "height": 80.0},
            "opacity": 1.0,
            "children": [
                {
                    "id": "label-a",
                    "tag": "label",
                    "bounds": {"x": 0.0, "y": 0.0, "width": 100.0, "height": 40.0},
                    "opacity": 1.0,
                    "children": [
                        {"id": "icon-a", "tag": "icon", "attributes": {"type": "circle"}, "bounds": {"x": 0.0, "y": 0.0, "width": 20.0, "height": 20.0}, "opacity": 1.0, "children": []},
                        {"id": "box-a", "tag": "checkbox", "attributes": {"value": "0,alpha"}, "bounds": {"x": 20.0, "y": 0.0, "width": 10.0, "height": 10.0}, "opacity": 1.0, "children": []}
                    ]
                },
                {
                    "id": "box-b",
                    "tag": "checkbox",
                    "attributes": {"value": "1,beta", "checked": "true"},
                    "bounds": {"x": 0.0, "y": 40.0, "width": 10.0, "height": 10.0},
                    "opacity": 1.0,
                    "children": []
                }
            ]
        }));
        let nodes = checkbox_nodes_from_render(&root);
        let stored = BTreeMap::new();
        let first = preview_checkbox_change(&nodes, &stored, "icon-a").expect("label toggle");
        assert_eq!(first.group_id, "group");
        assert_eq!(
            first.values,
            vec!["0,alpha".to_owned(), "1,beta".to_owned()]
        );
        let mut stored = BTreeMap::from([(
            first.group_id.clone(),
            first.values.iter().cloned().collect::<BTreeSet<_>>(),
        )]);
        let off = preview_checkbox_change(&nodes, &stored, "box-b").expect("direct toggle");
        assert_eq!(off.values, vec!["0,alpha".to_owned()]);
        stored.insert(off.group_id.clone(), off.values.iter().cloned().collect());
        let disabled = render(json!({
            "id": "group",
            "tag": "checkbox-group",
            "bounds": {"x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0},
            "opacity": 1.0,
            "children": [
                {"id": "box-c", "tag": "checkbox", "attributes": {"value": "2,gamma", "disabled": "true"}, "bounds": {"x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0}, "opacity": 1.0, "children": []}
            ]
        }));
        assert!(
            preview_checkbox_change(&checkbox_nodes_from_render(&disabled), &stored, "box-c")
                .is_none()
        );
    }

    #[test]
    fn typed_disabled_wins_over_the_string_projection() {
        let tree = vec![element(
            "group",
            "checkbox-group",
            &[],
            &[],
            vec![element(
                "box",
                "checkbox",
                &[("value", "0,id"), ("disabled", "false")],
                &[("disabled", Value::Bool(true))],
                vec![],
            )],
        )];
        let nodes = checkbox_nodes_from_document(&tree);
        assert!(preview_checkbox_change(&nodes, &BTreeMap::new(), "box").is_none());
    }
}

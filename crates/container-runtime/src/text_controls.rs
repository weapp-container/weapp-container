//! Uncontrolled WXML text belongs to a committed control, not Page.data.
//! Browser-owned views keep using their DOM controls and versioned input path.
use super::*;

// Map committed native event addresses to evaluator-owned input occurrences.
// Legacy and explicit frames have only the event address.
pub(super) type InputSites = BTreeMap<String, String>;

#[derive(Default)]
pub(super) struct TextControls {
    sites: InputSites,
    pages: BTreeMap<u64, BTreeMap<String, Draft>>,
    focus: Option<(u64, String)>,
}

struct Draft {
    owner: Option<String>,
    key: Option<String>,
    id: Option<String>,
    binding: Option<String>,
    value: String,
    attached: bool,
}

fn enabled(node: &RenderNode) -> bool {
    !flag(node, "disabled") && node.bounds.width > 0.0 && node.bounds.height > 0.0
}

fn flag(node: &RenderNode, name: &str) -> bool {
    node.attributes
        .get(name)
        .is_some_and(|s| !matches!(s.as_str(), "false" | "0"))
}

impl Draft {
    fn matches(&self, node: &RenderNode) -> bool {
        node.tag.as_deref() == Some("input")
            && node.attributes.get("id") == self.id.as_ref()
            && node.key == self.key
            && node.event_owner_scope_id == self.owner
            && node.attributes.get("value") == self.binding.as_ref()
    }
}

fn identity(node: &RenderNode) -> &str {
    node.event_identity.as_deref().unwrap_or(&node.id)
}

// WeChat cursor offsets and maxlength are UTF-16 code units, never byte offsets.
fn limit(node: &RenderNode, value: &str) -> String {
    let max = node
        .attributes
        .get("maxlength")
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(140);
    let mut left = if max < 0 { usize::MAX } else { max as usize };
    value
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .take_while(|c| {
            let Some(next) = left.checked_sub(c.len_utf16()) else {
                return false;
            };
            left = next;
            true
        })
        .collect()
}

fn draft_key<'a>(sites: &'a InputSites, node: &'a RenderNode) -> &'a str {
    let event = identity(node);
    sites.get(event).map_or(event, String::as_str)
}

// Mark from the accepted tree once; searching the whole page separately
// for every edited input is quadratic on long forms.
fn mark_attached(node: &RenderNode, sites: &InputSites, drafts: &mut BTreeMap<String, Draft>) {
    if node.tag.as_deref() == Some("input") {
        if let Some(draft) = drafts.get_mut(draft_key(sites, node)) {
            draft.attached = draft.matches(node);
        }
    }
    for child in &node.children {
        mark_attached(child, sites, drafts);
    }
}

impl TextControls {
    pub(super) fn accept_sites(&mut self, sites: InputSites) {
        // A delayed desktop key must not target a different field that has
        // taken the old event address after a branch change.
        if let Some((_, event)) = &self.focus {
            if self.sites.get(event) != sites.get(event) {
                self.focus = None;
            }
        }
        self.sites = sites;
    }

    fn value<'a>(&'a self, page: Option<u64>, sites: &InputSites, node: &'a RenderNode) -> &'a str {
        page.and_then(|id| self.pages.get(&id))
            .and_then(|fields| fields.get(draft_key(sites, node)))
            .filter(|draft| draft.matches(node))
            .map(|draft| draft.value.as_str())
            .or_else(|| node.attributes.get("value").map(String::as_str))
            .unwrap_or("")
    }

    pub(super) fn project(&self, page: Option<u64>, sites: &InputSites, node: &mut RenderNode) {
        if node.tag.as_deref() != Some("input") {
            return;
        }
        let value = self.value(page, sites, node);
        let empty = value.is_empty();
        let ink = if empty {
            node.attributes
                .get("placeholder")
                .cloned()
                .unwrap_or_default()
        } else if flag(node, "password") {
            "•".repeat(value.chars().count())
        } else {
            value.to_owned()
        };
        if !ink.is_empty() {
            node.text = Some(ink);
        }
        node.computed_style
            .insert("white-space".into(), "pre".into());
        if empty {
            let color = node.attributes.get("placeholder-style").and_then(|style| {
                container_ir::parse_inline_wxss(style)
                    .into_iter()
                    .rev()
                    .find(|attr| {
                        attr.property == "color" && parse_render_color(&attr.value).is_some()
                    })
                    .map(|attr| attr.value)
            });
            node.computed_style
                .insert("color".into(), color.unwrap_or_else(|| "#808080".into()));
        }
    }
}

impl Session {
    pub(super) fn reconcile_text_controls(&mut self, current: Option<u64>) {
        let fields = &mut self.skia_backend.text_controls;
        if fields.pages.is_empty() && fields.focus.is_none() {
            return;
        }
        let frame = self.skia_backend.renderer.last_frame();
        let find = |id: &str| frame.and_then(|f| find_render_node(&f.root, id));
        fields.pages.retain(|&page, drafts| {
            if Some(page) == current {
                if let Some(frame) = frame {
                    mark_attached(&frame.root, &fields.sites, drafts);
                }
                drafts.retain(|_, draft| std::mem::take(&mut draft.attached));
            }
            !drafts.is_empty() && self.app_service.pages().iter().any(|p| p.id.0 == page)
        });
        if let Some((page, id)) = &fields.focus {
            if Some(*page) != current
                || !find(id)
                    .is_some_and(|node| node.tag.as_deref() == Some("input") && enabled(node))
            {
                fields.focus = None;
            }
        }
    }

    /// Translate desktop text only for the focused control. Other keys and
    /// application events continue down the original key/tap path.
    pub(super) fn prepare_text_input(&self, mut value: Value) -> Option<Value> {
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !matches!(kind, "input" | "keydown") {
            return Some(value);
        }
        let Some(frame) = self.skia_backend.renderer.last_frame() else {
            return Some(value);
        };
        let page = self.current_page_id();
        let fields = &self.skia_backend.text_controls;
        if kind == "keydown" {
            let Some((_, target)) = fields.focus.as_ref().filter(|(id, _)| page == *id) else {
                return Some(value);
            };
            let Some(node) = find_render_node(&frame.root, target) else {
                return Some(value);
            };
            if !enabled(node) || node.tag.as_deref() != Some("input") {
                return Some(value);
            }
            let key = value.get("key").and_then(Value::as_str).unwrap_or_default();
            let mut text = fields.value(Some(page), &fields.sites, node).to_owned();
            match key {
                "Backspace" => {
                    text.pop();
                }
                "Enter" => {
                    let path = find_render_path(&frame.root, target)?;
                    return Some(json!({"type":"confirm","target":target,"pageId":page,
                        "path":path.iter().map(|n|identity(n)).collect::<Vec<_>>(),
                        "detail":{"value":text},"bubbles":false}));
                }
                _ => {
                    let Some(typed) = value.get("text").and_then(Value::as_str) else {
                        return Some(value);
                    };
                    if typed.is_empty()
                        || typed.chars().any(char::is_control)
                        || ["meta", "ctrl"]
                            .iter()
                            .any(|key| value["modifiers"][*key] == true)
                    {
                        return Some(value);
                    }
                    text.push_str(typed);
                }
            }
            value = json!({"type":"input","target":target,"pageId":page,
                "detail":{"value":text},"bubbles":false});
        }
        let Some(node) = value
            .get("target")
            .and_then(Value::as_str)
            .and_then(|id| find_render_node(&frame.root, id))
            .filter(|n| n.tag.as_deref() == Some("input"))
        else {
            return Some(value);
        };
        if !enabled(node)
            || value
                .get("pageId")
                .is_some_and(|id| id.as_u64() != Some(page))
        {
            return None;
        }
        let source = value.get("detail")?.get("value")?.as_str()?;
        let text = limit(node, source);
        let mut cursor = 0;
        let end = value["detail"]["cursor"].as_u64().unwrap_or(u64::MAX);
        for c in text.chars() {
            let next = cursor + c.len_utf16() as u64;
            if next > end {
                break;
            }
            cursor = next;
        }
        let path = find_render_path(&frame.root, identity(node))?;
        let object = value.as_object_mut()?;
        pin_event_receiver(
            object,
            self.app_service.pages().current().map(|page| page.id),
        );
        object.insert("target".into(), Value::String(identity(node).to_owned()));
        object.insert(
            "path".into(),
            Value::Array(
                path.iter()
                    .map(|n| Value::String(identity(n).to_owned()))
                    .collect(),
            ),
        );
        value["detail"]["value"] = Value::String(text);
        value["detail"]["cursor"] = Value::from(cursor);
        Some(value)
    }
    pub(super) fn accept_text_input(&mut self, page: u64, event: &EventInput) {
        if !matches!(
            event.event_type.as_str(),
            "tap" | "focus" | "input" | "blur" | "confirm"
        ) || page != self.current_page_id()
        {
            return;
        }
        let Some(frame) = self.skia_backend.renderer.last_frame() else {
            return;
        };
        let fields = &mut self.skia_backend.text_controls;
        let Some(node) = find_render_node(&frame.root, &event.target)
            .filter(|n| n.tag.as_deref() == Some("input") && enabled(n))
        else {
            if event.event_type == "tap" {
                fields.focus = None;
            }
            return;
        };
        let id = identity(node);
        if matches!(event.event_type.as_str(), "blur" | "confirm") {
            if fields.focus.as_ref().is_some_and(|(_, owner)| owner == id) {
                fields.focus = None;
            }
            return;
        }
        fields.focus = Some((page, id.to_owned()));
        if event.event_type != "input" {
            return;
        }
        if let Some(text) = event.detail.get("value").and_then(Value::as_str) {
            if text != fields.value(Some(page), &fields.sites, node) {
                fields.pages.entry(page).or_default().insert(
                    draft_key(&fields.sites, node).to_owned(),
                    Draft {
                        owner: node.event_owner_scope_id.clone(),
                        key: node.key.clone(),
                        id: node.attributes.get("id").cloned(),
                        binding: node.attributes.get("value").cloned(),
                        value: text.to_owned(),
                        attached: false,
                    },
                );
                self.view.invalidate_template();
            }
        }
    }
}

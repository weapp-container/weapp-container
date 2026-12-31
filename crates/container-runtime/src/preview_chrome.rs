//! Runtime-owned preview chrome belongs to concrete page instances, not routes.
use crate::{BridgeError, BridgeErrorCode, CapabilitySupport, PageId, Session};
use container_core::LifecycleState;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

const SHOW_LOADING: &str = "wx.showNavigationBarLoading";
const HIDE_LOADING: &str = "wx.hideNavigationBarLoading";
const SET_BACKGROUND: &str = "wx.setBackgroundColor";
const SET_TEXT_STYLE: &str = "wx.setBackgroundTextStyle";
const START_REFRESH: &str = "wx.startPullDownRefresh";
const STOP_REFRESH: &str = "wx.stopPullDownRefresh";

pub(crate) const APIS: [&str; 6] = [
    SHOW_LOADING,
    HIDE_LOADING,
    SET_BACKGROUND,
    SET_TEXT_STYLE,
    START_REFRESH,
    STOP_REFRESH,
];

#[derive(Default)]
pub(crate) struct PreviewChrome {
    pages: BTreeMap<PageId, PageAppearance>,
}

#[derive(Default)]
struct PageAppearance {
    navigation_bar_loading: bool,
    pull_down_refreshing: bool,
    background_color: Option<String>,
    background_color_top: Option<String>,
    background_color_bottom: Option<String>,
    light_text: bool,
}

impl PreviewChrome {
    pub(super) fn hide_page(&mut self, id: PageId) {
        // A covered page or cached tab retains its colors, not a previous
        // activation's progress indicators or refresh-in-progress guard.
        if let Some(page) = self.pages.get_mut(&id) {
            page.navigation_bar_loading = false;
            page.pull_down_refreshing = false;
        }
    }

    pub(super) fn release_page(&mut self, id: PageId) {
        self.pages.remove(&id);
    }
}

fn color<'a>(options: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, BridgeError> {
    let Some(value) = options.get(key) else {
        return Ok(None);
    };
    let color = value
        .as_str()
        .filter(|value| {
            value.strip_prefix('#').is_some_and(|digits| {
                matches!(digits.len(), 3 | 6) && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        })
        .ok_or_else(|| BridgeError::invalid(format!("{key} must be #RGB or #RRGGBB")))?;
    Ok(Some(color))
}

impl Session {
    pub(super) fn preview_chrome_result(
        &mut self,
        name: &str,
        options: &Map<String, Value>,
    ) -> Result<Value, BridgeError> {
        if self.effective_capability(name) == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                format!("{name} is unsupported on this session"),
            ));
        }
        if matches!(
            self.app_service.lifecycle().state(),
            LifecycleState::Background | LifecycleState::Destroyed
        ) {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "preview page is not active",
            ));
        }
        let id = self
            .app_service
            .pages()
            .current()
            .ok_or_else(|| BridgeError::invalid("preview chrome requires a current page"))?
            .id;
        // Navigation effects can run earlier in this very same guest batch.
        // Never redirect an already queued operation to the new current page.
        if let Some(target) = options.get("pageId") {
            let target = crate::host_wire_u64::deserialize(target)
                .map_err(|error| BridgeError::invalid(format!("invalid pageId: {error}")))?;
            if target != id.0 {
                return Err(BridgeError::new(
                    BridgeErrorCode::Cancelled,
                    "preview page is no longer current",
                ));
            }
        }

        let pages = &mut self.preview_chrome.pages;
        match name {
            SHOW_LOADING => pages.entry(id).or_default().navigation_bar_loading = true,
            HIDE_LOADING => {
                if let Some(page) = pages.get_mut(&id) {
                    page.navigation_bar_loading = false;
                }
            }
            SET_BACKGROUND => {
                // Validate the entire patch before applying any of its fields.
                let base = color(options, "backgroundColor")?;
                let top = color(options, "backgroundColorTop")?;
                let bottom = color(options, "backgroundColorBottom")?;
                if base.is_none() && top.is_none() && bottom.is_none() {
                    return Err(BridgeError::invalid(
                        "at least one background color is required",
                    ));
                }
                let page = pages.entry(id).or_default();
                if let Some(value) = base {
                    page.background_color = Some(value.to_owned());
                }
                if let Some(value) = top {
                    page.background_color_top = Some(value.to_owned());
                }
                if let Some(value) = bottom {
                    page.background_color_bottom = Some(value.to_owned());
                }
            }
            SET_TEXT_STYLE => {
                let light = match options.get("textStyle").and_then(Value::as_str) {
                    Some("light") => true,
                    Some("dark") => false,
                    _ => return Err(BridgeError::invalid("textStyle must be light or dark")),
                };
                pages.entry(id).or_default().light_text = light;
            }
            START_REFRESH => {
                // The normal engine drain applies effects from the hook (including
                // stopPullDownRefresh) after this call returns. Do not recursively
                // drain or fire the hook again while a refresh is already active.
                if !pages.get(&id).is_some_and(|page| page.pull_down_refreshing) {
                    self.invoke_page_hook_for_id(id, "onPullDownRefresh", Vec::new())?;
                    self.preview_chrome
                        .pages
                        .entry(id)
                        .or_default()
                        .pull_down_refreshing = true;
                }
            }
            STOP_REFRESH => {
                if let Some(page) = pages.get_mut(&id) {
                    page.pull_down_refreshing = false;
                }
            }
            _ => return Err(BridgeError::invalid("unknown preview chrome operation")),
        }
        Ok(json!({"errMsg":format!("{}:ok", name.trim_start_matches("wx."))}))
    }

    /// The web preview applies this observation only to the matching session
    /// and visible page. It is independent of the native title and tab bar.
    pub fn preview_chrome_snapshot(&self) -> Value {
        let Some(page) = self.app_service.pages().current() else {
            return Value::Null;
        };
        if self.app_service.lifecycle().state() == LifecycleState::Destroyed {
            return Value::Null;
        }
        let empty = PageAppearance::default();
        let state = self.preview_chrome.pages.get(&page.id).unwrap_or(&empty);
        json!({
            "sessionId": self.config.session_id,
            "pageId": page.id.0.to_string(),
            "navigationBarLoading": state.navigation_bar_loading,
            "pullDownRefreshing": state.pull_down_refreshing,
            "backgroundColor": state.background_color,
            "backgroundColorTop": state.background_color_top,
            "backgroundColorBottom": state.background_color_bottom,
            "backgroundTextStyle": if state.light_text { "light" } else { "dark" },
        })
    }
}

#[cfg(all(test, not(feature = "restricted-showcase")))]
#[path = "preview_chrome_tests.rs"]
mod tests;

//! Session-owned dynamic system tab chrome. No host/user object owns this state.
use crate::chrome::{PageChrome, TabBarChrome};
use crate::{BridgeError, BridgeErrorCode, CapabilitySupport, Session};
use serde_json::{json, Map, Value};
use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

pub(crate) const APIS: [&str; 5] = [
    "wx.setTabBarBadge",
    "wx.removeTabBarBadge",
    "wx.showTabBarRedDot",
    "wx.hideTabBarRedDot",
    "wx.setTabBarStyle",
];
// Existing system presenters opt in to APIS only. Visibility and image
// replacement require a presenter that explicitly accepts those effects.
pub(crate) const ITEM_APIS: [&str; 3] = ["wx.showTabBar", "wx.hideTabBar", "wx.setTabBarItem"];
pub(crate) fn is_api(name: &str) -> bool {
    APIS.contains(&name) || ITEM_APIS.contains(&name)
}

#[derive(Clone, Default)]
pub(crate) struct TabBarState {
    hidden: bool,
    animation: bool,
    items: BTreeMap<usize, ItemPatch>,
    indicators: BTreeMap<usize, Indicator>,
    // At most two images per validated tab, regardless of replacement count.
    icons: RefCell<BTreeMap<(usize, bool), CachedIcon>>,
    color: Option<String>,
    selected_color: Option<String>,
    background_color: Option<String>,
    border_style: Option<String>,
}
#[derive(Clone, Default)]
struct ItemPatch {
    text: Option<String>,
    icon_path: Option<String>,
    selected_icon_path: Option<String>,
}
#[derive(Clone)]
struct CachedIcon {
    digest: String,
    url: Arc<str>,
}
#[derive(Clone)]
enum Indicator {
    Badge(String),
    Dot,
}

impl TabBarState {
    pub(crate) fn project(&self, chrome: &mut TabBarChrome) {
        // Showing a bar restores its natural visibility; a non-tab page must
        // never gain a system bar merely because the guest requested show.
        chrome.visible &= !self.hidden;
        chrome.animation = self.animation && chrome.selected_index.is_some();
        for (index, patch) in &self.items {
            if let Some(item) = chrome.list.get_mut(*index) {
                if let Some(text) = &patch.text {
                    item.text.clone_from(text);
                }
                if let Some(path) = &patch.icon_path {
                    item.icon_path = (!path.is_empty()).then(|| path.clone());
                }
                if let Some(path) = &patch.selected_icon_path {
                    item.selected_icon_path = (!path.is_empty()).then(|| path.clone());
                }
            }
        }
        if let Some(value) = &self.color {
            chrome.color.clone_from(value);
        }
        if let Some(value) = &self.selected_color {
            chrome.selected_color.clone_from(value);
        }
        if let Some(value) = &self.background_color {
            chrome.background_color.clone_from(value);
        }
        if let Some(value) = &self.border_style {
            chrome.border_style.clone_from(value);
        }
        for (index, indicator) in &self.indicators {
            if let Some(item) = chrome.list.get_mut(*index) {
                match indicator {
                    Indicator::Badge(text) => item.badge_text = Some(text.clone()),
                    Indicator::Dot => item.red_dot = true,
                }
            }
        }
    }
    fn apply_style(&mut self, payload: &Map<String, Value>) -> Result<(), BridgeError> {
        // Validate the complete transaction before changing any live field.
        let color = optional_color(payload, "color")?;
        let selected_color = optional_color(payload, "selectedColor")?;
        let background_color = optional_color(payload, "backgroundColor")?;
        let border_style = match payload.get("borderStyle") {
            None => None,
            Some(Value::String(value)) if value == "black" || value == "white" => {
                Some(value.clone())
            }
            _ => return Err(BridgeError::invalid("borderStyle must be black or white")),
        };
        if let Some(value) = color {
            self.color = Some(value);
        }
        if let Some(value) = selected_color {
            self.selected_color = Some(value);
        }
        if let Some(value) = background_color {
            self.background_color = Some(value);
        }
        if let Some(value) = border_style {
            self.border_style = Some(value);
        }
        Ok(())
    }
    fn apply_indicator(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        index: usize,
    ) -> Result<(), BridgeError> {
        match name {
            "wx.setTabBarBadge" => {
                let text = payload
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| BridgeError::invalid("text must be a string"))?;
                if text.contains('\0') {
                    return Err(BridgeError::new(
                        BridgeErrorCode::UnsupportedCapability,
                        "NUL tab badge text is unsupported",
                    ));
                }
                // Candidate policy follows JavaScript string length (UTF-16).
                // The pinned contract says >4 characters display literal ...;
                // exact Unicode/indicator interaction still needs a runtime oracle.
                let display = if text.encode_utf16().nth(4).is_some() {
                    "..."
                } else {
                    text
                };
                self.indicators
                    .insert(index, Indicator::Badge(display.to_owned()));
            }
            "wx.showTabBarRedDot" => {
                self.indicators.insert(index, Indicator::Dot);
            }
            "wx.removeTabBarBadge" => {
                if matches!(self.indicators.get(&index), Some(Indicator::Badge(_))) {
                    self.indicators.remove(&index);
                }
            }
            "wx.hideTabBarRedDot" => {
                if matches!(self.indicators.get(&index), Some(Indicator::Dot)) {
                    self.indicators.remove(&index);
                }
            }
            _ => {
                return Err(BridgeError::new(
                    BridgeErrorCode::UnsupportedCapability,
                    "unsupported tabBar operation",
                ))
            }
        }
        Ok(())
    }
}
fn optional_color(payload: &Map<String, Value>, name: &str) -> Result<Option<String>, BridgeError> {
    let Some(value) = payload.get(name) else {
        return Ok(None);
    };
    let value = value
        .as_str()
        .filter(|value| {
            (value.len() == 4 || value.len() == 7)
                && value.starts_with('#')
                && value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .ok_or_else(|| BridgeError::invalid(format!("{name} must be a hex color")))?;
    // Normalize shorthand so every existing native presenter receives #RRGGBB.
    Ok(Some(if value.len() == 4 {
        let mut full = String::from("#");
        for byte in value[1..].chars() {
            full.push(byte);
            full.push(byte);
        }
        full
    } else {
        value.to_owned()
    }))
}
fn check_deadline(deadline: Option<u64>) -> Result<(), BridgeError> {
    if deadline.is_some_and(crate::deadline_expired) {
        return Err(BridgeError::new(
            BridgeErrorCode::Timeout,
            "tabBar request deadline expired",
        ));
    }
    Ok(())
}

fn optional_string<'a>(
    payload: &'a Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, BridgeError> {
    payload
        .get(key)
        .map(|value| {
            value
                .as_str()
                .filter(|text| !text.contains('\0'))
                .ok_or_else(|| BridgeError::invalid(format!("{key} must be a string without NUL")))
        })
        .transpose()
}

impl Session {
    /// Project only the icon currently displayed for each system tab. Ordinary
    /// chrome observations remain path-only, without inline image payloads.
    pub fn page_chrome_with_tab_icons(&self) -> Result<Option<PageChrome>, BridgeError> {
        let Some(mut chrome) = self.page_chrome()? else {
            return Ok(None);
        };
        let bar = &mut chrome.tab_bar;
        if bar.visible {
            for (index, item) in bar.list.iter_mut().enumerate() {
                let selected = item
                    .selected_icon_path
                    .as_deref()
                    .filter(|path| !path.is_empty() && bar.selected_index == Some(index));
                if let Some(path) = selected.or(item.icon_path.as_deref()) {
                    // Unusable static icons must not suppress the entire page
                    // chrome. Dynamic icons were checked before committing.
                    item.icon_data_url = self.tab_icon(index, selected.is_some(), path).ok();
                }
            }
        }
        Ok(Some(chrome))
    }

    fn tab_icon(&self, index: usize, selected: bool, source: &str) -> Result<Arc<str>, BridgeError> {
        let path = crate::images::resolve_path("app.json", source).map_err(|error| {
            if error.code == BridgeErrorCode::Render {
                BridgeError::invalid(error.message)
            } else {
                error
            }
        })?;
        let temporary;
        let asset = self.manifest.assets.iter().find(|asset| asset.path == path);
        let (bytes, digest, mime) = if let Some(asset) = asset {
            let bytes =
                crate::lookup_render_blob(&self.render_blobs, &format!("sha256:{}", asset.sha256))?;
            if bytes.len() as u64 != asset.size {
                return Err(BridgeError::invalid("tabBar icon size mismatch"));
            }
            (bytes, asset.sha256.as_str(), Some(asset.mime.as_str()))
        } else if let Some(hash) = source
            .strip_prefix("temp/")
            .filter(|h| container_ir::is_sha256(h))
        {
            // The picker and downloader return content-addressed session files.
            // Never open a host path or fetch a URL supplied by the application.
            temporary = self
                .provider_file(source)
                .ok_or_else(|| BridgeError::invalid("missing temporary tabBar icon"))?;
            (temporary.as_slice(), hash, None)
        } else {
            return Err(BridgeError::invalid(
                "tabBar icon must be a declared local image",
            ));
        };
        if bytes.len() > 40 * 1024 || container_ir::hex_digest(bytes) != digest {
            return Err(BridgeError::invalid("invalid or oversized tabBar icon"));
        }
        let format =
            image::guess_format(bytes).map_err(|_| BridgeError::invalid("invalid tabBar image"))?;
        if mime.is_some_and(|mime| mime != format.to_mime_type()) {
            return Err(BridgeError::invalid("tabBar icon MIME type mismatch"));
        }
        let mut icons = self.tab_bar_state.icons.borrow_mut();
        let slot = (index, selected);
        if let Some(icon) = icons.get(&slot).filter(|icon| icon.digest == digest) {
            return Ok(Arc::clone(&icon.url));
        }
        // Use the same static raster allowlist, animation checks and bounded
        // codec as page images, with a tighter decoded budget for tab icons.
        crate::images::decode(bytes, 4 * 1024 * 1024).map_err(|error| {
            BridgeError::invalid(format!("invalid tabBar icon: {}", error.message))
        })?;
        let url: Arc<str> = format!(
            "data:{};base64,{}",
            format.to_mime_type(),
            crate::provider::base64_encode(bytes)
        )
        .into();
        icons.insert(
            slot,
            CachedIcon {
                digest: digest.into(),
                url: Arc::clone(&url),
            },
        );
        Ok(url)
    }

    fn set_tab_bar_item(
        &mut self,
        index: usize,
        payload: &Map<String, Value>,
        deadline: Option<u64>,
    ) -> Result<(), BridgeError> {
        let text = optional_string(payload, "text")?;
        let icon = optional_string(payload, "iconPath")?;
        let selected_icon = optional_string(payload, "selectedIconPath")?;
        if text.is_none() && icon.is_none() && selected_icon.is_none() {
            return Err(BridgeError::invalid("setTabBarItem requires text or an icon"));
        }
        for (selected, path) in [(false, icon), (true, selected_icon)] {
            if let Some(path) = path.filter(|path| !path.is_empty()) {
                self.tab_icon(index, selected, path)?;
            }
        }
        // Reading and decoding both images can outlive the request.
        check_deadline(deadline)?;
        let patch = self.tab_bar_state.items.entry(index).or_default();
        if let Some(text) = text {
            patch.text = Some(text.into());
        }
        if let Some(path) = icon {
            patch.icon_path = Some(path.into());
        }
        if let Some(path) = selected_icon {
            patch.selected_icon_path = Some(path.into());
        }
        Ok(())
    }

    pub(super) fn tab_bar_api_result(
        &mut self,
        name: &str,
        payload: &Map<String, Value>,
        deadline: Option<u64>,
        cancel: Option<&str>,
    ) -> Result<Value, BridgeError> {
        if self.app_service.lifecycle().state() == container_core::LifecycleState::Destroyed {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "tabBar session is retired",
            ));
        }
        if self.effective_capability(name) == CapabilitySupport::Unsupported {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "tabBar API is unsupported on this session",
            ));
        }
        check_deadline(deadline)?;
        if cancel.is_some_and(|token| self.is_cancelled(token)) {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "tabBar request cancelled",
            ));
        }
        let bar = self
            .page_chrome()?
            .ok_or_else(|| BridgeError::invalid("tabBar requires a current page"))?
            .tab_bar;
        if bar.custom || bar.list.is_empty() {
            return Err(BridgeError::new(
                BridgeErrorCode::UnsupportedCapability,
                "dynamic system tabBar requires a configured non-custom tabBar",
            ));
        }
        match name {
            "wx.showTabBar" | "wx.hideTabBar" => {
                let animation = match payload.get("animation") {
                    None => false,
                    Some(Value::Bool(value)) => *value,
                    _ => return Err(BridgeError::invalid("animation must be a boolean")),
                };
                self.tab_bar_state.hidden = name == "wx.hideTabBar";
                self.tab_bar_state.animation = animation;
            }
            "wx.setTabBarStyle" => self.tab_bar_state.apply_style(payload)?,
            _ => {
                let index = payload
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|index| usize::try_from(index).ok())
                    .filter(|index| *index < bar.list.len())
                    .ok_or_else(|| {
                        BridgeError::invalid("index must identify a configured tabBar item")
                    })?;
                if name == "wx.setTabBarItem" {
                    self.set_tab_bar_item(index, payload, deadline)?;
                } else {
                    self.tab_bar_state.apply_indicator(name, payload, index)?;
                }
            }
        }
        Ok(json!({"errMsg":format!("{}:ok", name.trim_start_matches("wx."))}))
    }
}

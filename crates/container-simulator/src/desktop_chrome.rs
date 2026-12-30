//! Desktop window chrome layout, hit testing, and page-input mapping.

use container_render_skia::{DesktopChromePaint, DesktopChromeTab};
use serde_json::Value;

pub(super) const NAV_HEIGHT: f64 = 44.0;
pub(super) const TAB_HEIGHT: f64 = 48.0;
const BACK_WIDTH: f64 = 44.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct DesktopChromeLayout {
    pub paint: DesktopChromePaint,
    pub page_origin_y: u32,
    pub page_width: u32,
    pub page_height: u32,
    pub scale: f64,
    tabs: Vec<String>,
    can_go_back: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ChromeHit {
    Back,
    Tab { page_path: String },
    Page,
    Chrome,
}

impl DesktopChromeLayout {
    pub(super) fn hit_test(&self, x: f64, y: f64) -> ChromeHit {
        if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
            return ChromeHit::Chrome;
        }
        if y < f64::from(self.paint.nav_height) {
            if self.can_go_back && x < BACK_WIDTH * self.scale {
                return ChromeHit::Back;
            }
            return ChromeHit::Chrome;
        }
        let tab_top = f64::from(self.page_origin_y.saturating_add(self.page_height));
        if self.paint.tab_height > 0 && y >= tab_top {
            if self.tabs.is_empty() {
                return ChromeHit::Chrome;
            }
            let index = ((x / (f64::from(self.page_width) / self.tabs.len() as f64)).floor()
                as usize)
                .min(self.tabs.len() - 1);
            return ChromeHit::Tab {
                page_path: self.tabs[index].clone(),
            };
        }
        if x < f64::from(self.page_width) && y < tab_top {
            ChromeHit::Page
        } else {
            ChromeHit::Chrome
        }
    }

    pub(super) fn map_page_point(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        match self.hit_test(x, y) {
            ChromeHit::Page => Some((x, y - f64::from(self.page_origin_y))),
            _ => None,
        }
    }
}

pub(super) fn layout_desktop_chrome(
    chrome: Option<&Value>,
    page_width: u32,
    page_height: u32,
    logical_width: f64,
) -> Option<DesktopChromeLayout> {
    let chrome = chrome?;
    if page_width == 0 || page_height == 0 || !logical_width.is_finite() || logical_width <= 0.0 {
        return None;
    }
    let scale = f64::from(page_width) / logical_width;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let show_nav = chrome
        .get("navigationStyle")
        .and_then(Value::as_str)
        .is_none_or(|style| style != "custom");
    let tab_bar = chrome.get("tabBar");
    let tab_visible = tab_bar
        .and_then(|tab| tab.get("visible"))
        .and_then(Value::as_bool)
        == Some(true)
        && tab_bar
            .and_then(|tab| tab.get("custom"))
            .and_then(Value::as_bool)
            != Some(true);
    let tabs = if tab_visible {
        tab_bar
            .and_then(|tab| tab.get("list"))
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|item| {
                        Some((
                            item.get("pagePath")?.as_str()?.to_owned(),
                            item.get("text")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                        ))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let nav_height = if show_nav {
        (NAV_HEIGHT * scale).round().max(1.0) as u32
    } else {
        0
    };
    let tab_height = if tabs.is_empty() {
        0
    } else {
        (TAB_HEIGHT * scale).round().max(1.0) as u32
    };
    if nav_height == 0 && tab_height == 0 {
        return None;
    }
    let selected = tab_bar
        .and_then(|tab| tab.get("selectedIndex"))
        .and_then(Value::as_u64)
        .map(|index| index as usize);
    Some(DesktopChromeLayout {
        paint: DesktopChromePaint {
            nav_height,
            tab_height,
            nav_background: parse_rgb(
                chrome.get("backgroundColor").and_then(Value::as_str),
                [255, 255, 255],
            ),
            nav_front: parse_rgb(chrome.get("frontColor").and_then(Value::as_str), [0, 0, 0]),
            title: chrome
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            can_go_back: chrome.get("canGoBack").and_then(Value::as_bool) == Some(true),
            tab_background: parse_rgb(
                tab_bar
                    .and_then(|tab| tab.get("backgroundColor"))
                    .and_then(Value::as_str),
                [255, 255, 255],
            ),
            tab_border: if tab_bar
                .and_then(|tab| tab.get("borderStyle"))
                .and_then(Value::as_str)
                == Some("white")
            {
                [255, 255, 255]
            } else {
                [217, 217, 217]
            },
            tab_color: parse_rgb(
                tab_bar
                    .and_then(|tab| tab.get("color"))
                    .and_then(Value::as_str),
                [83, 97, 108],
            ),
            tab_selected_color: parse_rgb(
                tab_bar
                    .and_then(|tab| tab.get("selectedColor"))
                    .and_then(Value::as_str),
                [23, 114, 69],
            ),
            tabs: tabs
                .iter()
                .enumerate()
                .map(|(index, (_, text))| DesktopChromeTab {
                    text: if text.is_empty() {
                        tabs[index].0.clone()
                    } else {
                        text.clone()
                    },
                    selected: selected == Some(index),
                })
                .collect(),
        },
        page_origin_y: nav_height,
        page_width,
        page_height,
        scale,
        tabs: tabs.into_iter().map(|(path, _)| path).collect(),
        can_go_back: chrome.get("canGoBack").and_then(Value::as_bool) == Some(true),
    })
}

fn parse_rgb(value: Option<&str>, fallback: [u8; 3]) -> [u8; 3] {
    let Some(value) = value.filter(|color| {
        color.len() == 7
            && color.starts_with('#')
            && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
    }) else {
        return fallback;
    };
    [
        u8::from_str_radix(&value[1..3], 16).unwrap_or(fallback[0]),
        u8::from_str_radix(&value[3..5], 16).unwrap_or(fallback[1]),
        u8::from_str_radix(&value[5..7], 16).unwrap_or(fallback[2]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn home_chrome() -> Value {
        json!({
            "navigationStyle": "default",
            "title": "DevTools development loop",
            "backgroundColor": "#ffffff",
            "frontColor": "#000000",
            "canGoBack": false,
            "tabBar": {
                "visible": true,
                "custom": false,
                "color": "#53616c",
                "selectedColor": "#177245",
                "backgroundColor": "#ffffff",
                "borderStyle": "black",
                "selectedIndex": 0,
                "list": [
                    {"pagePath": "pages/home/index", "text": "Home"},
                    {"pagePath": "pages/mine/index", "text": "Mine"}
                ]
            }
        })
    }

    #[test]
    fn home_page_reserves_nav_and_tab_bands() {
        let layout = layout_desktop_chrome(Some(&home_chrome()), 375, 667, 375.0).unwrap();
        assert_eq!(layout.paint.nav_height, 44);
        assert_eq!(layout.paint.tab_height, 48);
        assert_eq!(layout.page_origin_y, 44);
        assert_eq!(layout.hit_test(20.0, 10.0), ChromeHit::Chrome);
        assert_eq!(
            layout.hit_test(40.0, 730.0),
            ChromeHit::Tab {
                page_path: "pages/home/index".into()
            }
        );
        assert_eq!(
            layout.hit_test(300.0, 730.0),
            ChromeHit::Tab {
                page_path: "pages/mine/index".into()
            }
        );
        assert_eq!(layout.map_page_point(10.0, 54.0), Some((10.0, 10.0)));
        assert_eq!(layout.map_page_point(10.0, 10.0), None);
    }

    #[test]
    fn custom_navigation_and_back_button_follow_page_chrome() {
        let mut chrome = home_chrome();
        chrome["navigationStyle"] = json!("custom");
        chrome["tabBar"]["visible"] = json!(false);
        assert!(layout_desktop_chrome(Some(&chrome), 375, 667, 375.0).is_none());

        chrome["navigationStyle"] = json!("default");
        chrome["canGoBack"] = json!(true);
        let layout = layout_desktop_chrome(Some(&chrome), 375, 667, 375.0).unwrap();
        assert_eq!(layout.hit_test(12.0, 20.0), ChromeHit::Back);
        assert_eq!(layout.paint.tab_height, 0);
    }
}

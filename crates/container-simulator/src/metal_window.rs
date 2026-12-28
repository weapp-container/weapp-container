//! AppKit and the QuickJS owner share the main thread. Only geometry crosses
//! WebKit IPC. The texture is synchronously sampled before guest draws resume.
use super::{PresentationKey, PresentationSettings, Simulator};
use container_runtime::{MetalPresentation, MetalPreview};
use container_simulator::web::WebSurfaceHandle;
use serde::Deserialize;
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr::NonNull;

const MAX_LAYERS: usize = 4;

unsafe extern "C" {
    fn wc_metal_open(url: *const c_char, script: *const c_char) -> *mut c_void;
    fn wc_metal_pump(window: *mut c_void) -> bool;
    fn wc_metal_geometry(window: *mut c_void) -> *const c_char;
    fn wc_metal_present(
        window: *mut c_void,
        slot: u32,
        texture: *const c_void,
        premultiplied: bool,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        clip_x: f64,
        clip_y: f64,
        clip_width: f64,
        clip_height: f64,
        radius: f64,
    ) -> bool;
    fn wc_metal_hide(window: *mut c_void, slot: u32);
    fn wc_metal_close(window: *mut c_void);
}

#[derive(Default, Deserialize)]
struct Geometry {
    key: Option<PresentationKey>,
    items: Vec<Placement>,
    #[serde(default)]
    paused: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Placement {
    occurrence: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    clip_x: f64,
    clip_y: f64,
    clip_width: f64,
    clip_height: f64,
    radius: f64,
    eligible: bool,
}

impl Geometry {
    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > 65536 {
            return None;
        }
        let geometry: Self = serde_json::from_slice(bytes).ok()?;
        if geometry.items.len() > MAX_LAYERS {
            return None;
        }
        for (i, item) in geometry.items.iter().enumerate() {
            if item.occurrence.is_empty()
                || item.occurrence.len() > 4096
                || (geometry.key.is_none() && item.occurrence != "game")
                || geometry.items[..i]
                    .iter()
                    .any(|other| other.occurrence == item.occurrence)
                || [item.x, item.y, item.clip_x, item.clip_y]
                    .iter()
                    .any(|x| x.abs() > 65536.0)
                || [item.width, item.height, item.clip_width, item.clip_height]
                    .iter()
                    .any(|v| *v <= 0.0 || *v > 16384.0)
                || !(0.0..=8192.0).contains(&item.radius)
                || item.clip_x < item.x - 0.5
                || item.clip_y < item.y - 0.5
                || item.clip_x + item.clip_width > item.x + item.width + 0.5
                || item.clip_y + item.clip_height > item.y + item.height + 0.5
            {
                return None;
            }
        }
        Some(geometry)
    }
}

pub(super) struct Window {
    raw: NonNull<c_void>,
    last_message: Vec<u8>,
    geometry: Geometry,
    revisions: [u64; MAX_LAYERS],
    visible: [bool; MAX_LAYERS],
    trace: bool,
    composites: u64,
    fallbacks: u64,
}

impl Window {
    pub(super) fn open(url: &str) -> Result<Option<Self>, String> {
        if !MetalPreview::active() {
            return Ok(None);
        }
        let url = CString::new(url).map_err(|_| "invalid native preview URL")?;
        let script =
            CString::new(include_str!("metal_geometry.js")).expect("static geometry adapter");
        // SAFETY: both strings are live for the call; AppKit copies them at creation.
        let raw = NonNull::new(unsafe { wc_metal_open(url.as_ptr(), script.as_ptr()) })
            .ok_or("cannot create the native Metal preview window")?;
        Ok(Some(Self {
            raw,
            last_message: Vec::new(),
            geometry: Geometry::default(),
            revisions: [0; MAX_LAYERS],
            visible: [false; MAX_LAYERS],
            trace: container_core::native_webgl::env_trace_enabled(),
            composites: 0,
            fallbacks: 0,
        }))
    }

    fn hide(&mut self, index: usize) {
        if self.visible[index] {
            // SAFETY: slots belong to this window and never exceed MAX_LAYERS.
            unsafe { wc_metal_hide(self.raw.as_ptr(), index as u32) };
            self.visible[index] = false;
        }
    }

    pub(super) fn pump(
        &mut self,
        simulator: Option<&mut Simulator>,
        handle: &WebSurfaceHandle,
        settings: &PresentationSettings,
        redraw: bool,
    ) -> Result<bool, String> {
        let raw = self.raw.as_ptr();
        // SAFETY: the window lives until Drop. Geometry remains immutable until
        // the next pump and is never retained by reference past this turn.
        if !unsafe { wc_metal_pump(raw) } {
            return Ok(false);
        }
        let geometry = unsafe { wc_metal_geometry(raw) };
        let bytes = if geometry.is_null() {
            &[][..]
        } else {
            unsafe { CStr::from_ptr(geometry) }.to_bytes()
        };
        let changed = bytes != self.last_message;
        if changed {
            self.last_message.clear();
            self.last_message.extend_from_slice(bytes);
            self.geometry = Geometry::decode(bytes).unwrap_or_default();
            self.revisions.fill(0);
            if self.trace {
                eprintln!(
                    "metal-preview: placements={} eligible={}",
                    self.geometry.items.len(),
                    self.geometry
                        .items
                        .iter()
                        .filter(|item| item.eligible)
                        .count()
                );
            }
        }
        if (!changed && !redraw) || (self.geometry.paused && simulator.is_some()) {
            return Ok(true);
        }
        let mut session = simulator.and_then(|sim| sim.host_mut().session_mut());
        for index in 0..MAX_LAYERS {
            let (Some(item), Some(session)) =
                (self.geometry.items.get(index), session.as_deref_mut())
            else {
                self.hide(index);
                self.revisions[index] = 0;
                continue;
            };
            let result = session.present_metal_canvas(
                self.geometry.key.as_ref(),
                &item.occurrence,
                self.revisions[index],
                |frame, premultiplied| {
                    // SAFETY: the texture remains owned by the exact Canvas for
                    // this synchronous draw, including Metal command completion.
                    item.eligible
                        && unsafe {
                            wc_metal_present(
                                raw,
                                index as u32,
                                std::ptr::from_ref(frame.texture()).cast(),
                                premultiplied,
                                item.x,
                                item.y,
                                item.width,
                                item.height,
                                item.clip_x,
                                item.clip_y,
                                item.clip_width,
                                item.clip_height,
                                item.radius,
                            )
                        }
                },
            )?;
            match result {
                Some(MetalPresentation::Current) => continue,
                Some(MetalPresentation::Composited(revision, reset)) => {
                    if let Some(message) = reset {
                        handle.publish("bridge", serde_json::json!({"messages":[message]}));
                    }
                    self.visible[index] = true;
                    self.revisions[index] = revision;
                    self.composites += 1;
                    if self.trace && self.composites == 1 {
                        eprintln!(
                            "metal-preview: direct IOSurface drawable {:.0}x{:.0}",
                            item.width, item.height
                        );
                    }
                    continue;
                }
                Some(MetalPresentation::PageBitmap(revision, message)) => {
                    self.fallbacks += 1;
                    self.revisions[index] = revision;
                    handle.publish("bridge", serde_json::json!({"messages":[message]}));
                }
                Some(MetalPresentation::GameBitmap(revision, snapshot)) => {
                    self.fallbacks += 1;
                    self.revisions[index] = revision;
                    handle.publish_frame(
                        &session.config().session_id,
                        settings.generation,
                        settings.logical_width as f32,
                        settings.logical_height as f32,
                        &snapshot,
                    )?;
                }
                None => self.revisions[index] = 0,
            }
            self.hide(index);
        }
        Ok(true)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: balances the retained native reference returned by open.
        unsafe { wc_metal_close(self.raw.as_ptr()) };
        if self.trace {
            eprintln!(
                "metal-preview: composites={} bitmap_fallbacks={}",
                self.composites, self.fallbacks
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_inconsistent_clips_and_cross_lane_surface_requests() {
        let mut data = serde_json::json!({"key":null,"items":[{"occurrence":"game", "x":10,"y":10,
            "width":50,"height":100,"clipX":20,"clipY":10,"clipWidth":40,"clipHeight":90,"radius":0,"eligible":true}]});
        let decode = |v: &serde_json::Value| Geometry::decode(&serde_json::to_vec(v).unwrap());
        assert!(decode(&data).is_some());
        data["items"][0]["clipWidth"] = 80.into();
        assert!(decode(&data).is_none());
        data["items"][0]["clipWidth"] = 40.into();
        data["items"][0]["occurrence"] = "page-canvas".into();
        assert!(decode(&data).is_none());
    }
}

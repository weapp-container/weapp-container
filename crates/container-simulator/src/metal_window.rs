//! Both the standalone window and a paired native host borrow the same
//! IOSurface until Metal completes. No texture handle passes through WebKit.
use super::{PresentationKey, PresentationSettings, Simulator};
use container_runtime::{MetalDisposition, MetalPresentation, MetalPreview};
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
    ) -> i32;
    fn wc_metal_hide(window: *mut c_void, slot: u32);
    fn wc_metal_close(window: *mut c_void);
    fn wc_embed_open(endpoint: *const c_char, url: *const c_char) -> *mut c_void;
    fn wc_embed_pump(peer: *mut c_void) -> bool;
    fn wc_embed_geometry(peer: *mut c_void) -> *const c_char;
    fn wc_embed_geometry_generation(peer: *mut c_void) -> u64;
    fn wc_embed_present(
        peer: *mut c_void,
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
    ) -> i32;
    fn wc_embed_hide(peer: *mut c_void, slot: u32);
    fn wc_embed_close(peer: *mut c_void);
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

pub(super) enum Target {
    Standalone,
    Embedded(String),
}

pub(super) struct Window {
    raw: NonNull<c_void>,
    _owner: MetalPreview,
    embedded: bool,
    generation: u64,
    last_message: Vec<u8>,
    geometry: Geometry,
    revisions: [u64; MAX_LAYERS],
    visible: [bool; MAX_LAYERS],
    trace: bool,
    composites: u64,
    fallbacks: u64,
}

impl Window {
    pub(super) fn open(url: &str, target: Option<Target>) -> Result<Option<Self>, String> {
        let Some(target) = target else {
            return Ok(None);
        };
        let url = CString::new(url).map_err(|_| "invalid native preview URL")?;
        let owner = MetalPreview::enter()?;
        // Finish the host handshake before the first realm is created. If
        // pairing fails, dropping the lease selects the normal bitmap route.
        let (raw, embedded) = match target {
            Target::Standalone => {
                let script = CString::new(include_str!("metal_geometry.js"))
                    .expect("static geometry adapter");
                // SAFETY: the host copies both strings before returning.
                let window = NonNull::new(unsafe { wc_metal_open(url.as_ptr(), script.as_ptr()) })
                    .ok_or("cannot create the native Metal preview window")?;
                (window, false)
            }
            Target::Embedded(endpoint) => {
                let name = CString::new(endpoint).map_err(|_| "invalid Metal endpoint")?;
                // SAFETY: pairing takes no ownership of the input strings.
                let Some(peer) =
                    NonNull::new(unsafe { wc_embed_open(name.as_ptr(), url.as_ptr()) })
                else {
                    eprintln!("metal-preview: no verified native peer; using bitmap presentation");
                    return Ok(None);
                };
                (peer, true)
            }
        };
        Ok(Some(Self {
            raw,
            _owner: owner,
            embedded,
            generation: 0,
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
            let hide = if self.embedded {
                wc_embed_hide
            } else {
                wc_metal_hide
            };
            unsafe { hide(self.raw.as_ptr(), index as u32) };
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
        // SAFETY: only dispatch to the implementation that created this
        // handle. The returned string stays live through the next comparison.
        let (geometry, generation) = unsafe {
            if self.embedded {
                if !wc_embed_pump(raw) {
                    return Ok(false);
                }
                (wc_embed_geometry(raw), wc_embed_geometry_generation(raw))
            } else {
                if !wc_metal_pump(raw) {
                    return Ok(false);
                }
                (wc_metal_geometry(raw), 0)
            }
        };
        let bytes = if geometry.is_null() {
            &[][..]
        } else {
            unsafe { CStr::from_ptr(geometry) }.to_bytes()
        };
        // Detach/rebind can yield byte-identical geometry for a new host view.
        let changed = generation != self.generation || bytes != self.last_message;
        if changed {
            self.generation = generation;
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
                    if !item.eligible {
                        return Ok(MetalDisposition::Bitmap);
                    }
                    let present = if self.embedded {
                        wc_embed_present
                    } else {
                        wc_metal_present
                    };
                    let status = unsafe {
                        present(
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
                    };
                    match status {
                        1 => Ok(MetalDisposition::Presented),
                        0 => Ok(MetalDisposition::Bitmap),
                        2 => Ok(MetalDisposition::Cancelled),
                        // The peer may still own a GPU read. Terminate the
                        // producer turn rather than overwrite shared storage.
                        _ => Err("embedded Metal frame lost its completion fence".into()),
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
                            "metal-preview: direct IOSurface drawable {:.0}x{:.0} embedded={}",
                            item.width, item.height, self.embedded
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
        let close = if self.embedded {
            wc_embed_close
        } else {
            wc_metal_close
        };
        unsafe { close(self.raw.as_ptr()) };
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

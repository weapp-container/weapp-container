//! Both the standalone window and a paired native host borrow the same
//! IOSurface until Metal completes. No texture handle passes through WebKit.
use super::{PresentationKey, PresentationSettings, Simulator};
use container_runtime::{MetalDisposition, MetalPresentation, MetalPreview};
use container_simulator::web::WebSurfaceHandle;
use serde::Deserialize;
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr::NonNull;

const MAX_LAYERS: usize = 4;
const MAX_COVERS: usize = 8;

// Matches WCCover in metal_layers.h. Only validated viewport coordinates
// and straight sRGB colors cross this private boundary.
#[repr(C)]
#[derive(Deserialize, PartialEq)]
struct Cover {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    color: [f32; 4],
}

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
        covers: *const Cover,
        count: u32,
    ) -> i32;
    fn wc_metal_hide(window: *mut c_void, slot: u32);
    fn wc_metal_close(window: *mut c_void);
    fn wc_embed_open(endpoint: *const c_char, url: *const c_char) -> *mut c_void;
    fn wc_embed_pump(peer: *mut c_void) -> bool;
    fn wc_embed_geometry(peer: *mut c_void) -> *const c_char;
    fn wc_embed_geometry_generation(peer: *mut c_void, binding: *mut u32) -> u64;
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
        covers: *const Cover,
        count: u32,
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

#[derive(Deserialize, PartialEq)]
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
    #[serde(default)]
    layered: bool,
    #[serde(default)]
    covers: Vec<Cover>,
}

impl Placement {
    fn overlaps(&self, other: &Self) -> bool {
        self.clip_x < other.clip_x + other.clip_width
            && self.clip_y < other.clip_y + other.clip_height
            && other.clip_x < self.clip_x + self.clip_width
            && other.clip_y < self.clip_y + self.clip_height
    }

    fn valid_covers(&self) -> bool {
        if !self.layered {
            return self.covers.is_empty();
        }
        !self.eligible
            && self.covers.len() <= MAX_COVERS
            && self.covers.iter().all(|c| {
                c.width > 0.0
                    && c.height > 0.0
                    && c.x >= self.clip_x - 0.001
                    && c.y >= self.clip_y - 0.001
                    && c.x + c.width <= self.clip_x + self.clip_width + 0.001
                    && c.y + c.height <= self.clip_y + self.clip_height + 0.001
                    && c.color[3] > 0.0
                    && c.color.iter().all(|v| (0.0..=1.0).contains(v))
            })
    }

    fn present(
        &self,
        raw: NonNull<c_void>,
        embedded: bool,
        index: usize,
        texture: *const c_void,
        premultiplied: bool,
    ) -> Result<MetalDisposition, String> {
        let present = if embedded {
            wc_embed_present
        } else {
            wc_metal_present
        };
        // SAFETY: validated placements and their covers live through this
        // synchronous draw. A null texture permits layout only, not sampling.
        let status = unsafe {
            present(
                raw.as_ptr(),
                index as u32,
                texture,
                premultiplied,
                self.x,
                self.y,
                self.width,
                self.height,
                self.clip_x,
                self.clip_y,
                self.clip_width,
                self.clip_height,
                self.radius,
                self.covers.as_ptr(),
                self.covers.len() as u32,
            )
        };
        match status {
            1 => Ok(MetalDisposition::Presented),
            0 => Ok(MetalDisposition::Bitmap),
            2 => Ok(MetalDisposition::Cancelled),
            // The peer may still own a GPU read. Terminate the producer
            // turn rather than overwrite shared storage.
            _ => Err("embedded Metal frame lost its completion fence".into()),
        }
    }
}

impl Geometry {
    // The host numbers slots back to front. A top WebGL element may have
    // a software context or no current texture, even with valid geometry.
    fn can_composite(&self, index: usize, slots: &[Slot; MAX_LAYERS]) -> bool {
        let item = &self.items[index];
        (item.eligible || item.layered)
            && self.items[index + 1..]
                .iter()
                .zip(&slots[index + 1..])
                .all(|(other, slot)| slot.visible || !item.overlaps(other))
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > 65536 {
            return None;
        }
        let geometry: Self = serde_json::from_slice(bytes).ok()?;
        if geometry.items.len() > MAX_LAYERS {
            return None;
        }
        for (i, item) in geometry.items.iter().enumerate() {
            if !item.valid_covers()
                || item.occurrence.is_empty()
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

#[derive(Clone, Copy, Default)]
struct Slot {
    revision: u64,
    requested_direct: bool,
    visible: bool,
    layout_pending: bool,
}

impl Slot {
    fn remap(&mut self, old: Option<&Placement>, next: Option<&Placement>, coalesced: bool) {
        match old.zip(next) {
            Some((a, b)) if a.occurrence == b.occurrence => {
                // A skipped update may have hidden this host layer. Probe
                // its retained drawable without invalidating a WebKit bitmap.
                self.layout_pending |= a != b || (coalesced && self.visible);
            }
            _ => {
                self.revision = 0;
                self.layout_pending = false;
            }
        }
    }

    fn previous(self, direct: bool) -> u64 {
        if direct == self.requested_direct {
            self.revision
        } else {
            0
        }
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
    binding: u32,
    last_message: Vec<u8>,
    geometry: Geometry,
    slots: [Slot; MAX_LAYERS],
    relayouts: u64,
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
            binding: 0,
            last_message: Vec::new(),
            geometry: Geometry::default(),
            slots: [Slot::default(); MAX_LAYERS],
            relayouts: 0,
            trace: container_core::native_webgl::env_trace_enabled(),
            composites: 0,
            fallbacks: 0,
        }))
    }

    fn hide(&mut self, index: usize) {
        if self.slots[index].visible {
            // SAFETY: slots belong to this window and never exceed MAX_LAYERS.
            let hide = if self.embedded {
                wc_embed_hide
            } else {
                wc_metal_hide
            };
            unsafe { hide(self.raw.as_ptr(), index as u32) };
            self.slots[index].visible = false;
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
        let mut binding = 0;
        // SAFETY: only dispatch to the implementation that created this
        // handle. The returned string stays live through the next comparison.
        let (geometry, generation) = unsafe {
            if self.embedded {
                if !wc_embed_pump(raw) {
                    return Ok(false);
                }
                (
                    wc_embed_geometry(raw),
                    wc_embed_geometry_generation(raw, &mut binding),
                )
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
            let next = Geometry::decode(bytes).unwrap_or_default();
            // A new host view may coalesce an intervening detach. Never
            // transfer the old drawable or browser bitmap to another owner.
            let coalesced = self.embedded && generation != self.generation.wrapping_add(1);
            let continuous = if binding != 0 {
                binding == self.binding
            } else {
                // An older peer has no binding epoch. A gap might hide a detach.
                !self.embedded || (!coalesced && bytes != self.last_message)
            };
            let same_owner = continuous && self.geometry.key == next.key;
            // Retire invalidated owners before the first cancellable frame.
            // A paused window alone keeps its composited thumbnail.
            for index in 0..MAX_LAYERS {
                let old = self.geometry.items.get(index).filter(|_| same_owner);
                self.slots[index].remap(old, next.items.get(index), coalesced);
                if !next.paused && self.slots[index].revision == 0 {
                    self.hide(index);
                }
            }
            self.generation = generation;
            self.binding = binding;
            self.last_message.clear();
            self.last_message.extend_from_slice(bytes);
            self.geometry = next;
            if self.trace {
                eprintln!(
                    "metal-preview: placements={} eligible={}",
                    self.geometry.items.len(),
                    self.geometry
                        .items
                        .iter()
                        .filter(|item| item.eligible || item.layered)
                        .count()
                );
            }
        }
        if (!changed && !redraw) || (self.geometry.paused && simulator.is_some()) {
            return Ok(true);
        }
        let mut session = simulator.and_then(|sim| sim.host_mut().session_mut());
        // Front to back: no lower native layer may cover a higher canvas
        // that actually stayed in WebKit (including a failed GPU draw).
        for index in (0..MAX_LAYERS).rev() {
            let (Some(item), Some(session)) =
                (self.geometry.items.get(index), session.as_deref_mut())
            else {
                self.hide(index);
                self.slots[index] = Slot::default();
                continue;
            };
            let direct = self.geometry.can_composite(index, &self.slots);
            let slot = &mut self.slots[index];
            let mut previous = slot.previous(direct);
            let result = loop {
                let mut cancelled = false;
                let output = session.present_metal_canvas(
                    self.geometry.key.as_ref(),
                    &item.occurrence,
                    previous,
                    |frame, premultiplied| {
                        if !direct {
                            return Ok(MetalDisposition::Bitmap);
                        }
                        let result = item.present(
                            self.raw,
                            self.embedded,
                            index,
                            std::ptr::from_ref(frame.texture()).cast(),
                            premultiplied,
                        )?;
                        cancelled = matches!(result, MetalDisposition::Cancelled);
                        Ok(result)
                    },
                )?;
                if cancelled {
                    return Ok(true);
                }
                if previous != 0
                    && slot.layout_pending
                    && direct
                    && matches!(output, Some(MetalPresentation::Current))
                {
                    if slot.visible {
                        match item.present(
                            self.raw,
                            self.embedded,
                            index,
                            std::ptr::null(),
                            false,
                        )? {
                            MetalDisposition::Presented => {
                                self.relayouts += 1;
                                break output;
                            }
                            MetalDisposition::Cancelled => return Ok(true),
                            MetalDisposition::Bitmap => {}
                        }
                    }
                    // The host lost its drawable or needs to reblend. Borrow
                    // the current texture under the normal completion fence.
                    previous = 0;
                    continue;
                }
                break output;
            };
            slot.requested_direct = direct;
            slot.layout_pending = false;
            match result {
                Some(MetalPresentation::Current) => continue,
                Some(MetalPresentation::Composited(revision, reset)) => {
                    if let Some(message) = reset {
                        handle.publish("bridge", serde_json::json!({"messages":[message]}));
                    }
                    slot.visible = true;
                    slot.revision = revision;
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
                    slot.revision = revision;
                    handle.publish("bridge", serde_json::json!({"messages":[message]}));
                }
                Some(MetalPresentation::GameBitmap(revision, snapshot)) => {
                    self.fallbacks += 1;
                    slot.revision = revision;
                    handle.publish_frame(
                        &session.config().session_id,
                        settings.generation,
                        settings.logical_width as f32,
                        settings.logical_height as f32,
                        &snapshot,
                    )?;
                }
                None => slot.revision = 0,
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
                "metal-preview: composites={} bitmap_fallbacks={} relayouts={}",
                self.composites, self.fallbacks, self.relayouts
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

    fn clipped(occurrence: &str, x: f64) -> Placement {
        serde_json::from_value(serde_json::json!({"occurrence":occurrence, "x":x, "y":0,
            "width":100,"height":80,"clipX":x,"clipY":0,"clipWidth":100,"clipHeight":80,
            "radius":0,"eligible":false,"layered":true}))
        .unwrap()
    }

    #[test]
    fn a_bitmap_foreground_blocks_only_intersecting_native_layers() {
        let layout = Geometry {
            items: vec![clipped("a", 0.), clipped("b", 80.), clipped("c", 180.)],
            ..Geometry::default()
        };
        let mut slots = [Slot::default(); MAX_LAYERS];
        assert!(!layout.can_composite(0, &slots));
        assert!(layout.can_composite(1, &slots));
        slots[1].visible = true;
        assert!(layout.can_composite(0, &slots));
    }

    #[test]
    fn only_a_matching_owner_and_route_can_reuse_content() {
        let old = clipped("a", 0.);
        let moved = clipped("a", 20.);
        let mut slot = Slot {
            revision: 7,
            ..Slot::default()
        };
        slot.remap(Some(&old), Some(&moved), false);
        assert_eq!(slot.previous(false), 7);
        assert_eq!(slot.previous(true), 0);
        slot.requested_direct = true;
        slot.remap(Some(&moved), Some(&moved), false);
        assert!(slot.layout_pending); // superseded before a layout ack
        assert_eq!(slot.previous(true), 7);
        assert_eq!(slot.previous(false), 0);
        slot.remap(Some(&moved), Some(&clipped("b", 20.)), false);
        assert_eq!(slot.previous(true), 0);
        slot.revision = 7;
        slot.remap(None, Some(&old), true);
        assert_eq!(slot.previous(true), 0);
    }

    #[test]
    fn skipped_removal_revalidates_the_drawable_but_does_not_reexport_a_bitmap() {
        let same = clipped("upper", 20.);
        let mut gpu = Slot {
            revision: 8,
            visible: true,
            requested_direct: true,
            ..Slot::default()
        };
        let mut bitmap = Slot {
            revision: 5,
            ..Slot::default()
        };
        gpu.remap(Some(&same), Some(&same), false);
        assert!(!gpu.layout_pending);
        gpu.remap(Some(&same), Some(&same), true);
        bitmap.remap(Some(&same), Some(&same), true);
        assert!(gpu.layout_pending);
        assert_eq!(gpu.previous(true), 8);
        assert!(!bitmap.layout_pending);
        assert_eq!(bitmap.previous(false), 5);
    }

    #[test]
    fn rejects_unbounded_or_invalid_foreground_plans() {
        let cover = serde_json::json!({"x":10,"y":10,"width":10,"height":10,"color":[1,0,0,0.5]});
        let mut data = serde_json::json!({"key":null,"items":[{"occurrence":"game","x":0,"y":0,
            "width":100,"height":80,"clipX":10,"clipY":10,"clipWidth":70,"clipHeight":60,
            "radius":0,"eligible":false,"layered":true,"covers":[cover]}]});
        let valid = |value: &serde_json::Value| {
            Geometry::decode(&serde_json::to_vec(value).unwrap()).is_some()
        };
        assert!(valid(&data));
        for (name, value) in [
            ("width", serde_json::json!(0)),
            ("x", serde_json::json!(9)),
            ("height", serde_json::json!(61)),
            ("color", serde_json::json!([1.1, 0, 0, 1])),
            ("color", serde_json::json!([1, 0, 0, 0])),
        ] {
            let mut invalid = data.clone();
            invalid["items"][0]["covers"][0][name] = value;
            assert!(!valid(&invalid));
        }
        data["items"][0]["covers"] = serde_json::json!(vec![cover; MAX_COVERS + 1]);
        assert!(!valid(&data));
    }
}

//! Adapt primary mouse gestures on Canvas and enabled sliders to native contacts.

use super::dispatch_logical_desktop_events;
use container_bridge::BridgeBatch;
use container_render_skia::{PageRenderMode, RenderFrame};
use container_runtime::{RasterPresentationPolicy, Session};
use container_simulator::Simulator;
use serde_json::{json, Value};

#[derive(Clone, Copy)]
pub(super) enum MouseInput {
    Move((f64, f64)),
    Button { index: u8, pressed: bool },
    Leave,
    Blur,
    Presented,
}

#[derive(Default)]
pub(super) struct DesktopMouse {
    cursor: Option<(f64, f64)>,
    cursor_inside: bool,
    buttons: u16,
    session_id: String,
    primary: Option<PrimaryPress>,
    pending_terminal: Option<TerminalTouch>,
    next_touch_id: i64,
}

enum PrimaryPress {
    Pointer,
    Touch(MouseTouch),
}

struct MouseTouch {
    id: i64,
    last_position: (f64, f64),
}

struct TerminalTouch {
    contact: MouseTouch,
    // Logical position in the geometry visible when the button was released.
    // A different scene must not receive coordinates from that geometry.
    release: Option<((f64, f64), InputFrame)>,
}

#[derive(Clone, Copy)]
struct InputFrame {
    snapshot_revision: u64,
    scene_revision: Option<u64>,
    input_lifetime: Option<u64>,
}

impl InputFrame {
    fn current(session: &Session) -> Self {
        Self {
            snapshot_revision: session.render_revision(),
            scene_revision: session.skia_input_scene_revision(),
            input_lifetime: session.input_lifetime_revision(),
        }
    }

    fn same_scene(self, other: Self) -> bool {
        self.input_lifetime == other.input_lifetime
            && match (self.scene_revision, other.scene_revision) {
                (Some(current), Some(shown)) => current == shown,
                (None, None) => self.snapshot_revision == other.snapshot_revision,
                _ => false,
            }
    }
}

pub(super) struct DesktopFrame {
    session_id: String,
    input: InputFrame,
}

impl DesktopFrame {
    pub(super) fn current(simulator: &Simulator) -> Option<Self> {
        let input = InputFrame::current(simulator.host().session()?);
        (input.snapshot_revision > 0).then(|| Self {
            session_id: simulator.session_id().to_owned(),
            input,
        })
    }

    #[cfg(feature = "desktop-window")]
    pub(super) fn matches_snapshot(&self, simulator: &Simulator) -> bool {
        self.session_id == simulator.session_id()
            && self.input.snapshot_revision == simulator.host().render_revision()
    }
}

#[derive(Clone, Copy)]
pub(super) struct MousePresentation<'a> {
    frame: &'a DesktopFrame,
    scale: (f64, f64),
}

impl<'a> MousePresentation<'a> {
    pub(super) fn new(frame: Option<&'a DesktopFrame>, scale: Option<(f64, f64)>) -> Option<Self> {
        Some(Self {
            frame: frame?,
            scale: scale?,
        })
    }
}

impl DesktopMouse {
    #[cfg(feature = "desktop-window")]
    pub(super) fn cursor(&self) -> (f64, f64) {
        self.cursor.unwrap_or_default()
    }

    pub(super) fn invalidate_geometry(&mut self) {
        self.cancel_primary();
        if let Some(terminal) = &mut self.pending_terminal {
            terminal.release = None;
        }
    }

    pub(super) fn dispatch(
        &mut self,
        input: MouseInput,
        simulator: Option<&mut Simulator>,
        presentation: Option<MousePresentation<'_>>,
        modifiers: Value,
        request_id: &mut u64,
    ) -> Result<Option<BridgeBatch>, String> {
        let session_id = simulator.as_ref().map_or("", |sim| sim.session_id());
        if self.session_id != session_id {
            self.session_id = session_id.to_owned();
            self.primary = None;
            self.pending_terminal = None;
            self.buttons &= !1;
        }
        if matches!(input, MouseInput::Presented) && self.pending_terminal.is_none() {
            return Ok(None);
        }
        let presentation = presentation.filter(|p| p.frame.session_id == session_id);
        let presented = simulator.as_ref().and_then(|sim| {
            let shown = presentation?.frame.input;
            let session = sim.host().session()?;
            let current = InputFrame::current(session);
            let software = session.page_render_mode() == PageRenderMode::Raster
                && session.raster_presentation_policy() == RasterPresentationPolicy::Synchronous;
            if !shown.same_scene(current)
                || (!software && shown.snapshot_revision != current.snapshot_revision)
                || !session.is_current_frame_presented()
            {
                return None;
            }
            session
                .accepted_page_observation()
                .map(|observation| (observation.frame, current))
        });
        let events = self.events(input, presented, presentation, modifiers);
        if events.is_empty() {
            return Ok(None);
        }
        let simulator = simulator.expect("mouse events require a presented simulator");
        dispatch_logical_desktop_events(simulator, request_id, events).map(Some)
    }

    fn events(
        &mut self,
        input: MouseInput,
        presented: Option<(&RenderFrame, InputFrame)>,
        presentation: Option<MousePresentation<'_>>,
        modifiers: Value,
    ) -> Vec<Value> {
        if let MouseInput::Move(position) = input {
            self.cursor = Some(position);
            self.cursor_inside = true;
        }
        let position = self
            .cursor
            .zip(presentation)
            .map(|((x, y), p)| (x / p.scale.0, y / p.scale.1));
        let visible = presented.map(|(frame, _)| frame).zip(position);
        let mut events = Vec::new();
        match input {
            MouseInput::Move(_) => {
                if let Some((frame, position)) = visible {
                    if let Some(PrimaryPress::Touch(contact)) = &mut self.primary {
                        if in_viewport(frame, position) {
                            contact.last_position = position;
                            events.push(contact.event("touchmove", position));
                        } else {
                            self.cancel_primary();
                        }
                    }
                    // A simultaneous secondary-button drag still gets its
                    // desktop pointer stream.
                    if !matches!(self.primary, Some(PrimaryPress::Touch(_)))
                        || self.buttons & !1 != 0
                    {
                        events.push(self.pointer("pointermove", position, None, modifiers));
                    }
                }
            }
            MouseInput::Button { index, pressed } => {
                let release = position.zip(presentation.map(|p| p.frame.input));
                events.extend(self.button(index, pressed, visible, release, modifiers));
            }
            MouseInput::Leave => {
                self.cursor_inside = false;
                self.cancel_primary();
            }
            MouseInput::Blur => {
                self.cancel_primary();
                self.buttons = 0;
            }
            MouseInput::Presented => {}
        }
        // Wait for input authority and preserve capture. If the release
        // coordinates belong to a retired scene, only cancel the contact.
        if let Some((frame, current)) = presented {
            if let Some(terminal) = self.pending_terminal.take() {
                let release = terminal.release.filter(|&(position, source)| {
                    current.same_scene(source) && in_viewport(frame, position)
                });
                let contact = terminal.contact;
                let event = match release {
                    Some((position, _)) => contact.event("touchend", position),
                    None => contact.event("touchcancel", contact.last_position),
                };
                events.insert(0, event);
            }
        }
        events
    }

    fn button(
        &mut self,
        index: u8,
        pressed: bool,
        visible: Option<(&RenderFrame, (f64, f64))>,
        release: Option<((f64, f64), InputFrame)>,
        modifiers: Value,
    ) -> Option<Value> {
        let bit = 1_u16.checked_shl(u32::from(index)).unwrap_or(0);
        if pressed {
            self.buttons |= bit;
        } else {
            self.buttons &= !bit;
        }
        if index != 0 {
            let (_, position) = visible?;
            let kind = if pressed { "pointerdown" } else { "pointerup" };
            return Some(self.pointer(kind, position, Some(index), modifiers));
        }
        if !pressed {
            return match self.primary.take()? {
                PrimaryPress::Touch(contact) => {
                    self.pending_terminal = Some(TerminalTouch { contact, release });
                    None
                }
                PrimaryPress::Pointer => {
                    let (_, position) = visible?;
                    Some(self.pointer("tap", position, Some(index), modifiers))
                }
            };
        }
        let (frame, position) = visible?;
        if self.primary.is_some()
            || self.pending_terminal.is_some()
            || !self.cursor_inside
            || !in_viewport(frame, position)
        {
            return None;
        }
        // Share the runtime's paint-order hit test. The runtime still resolves
        // the full route on touchstart and owns capture for all later phases.
        let touch = frame
            .root
            .hit_test(position.0 as f32, position.1 as f32)
            .is_some_and(|node| {
                node.tag.as_deref() == Some("canvas")
                    || node.slider().is_some_and(|slider| !slider.disabled)
            });
        if touch {
            let contact = MouseTouch {
                id: self.next_touch_id,
                last_position: position,
            };
            self.next_touch_id = self.next_touch_id.saturating_add(1);
            let start = contact.event("touchstart", position);
            self.primary = Some(PrimaryPress::Touch(contact));
            Some(start)
        } else {
            self.primary = Some(PrimaryPress::Pointer);
            Some(self.pointer("pointerdown", position, Some(index), modifiers))
        }
    }

    fn cancel_primary(&mut self) {
        self.buttons &= !1;
        if let Some(PrimaryPress::Touch(contact)) = self.primary.take() {
            self.pending_terminal = Some(TerminalTouch {
                contact,
                release: None,
            });
        }
    }

    fn pointer(
        &self,
        kind: &str,
        (x, y): (f64, f64),
        button: Option<u8>,
        modifiers: Value,
    ) -> Value {
        json!({
            "type":kind, "x":x, "y":y, "detail":{"x":x,"y":y},
            "button":button, "buttons":self.buttons, "modifiers":modifiers, "bubbles":true
        })
    }
}

fn in_viewport(frame: &RenderFrame, (x, y): (f64, f64)) -> bool {
    frame.viewport.contains(x as f32, y as f32)
}

impl MouseTouch {
    fn event(&self, kind: &str, (x, y): (f64, f64)) -> Value {
        let point = json!({
            "identifier":self.id, "x":x, "y":y,
            "clientX":x, "clientY":y, "pageX":x, "pageY":y
        });
        let active = matches!(kind, "touchstart" | "touchmove");
        json!({
            "type":kind, "x":x, "y":y, "detail":{"x":x,"y":y}, "bubbles":true,
            "touches":if active { json!([point.clone()]) } else { json!([]) },
            "changedTouches":[point]
        })
    }
}

#[cfg(all(test, feature = "quickjs-native"))]
#[path = "desktop_mouse_tests.rs"]
mod tests;

//! In-process presentation only. No native pointer, IOSurface ID or shared
//! texture ever crosses the AppService or the simulator's network protocol.
use super::QuickJsEngine;
use container_core::native_webgl::Canvas;
use rquickjs::{Ctx, Function, Object};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};

thread_local! {
    static PREVIEW: RefCell<Weak<()>> = const { RefCell::new(Weak::new()) };
}

/// Owner-thread lease for a native window. Only runtimes created while the
/// lease is live can target it. Dropping it restores the ordinary bitmap path.
#[must_use]
pub struct MetalPreview(Rc<()>);

impl MetalPreview {
    pub fn enter() -> Result<Self, &'static str> {
        if Self::active() {
            return Err("a native Metal preview already owns this thread");
        }
        let owner = Self(Rc::new(()));
        PREVIEW.with_borrow_mut(|slot| *slot = Rc::downgrade(&owner.0));
        Ok(owner)
    }

    pub fn active() -> bool {
        PREVIEW.with_borrow(|slot| slot.strong_count() != 0)
    }
}

struct Entry {
    canvas: Weak<RefCell<Canvas>>,
    revision: Rc<Cell<u64>>,
    premultiplied: bool,
}

#[derive(Clone)]
pub(super) struct Registry {
    owner: Weak<()>,
    entries: Rc<RefCell<BTreeMap<u64, Entry>>>,
}

impl Registry {
    pub(super) fn current() -> Option<Self> {
        MetalPreview::active().then(|| Self {
            owner: PREVIEW.with_borrow(Weak::clone),
            entries: Rc::default(),
        })
    }

    pub(super) fn attach<'js>(
        &self,
        ctx: &Ctx<'js>,
        host: &Object<'js>,
        name: &str,
        canvas: &Rc<RefCell<Canvas>>,
        premultiplied: bool,
        trace: bool,
    ) -> rquickjs::Result<()> {
        let id = match name {
            "game" => 0,
            _ => match name.parse::<u64>() {
                Ok(id) if id != 0 => id,
                _ => return Ok(()),
            },
        };
        let mut entries = self.entries.borrow_mut();
        entries.retain(|_, entry| entry.canvas.strong_count() > 0);
        if entries.contains_key(&id) {
            return Ok(());
        }
        if let Err(error) = canvas.borrow_mut().enable_metal_surface() {
            if trace {
                eprintln!("native-webgl: sharing unavailable: {error}; using bitmap presentation");
            }
            return Ok(());
        }
        let revision = Rc::new(Cell::new(0u64));
        entries.insert(
            id,
            Entry {
                canvas: Rc::downgrade(canvas),
                revision: revision.clone(),
                premultiplied,
            },
        );
        drop(entries);
        let owner = self.owner.clone();
        // A saved JS callback must not extend a retired page's GPU lease.
        let canvas = Rc::downgrade(canvas);
        host.set(
            "present",
            Function::new(ctx.clone(), move || {
                let Some(canvas) = canvas.upgrade() else {
                    return false;
                };
                if owner.strong_count() == 0 || !canvas.borrow().has_metal_surface() {
                    return false;
                }
                revision.set(revision.get().wrapping_add(1));
                true
            })?,
        )
    }
}

impl QuickJsEngine {
    /// Called on the owner thread between JS turns, after the runtime has
    /// matched the context to its current page declaration (or game screen).
    pub fn with_metal_canvas<R>(
        &self,
        id: u64,
        consume: impl FnOnce(&mut Canvas, u64, bool) -> R,
    ) -> Option<R> {
        let registry = self.native.as_ref()?.metal.as_ref()?;
        registry.owner.upgrade()?;
        let entries = registry.entries.borrow();
        let entry = entries.get(&id)?;
        let revision = entry.revision.get();
        let canvas = entry.canvas.upgrade()?;
        let mut canvas = canvas.try_borrow_mut().ok()?;
        (revision != 0 && canvas.has_metal_surface())
            .then(|| consume(&mut canvas, revision, entry.premultiplied))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_lease_is_scoped_and_never_switches_other_threads() {
        let first = MetalPreview::enter().unwrap();
        let old = PREVIEW.with_borrow(Weak::clone);
        assert!(MetalPreview::enter().is_err());
        assert!(!std::thread::spawn(MetalPreview::active).join().unwrap());
        drop(first);
        assert!(!MetalPreview::active());
        let _second = MetalPreview::enter().unwrap();
        assert!(old.upgrade().is_none());
    }
}

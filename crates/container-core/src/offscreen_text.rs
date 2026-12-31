//! Private synchronous AppService callback. The provider owns its fonts, never a
//! Session borrow, surface handle, or permission to read an existing bitmap.
use std::cell::{OnceCell, RefCell};

pub enum Reply {
    Width(f32),
    Coverage(Vec<u8>),
}

pub type Provider = Box<dyn FnMut(&str) -> Option<Reply>>;

#[derive(Default)]
pub struct Slot(OnceCell<RefCell<Provider>>);

impl Slot {
    pub fn install(&self, provider: Provider) -> Result<(), &'static str> {
        self.0
            .set(RefCell::new(provider))
            .map_err(|_| "offscreen text provider already installed")
    }

    pub fn invoke(&self, request: &str) -> Option<Reply> {
        let mut provider = self.0.get()?.try_borrow_mut().ok()?;
        // Never unwind through a VM callback.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| provider(request)))
            .ok()
            .flatten()
    }
}

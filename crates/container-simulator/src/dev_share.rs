//! Development share snapshot for `wx.shareAppMessage` / `wx.shareTimeline`.
//!
//! Headless runs keep the sandbox provider snapshot without UI side effects.
//! Development sessions expose the latest validated share request with a
//! monotonic sequence number so the simulator preview can display a mock share
//! card and let the developer open the shared path.

use container_runtime::ShareRequest;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RecordedShare {
    pub sequence: u64,
    pub request: ShareRequest,
}

#[derive(Default, Debug)]
pub(super) struct DevShareSlot {
    next_sequence: u64,
    last: Option<RecordedShare>,
}

pub(super) type SharedShare = Arc<Mutex<DevShareSlot>>;

pub(super) fn shared_share() -> SharedShare {
    Arc::new(Mutex::new(DevShareSlot::default()))
}

pub(super) fn record_share(slot: &SharedShare, request: ShareRequest) {
    if let Ok(mut guard) = slot.lock() {
        guard.next_sequence = guard.next_sequence.saturating_add(1);
        let sequence = guard.next_sequence;
        guard.last = Some(RecordedShare { sequence, request });
    }
}

pub(super) fn share_state(slot: &SharedShare) -> Option<Value> {
    let guard = slot.lock().ok()?;
    let recorded = guard.last.as_ref()?;
    Some(json!({
        "sequence": recorded.sequence,
        "api": recorded.request.api,
        "title": recorded.request.title,
        "path": recorded.request.path,
        "imageUrl": recorded.request.image_url,
        "query": recorded.request.query,
    }))
}

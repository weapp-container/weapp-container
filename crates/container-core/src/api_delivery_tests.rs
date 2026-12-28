use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Weak,
};

struct CountClaims(AtomicUsize);
impl ApiDeliveryProvider for CountClaims {
    fn claim(&self, _: u64, _: &str) -> ApiDeliveryOutcome {
        self.0.fetch_add(1, Ordering::SeqCst);
        ApiDeliveryOutcome::Success(Value::Null)
    }
}

fn response(text: String) -> Value {
    serde_json::from_str(&text).unwrap()
}

#[test]
fn api_delivery_invalid_ids_and_ticket_bytes_never_reach_authority() {
    let provider = CountClaims(AtomicUsize::new(0));
    for (id, ticket) in [
        (0, "ticket".to_owned()),
        (MAX_JS_REQUEST_ID + 1, "ticket".to_owned()),
        (1, String::new()),
        (1, "é".repeat(257)),
    ] {
        let result = response(invoke_api_delivery_provider(&provider, id, &ticket));
        assert_eq!(result["status"], "failure");
        assert_eq!(result["error"]["code"], "ERR_API_DELIVERY");
    }
    assert_eq!(provider.0.load(Ordering::SeqCst), 0);
    assert_eq!(
        response(invoke_api_delivery_provider(
            &provider,
            MAX_JS_REQUEST_ID,
            &"é".repeat(256)
        )),
        serde_json::json!({"status":"success","result":null})
    );
    assert_eq!(provider.0.load(Ordering::SeqCst), 1);
}

struct BrokenProvider(bool);
impl ApiDeliveryProvider for BrokenProvider {
    fn claim(&self, _: u64, _: &str) -> ApiDeliveryOutcome {
        if self.0 {
            panic!("provider test panic");
        }
        ApiDeliveryOutcome::Success(Value::String("x".repeat(MAX_API_DELIVERY_BYTES)))
    }
}

#[test]
fn api_delivery_provider_panic_and_output_limit_fail_closed() {
    for provider in [BrokenProvider(true), BrokenProvider(false)] {
        let result = response(invoke_api_delivery_provider(&provider, 1, "ticket"));
        assert_eq!(result["status"], "failure");
        assert_eq!(result["error"]["code"], "ERR_API_DELIVERY");
        assert!(result["error"]["errMsg"].as_str().unwrap().len() < 256);
    }
}

struct MaximumPayload(bool);
impl ApiDeliveryProvider for MaximumPayload {
    fn claim(&self, _: u64, _: &str) -> ApiDeliveryOutcome {
        // The two JSON quotes make this exactly the accepted payload cap.
        let payload = Value::String("x".repeat(MAX_API_DELIVERY_BYTES - 2));
        if self.0 {
            ApiDeliveryOutcome::Success(payload)
        } else {
            ApiDeliveryOutcome::Failure(payload)
        }
    }
}

#[test]
fn api_delivery_payload_boundary_leaves_fixed_envelope_capacity() {
    for (success, prefix) in [
        (true, "{\"status\":\"success\",\"result\":"),
        (false, "{\"status\":\"failure\",\"error\":"),
    ] {
        let encoded = invoke_api_delivery_provider(&MaximumPayload(success), 1, "ticket");
        assert!(encoded.starts_with(prefix));
        assert_eq!(encoded.len(), MAX_API_DELIVERY_BYTES + prefix.len() + 1);
        assert!(encoded.ends_with("\"}"));
    }
}

struct ProbeSlot(Weak<ApiDeliveryProviderSlot>);
impl ApiDeliveryProvider for ProbeSlot {
    fn claim(&self, _: u64, _: &str) -> ApiDeliveryOutcome {
        let slot = self.0.upgrade().unwrap();
        let unlocked = slot.0.try_lock().is_ok();
        ApiDeliveryOutcome::Success(Value::Bool(unlocked))
    }
}

#[test]
fn api_delivery_slot_installs_once_and_releases_lock_before_provider() {
    let slot = Arc::new(ApiDeliveryProviderSlot::default());
    assert_eq!(response(slot.claim_json(1, "ticket"))["status"], "failure");
    slot.install(Arc::new(ProbeSlot(Arc::downgrade(&slot))))
        .unwrap();
    assert!(slot
        .install(Arc::new(CountClaims(AtomicUsize::new(0))))
        .is_err());
    assert_eq!(
        response(slot.claim_json(1, "ticket")),
        serde_json::json!({"status":"success","result":true})
    );
}

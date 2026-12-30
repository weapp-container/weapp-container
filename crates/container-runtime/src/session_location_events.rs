use super::*;

impl Session {
    /// Report whether the current provider is delivering location updates.
    pub fn location_updates_active(&self) -> bool {
        self.provider.location_updates_active()
    }

    /// Deliver one location sample to registered `wx.onLocationChange` listeners.
    pub fn notify_location_change(&mut self, location: Value) -> Result<BridgeBatch, BridgeError> {
        self.with_engine_batch_turn(None, |session| {
            if session.effective_capability("wx.onLocationChange") == CapabilitySupport::Unsupported
            {
                return Err(BridgeError::new(
                    BridgeErrorCode::UnsupportedCapability,
                    "wx.onLocationChange is unsupported on this session",
                ));
            }
            session.sync_engine_storage()?;
            session.call_engine(
                CallTarget::Global {
                    name: "__container_dispatch_location_change".into(),
                },
                vec![location.clone()],
            )?;
            let mut messages = vec![BridgeEnvelope::event(
                session.config.session_id.clone(),
                op::EVENT_BATCH,
                json!({"source": "host", "locationChange": location}),
            )];
            session.append_engine_effects(&mut messages)?;
            Ok(BridgeBatch::new(messages))
        })
    }
}

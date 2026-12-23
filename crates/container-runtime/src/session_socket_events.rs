use super::*;

impl Session {
    /// Deliver one development WebSocket event to the matching SocketTask.
    pub fn deliver_socket_event(&mut self, event: Value) -> Result<BridgeBatch, BridgeError> {
        self.with_engine_batch_turn(None, |session| {
            session.call_engine(
                CallTarget::Global {
                    name: "__container_deliver_socket_event".into(),
                },
                vec![event],
            )?;
            let mut messages = Vec::new();
            session.append_engine_effects(&mut messages)?;
            session.append_host_completions(&mut messages);
            Ok(BridgeBatch::new(messages))
        })
    }
}

use super::*;

impl Active {
    pub(super) fn game_input(&mut self, events: &[Value]) -> Result<(), SdkError> {
        if !self.session.is_current_frame_presented() || self.session.view().last_frame_id.is_none()
        {
            return Err(SdkError::new(
                "ERR_CANCELLED",
                "game input requires a presented frame",
            ));
        }
        for event in events {
            let kind = match event.get("type").and_then(Value::as_str) {
                Some(kind @ ("touchstart" | "touchmove" | "touchend" | "touchcancel")) => kind,
                // Native views also emit a synthesized page tap after touchend.
                // The game already consumed the underlying contact sequence.
                _ => continue,
            };
            let points = |key: &str| -> Result<Vec<Value>, SdkError> {
                let contacts = event
                    .get(key)
                    .and_then(Value::as_array)
                    .ok_or_else(|| SdkError::invalid(format!("game input requires {key}")))?;
                contacts
                    .iter()
                    .map(|contact| {
                        let coordinate = |position: &str, page: &str| {
                            contact
                                .get(position)
                                .or_else(|| contact.get(page))
                                .and_then(Value::as_f64)
                                .ok_or_else(|| {
                                    SdkError::invalid(format!("game contact requires {position}"))
                                })
                        };
                        let x = coordinate("clientX", "x")?;
                        let y = coordinate("clientY", "y")?;
                        let identifier = contact
                            .get("identifier")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| {
                                SdkError::invalid("game contact requires an identifier")
                            })?;
                        Ok(json!({"identifier":identifier,"x":x,"y":y,
                        "pageX":contact.get("pageX").and_then(Value::as_f64).unwrap_or(x),
                        "pageY":contact.get("pageY").and_then(Value::as_f64).unwrap_or(y)}))
                    })
                    .collect()
            };
            let mut payload = json!({"type":kind,"touches":points("touches")?,"changedTouches":points("changedTouches")?});
            if let Some(time) = event.get("timeStamp") {
                payload["timestampMs"] = time.clone();
            }
            self.dispatch(op::GAME_EVENT, payload)?;
        }
        Ok(())
    }
}

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimerKind {
    Timeout,
    Interval,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct TimerId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerEntry {
    pub id: TimerId,
    pub kind: TimerKind,
    /// Absolute Unix-epoch nanoseconds, supplied by the host clock.
    #[serde(rename = "dueNs")]
    pub due_ns: u64,
    /// The original delay. Interval timers use it for their next deadline.
    #[serde(rename = "delayMs")]
    pub delay_ms: u64,
    #[serde(
        rename = "callbackId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub callback_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerFired {
    pub id: TimerId,
    pub kind: TimerKind,
    #[serde(rename = "firedNs")]
    pub fired_ns: u64,
    #[serde(
        rename = "callbackId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub callback_id: Option<String>,
}

/// Deterministic host-clock scheduler used by setTimeout/setInterval.
///
/// The scheduler never spawns a Rust thread. Hosts call [`TimerScheduler::poll`]
/// from their event loop and dispatch the returned batch to the selected JS
/// engine. This keeps timers cancellable and avoids one native thread per JS
/// callback across all six host families.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimerScheduler {
    next_id: u64,
    entries: BTreeMap<TimerId, TimerEntry>,
}

impl TimerScheduler {
    pub fn pending(&self) -> usize {
        self.entries.len()
    }

    pub fn is_pending(&self, id: TimerId) -> bool {
        self.entries.contains_key(&id)
    }

    pub fn entries(&self) -> impl Iterator<Item = &TimerEntry> {
        self.entries.values()
    }

    pub fn schedule_timeout(
        &mut self,
        delay_ms: u64,
        now_ns: u64,
        callback_id: Option<String>,
    ) -> TimerId {
        self.schedule(TimerKind::Timeout, delay_ms, now_ns, callback_id)
    }

    pub fn schedule_interval(
        &mut self,
        delay_ms: u64,
        now_ns: u64,
        callback_id: Option<String>,
    ) -> TimerId {
        self.schedule(TimerKind::Interval, delay_ms, now_ns, callback_id)
    }

    pub fn schedule(
        &mut self,
        kind: TimerKind,
        delay_ms: u64,
        now_ns: u64,
        callback_id: Option<String>,
    ) -> TimerId {
        self.next_id = self.next_id.saturating_add(1).max(1);
        let id = TimerId(self.next_id);
        let due_ns = now_ns.saturating_add(delay_ms.saturating_mul(1_000_000));
        self.entries.insert(
            id,
            TimerEntry {
                id,
                kind,
                due_ns,
                delay_ms,
                callback_id,
            },
        );
        id
    }

    pub fn cancel(&mut self, id: TimerId) -> bool {
        self.entries.remove(&id).is_some()
    }

    pub fn clear(&mut self) -> usize {
        let count = self.entries.len();
        self.entries.clear();
        count
    }

    /// Poll due timers in deadline/id order. One interval firing is produced
    /// per poll; the next interval deadline is based on the observed clock so
    /// a stalled host cannot enqueue an unbounded catch-up burst.
    pub fn poll(&mut self, now_ns: u64) -> Vec<TimerFired> {
        let mut due: Vec<TimerEntry> = self
            .entries
            .values()
            .filter(|entry| entry.due_ns <= now_ns)
            .cloned()
            .collect();
        due.sort_by_key(|entry| (entry.due_ns, entry.id));
        let mut fired = Vec::with_capacity(due.len());
        for entry in due {
            match entry.kind {
                TimerKind::Timeout => {
                    self.entries.remove(&entry.id);
                }
                TimerKind::Interval => {
                    if let Some(current) = self.entries.get_mut(&entry.id) {
                        let interval_ns = entry.delay_ms.saturating_mul(1_000_000);
                        // A zero-delay interval must still make progress when
                        // a host polls repeatedly at the same timestamp.
                        let interval_ns = interval_ns.max(1);
                        current.due_ns = now_ns.saturating_add(interval_ns);
                    }
                }
            }
            fired.push(TimerFired {
                id: entry.id,
                kind: entry.kind,
                fired_ns: now_ns,
                callback_id: entry.callback_id,
            });
        }
        fired
    }
}

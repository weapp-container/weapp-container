use super::*;

#[derive(Clone, Debug, Default)]
pub struct ContainerRuntime {
    lifecycle: LifecycleController,
    pages: PageStack,
    events: Vec<RuntimeEvent>,
    storage: MemoryStorage,
    timers: TimerScheduler,
}

impl ContainerRuntime {
    pub fn lifecycle(&self) -> &LifecycleController {
        &self.lifecycle
    }
    pub fn pages(&self) -> &PageStack {
        &self.pages
    }
    pub fn pages_mut(&mut self) -> &mut PageStack {
        &mut self.pages
    }
    pub fn drain_events(&mut self) -> Vec<RuntimeEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn storage(&self) -> &MemoryStorage {
        &self.storage
    }

    pub fn storage_mut(&mut self) -> &mut MemoryStorage {
        &mut self.storage
    }

    /// Commit storage and publish its ordered events only after every
    /// operation passes validation. Legacy wrappers retain their event shapes.
    pub fn apply_storage_transaction(
        &mut self,
        operations: Vec<StorageMutation>,
    ) -> Result<StorageCommit, RuntimeError> {
        let commit = self.storage.apply_transaction(operations)?;
        self.events
            .extend(commit.receipts.iter().map(|receipt| match receipt {
                StorageReceipt::Set { key, .. } => RuntimeEvent::StorageChanged {
                    operation: StorageOperation::Set,
                    key: Some(key.clone()),
                },
                StorageReceipt::Remove { key, .. } => RuntimeEvent::StorageChanged {
                    operation: StorageOperation::Remove,
                    key: Some(key.clone()),
                },
                StorageReceipt::Clear { .. } => RuntimeEvent::StorageChanged {
                    operation: StorageOperation::Clear,
                    key: None,
                },
            }));
        Ok(commit)
    }

    pub fn timers(&self) -> &TimerScheduler {
        &self.timers
    }

    pub fn timers_mut(&mut self) -> &mut TimerScheduler {
        &mut self.timers
    }

    pub fn set_storage(
        &mut self,
        key: impl Into<String>,
        value: Value,
    ) -> Result<Option<Value>, RuntimeError> {
        let key = key.into();
        let previous = self.storage.set(key.clone(), value)?;
        self.events.push(RuntimeEvent::StorageChanged {
            operation: StorageOperation::Set,
            key: Some(key),
        });
        Ok(previous)
    }

    pub fn set_storage_undefined(&mut self, key: impl Into<String>) -> Result<(), RuntimeError> {
        let key = key.into();
        self.storage.set_undefined(key.clone())?;
        self.events.push(RuntimeEvent::StorageChanged {
            operation: StorageOperation::Set,
            key: Some(key),
        });
        Ok(())
    }

    pub fn remove_storage(&mut self, key: &str) -> Option<Value> {
        let value = self.storage.remove(key);
        self.events.push(RuntimeEvent::StorageChanged {
            operation: StorageOperation::Remove,
            key: Some(key.to_string()),
        });
        value
    }

    pub fn clear_storage(&mut self) -> usize {
        let count = self.storage.clear();
        self.events.push(RuntimeEvent::StorageChanged {
            operation: StorageOperation::Clear,
            key: None,
        });
        count
    }

    pub fn schedule_timer(
        &mut self,
        kind: TimerKind,
        delay_ms: u64,
        now_ns: u64,
        callback_id: Option<String>,
    ) -> TimerId {
        let id = self.timers.schedule(kind, delay_ms, now_ns, callback_id);
        self.events
            .push(RuntimeEvent::TimerScheduled { id, kind, delay_ms });
        id
    }

    pub fn cancel_timer(&mut self, id: TimerId) -> bool {
        let cancelled = self.timers.cancel(id);
        if cancelled {
            self.events.push(RuntimeEvent::TimerCancelled { id });
        }
        cancelled
    }

    pub fn poll_timers(&mut self, now_ns: u64) -> Vec<TimerFired> {
        let timers = self.timers.poll(now_ns);
        if !timers.is_empty() {
            self.events.push(RuntimeEvent::TimersFired {
                timers: timers.clone(),
            });
        }
        timers
    }

    pub fn dispatch_lifecycle(
        &mut self,
        event: LifecycleEvent,
    ) -> Result<LifecycleState, RuntimeError> {
        let state = self.lifecycle.dispatch(event)?;
        self.events.push(RuntimeEvent::Lifecycle {
            event,
            state,
            sequence: self.lifecycle.sequence(),
        });
        Ok(state)
    }

    pub fn push_page(&mut self, path: impl Into<String>) -> Result<PageId, RuntimeError> {
        let (id, event) = self.pages.push(path)?;
        self.events.push(RuntimeEvent::Page(event));
        Ok(id)
    }

    pub fn pop_page(&mut self) -> Result<PageEntry, RuntimeError> {
        let (page, event) = self.pages.pop()?;
        self.events.push(RuntimeEvent::Page(event));
        Ok(page)
    }

    pub fn replace_page(&mut self, path: impl Into<String>) -> Result<PageId, RuntimeError> {
        let (id, event) = self.pages.replace(path)?;
        self.events.push(RuntimeEvent::Page(event));
        Ok(id)
    }

    pub fn set_navigation_bar_title(
        &mut self,
        page_id: PageId,
        title: impl Into<String>,
    ) -> Result<(), RuntimeError> {
        self.pages.set_navigation_bar_title(page_id, title)?;
        Ok(())
    }

    pub fn apply_data_patch_batch(
        &mut self,
        batch: &DataPatchBatch,
    ) -> Result<usize, RuntimeError> {
        let changed = self.pages.apply_data_batch(batch.page_id, batch)?;
        self.events.push(RuntimeEvent::DataPatched {
            page_id: batch.page_id,
            changed,
        });
        Ok(changed)
    }

    pub fn set_data(&mut self, patches: Vec<DataPatch>) -> Result<usize, RuntimeError> {
        let page_id = self.pages.current().ok_or(RuntimeError::NoCurrentPage)?.id;
        self.apply_data_patch_batch(&DataPatchBatch { page_id, patches })
    }
}

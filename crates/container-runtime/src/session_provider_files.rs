use super::*;

impl Session {
    /// Read one file from the active host provider.
    pub fn provider_file(&self, path: &str) -> Option<Vec<u8>> {
        self.provider.provider_file(path)
    }

    /// Store one file in the active host provider and refresh the engine snapshot.
    pub fn store_provider_file(&mut self, path: &str, bytes: Vec<u8>) -> Result<(), ProviderError> {
        self.provider.store_provider_file(path, bytes)?;
        self.invalidate_engine_host_environment();
        Ok(())
    }
}

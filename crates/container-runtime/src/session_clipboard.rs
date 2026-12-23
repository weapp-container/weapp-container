use super::*;

impl Session {
    /// Text currently returned by `wx.getClipboardData`.
    pub fn clipboard_text(&self) -> String {
        self.provider.clipboard_text()
    }

    /// Replace the text returned by `wx.getClipboardData`.
    pub fn replace_clipboard(&mut self, text: String) -> Result<(), BridgeError> {
        self.provider
            .replace_clipboard(text)
            .map_err(provider_bridge_error)
    }
}

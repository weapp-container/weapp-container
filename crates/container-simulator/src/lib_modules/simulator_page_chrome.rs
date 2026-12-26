impl Simulator {
    /// Host chrome for the current mini-program page. Games have no page chrome.
    pub fn page_chrome_state(&self) -> Option<Value> {
        if self.manifest().is_game() {
            return None;
        }
        let chrome = self
            .host
            .session()?
            .page_chrome_with_tab_icons()
            .ok()
            .flatten()?;
        serde_json::to_value(chrome).ok()
    }
}

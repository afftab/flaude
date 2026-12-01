//! Transient notices (config problems), shown as a pill and hidden again after a while.

use super::platform::defer_after;
use super::{Controller, with_controller};
use std::time::Duration;

/// How long a notice stays up.
const NOTICE_SECONDS: u64 = 8;

impl Controller {
    /// Show `text` and hide it again unless a newer notice replaced it.
    pub fn show_notice(&self, text: &str) {
        tracing::warn!("{text}");
        self.window.show_notice(text);
        let generation = self.notice_generation.get() + 1;
        self.notice_generation.set(generation);
        defer_after(Duration::from_secs(NOTICE_SECONDS), move || {
            with_controller(|controller| controller.hide_notice_if_current(generation));
        });
    }

    fn hide_notice_if_current(&self, generation: u64) {
        if self.notice_generation.get() == generation {
            self.window.hide_notice();
        }
    }
}

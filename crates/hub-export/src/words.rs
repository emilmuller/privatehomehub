//! What people read about an export, the same in every app.

use hub_words::{many, size};

use crate::{Outcome, Part, Progress};

impl Progress {
    /// Files take the most time by far, so only they count.
    pub fn share(&self) -> Option<f32> {
        (self.part == Part::Files && self.all > 0).then(|| (self.done as f64 / self.all as f64) as f32)
    }

    pub fn in_words(&self) -> String {
        match self.part {
            Part::Calendars => "Saving calendars".into(),
            Part::Data => "Saving lists, projects and other data".into(),
            Part::Posts => "Saving posts".into(),
            Part::Wiki => "Saving the wiki".into(),
            Part::Assistant => "Saving chats with the assistant".into(),
            Part::Messages => "Saving messages".into(),
            Part::Files => format!("{} remaining", size(self.all.saturating_sub(self.done) as i64)),
        }
    }
}

impl Outcome {
    pub fn in_words(&self) -> String {
        format!("{} saved", many(self.files, "file", "files"))
    }
}

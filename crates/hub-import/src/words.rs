//! What people read about an import, the same in every app.

use hub_words::{listed, many};

use crate::{Choices, Count, Data, Found, Outcome, Progress, State};

impl Found {
    /// Whether anything is left to import once somebody has chosen.
    pub fn has_something(&self, choices: &Choices) -> bool {
        let things = &self.things;
        (!choices.without_photos && !things.photos.is_empty())
            || things.calendars.iter().any(|calendar| choices.has_calendar(calendar))
            || things.chats.iter().any(|chat| choices.has_chat(chat))
            || things.data.iter().any(|data| !choices.without_data.contains(&data.name))
            || (!choices.without_files && !things.files.is_empty())
            || (!choices.without_wiki && !things.wiki.is_empty())
            || (!choices.without_assistant && !things.assistant.is_empty())
            || (!choices.without_tasks && !things.tasks.is_empty())
            || (!choices.without_mail && !things.mail.is_empty())
            || (choices.with_posts && !things.posts.is_empty())
    }
}

impl Data {
    /// How many there are of what people know, and how many other things.
    pub fn in_words(&self) -> String {
        const KNOWN: [(&str, &str, &str); 7] = [
            ("person", "person", "people"),
            ("organization", "organization", "organizations"),
            ("event", "event", "events"),
            ("calendar", "calendar", "calendars"),
            ("list", "list", "lists"),
            ("project", "project", "projects"),
            ("place", "place", "places"),
        ];
        let known = KNOWN.map(|(kind, one, more)| (self.kinds.get(kind).copied().unwrap_or_default(), one, more));
        let is_other = |kind: &str| !KNOWN.iter().any(|(known, ..)| *known == kind);
        let others = self.kinds.iter().filter(|(kind, _)| is_other(kind)).map(|(_, count)| count).sum();
        let all = known.into_iter().chain([(others, "other entry", "other entries")]);
        counted(all).unwrap_or_else(|| "Settings and tables".into())
    }
}

impl Progress {
    /// Photos take the most time by far, so everything else hardly counts next to them.
    pub fn share(&self) -> f32 {
        let parts = [(self.photos, 100), (self.files, 100), (self.calendars, 20), (self.messages, 1)];
        let add = |(done, of), (count, weight): (Count, usize)| (done + count.done * weight, of + count.of * weight);
        let (done, of) = parts.into_iter().fold((0, 0), add);
        done as f32 / of.max(1) as f32
    }

    pub fn in_words(&self) -> String {
        if self.state == State::Waiting {
            return "Can't connect to your hub. The import will continue automatically".into();
        }
        let parts = [
            (self.messages, "message", "messages"),
            (self.photos, "photo or video", "photos and videos"),
            (self.files, "file", "files"),
        ];
        match parts.into_iter().find(|(count, ..)| count.done < count.of) {
            Some((count, one, more)) => format!("{} remaining", many(count.of - count.done, one, more)),
            None => "Finishing up".into(),
        }
    }
}

impl Outcome {
    pub fn in_words(&self) -> String {
        let counts = [
            (self.photos, "photo or video", "photos and videos"),
            (self.events, "new event", "new events"),
            (self.messages, "old message", "old messages"),
            (self.files, "other file", "other files"),
            (self.entries, "new entry in lists and other data", "new entries in lists and other data"),
            (self.pages, "new wiki page", "new wiki pages"),
            (self.assistant, "chat with the assistant", "chats with the assistant"),
            (self.tasks, "scheduled task (paused)", "scheduled tasks (paused)"),
            (self.mail, "label, rule or template for email", "labels, rules and templates for email"),
            (self.posts, "post", "posts"),
        ];
        counted(counts).unwrap_or_else(|| "No new items. Everything was already imported".into())
    }
}

/// None if there is none of anything.
fn counted(counts: impl IntoIterator<Item = (usize, &'static str, &'static str)>) -> Option<String> {
    let some = counts.into_iter().filter(|(count, ..)| *count > 0);
    let parts: Vec<_> = some.map(|(count, one, more)| many(count, one, more)).collect();
    (!parts.is_empty()).then(|| listed(parts))
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::Audience;

    use super::*;

    #[test]
    fn says_what_is_left_and_what_came_of_it() {
        let mut progress = Progress { messages: Count { done: 1, of: 2 }, ..Progress::default() };
        progress.photos = Count { done: 10, of: 1210 };
        assert_eq!(progress.in_words(), "1 message remaining");
        progress.messages.done = 2;
        assert_eq!(progress.in_words(), "1,200 photos and videos remaining");
        assert!(progress.share() < 0.01);
        let outcome = Outcome { photos: 1, events: 2, posts: 3, ..Outcome::default() };
        assert_eq!(outcome.in_words(), "1 photo or video, 2 new events and 3 posts");
        assert_eq!(Outcome::default().in_words(), "No new items. Everything was already imported");
    }

    #[test]
    fn what_people_know_has_a_name() {
        let kinds = |all: &[(&str, usize)]| all.iter().map(|(kind, count)| ((*kind).to_owned(), *count)).collect();
        let data = |all| Data { name: "Bob".into(), audience: Audience::Private, kinds: kinds(all), file: 0 };
        let some = data(&[("event", 2), ("person", 4), ("organization", 1), ("recipe", 1)]);
        assert_eq!(some.in_words(), "4 people, 1 organization, 2 events and 1 other entry");
        assert_eq!(data(&[]).in_words(), "Settings and tables");
    }
}

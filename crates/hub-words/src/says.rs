//! What a notification says. Other people may be looking at the screen, or find the list later. So each of them [`Says`]
//! what it is about in three ways, and the person chooses how much of it there is to read.

use serde::{Deserialize, Serialize};

/// What a nudge is about. People can turn each of them off on a computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum About {
    Messages,
    /// Mail that somebody wrote to them, or that asks something of them.
    Mail,
    Reminders,
    Assistant,
    /// What needs somebody today, or soon stops the hub from working.
    Attention,
    /// Another home connected with this one, or ended that.
    Homes,
    /// What somebody wants to tell everybody, and what people say about that or about a photo.
    Posts,
    /// The app itself. Hardly ever, and always.
    App,
    /// Smoke, gas, water and the alarm of the house. Always, too.
    Danger,
}

impl About {
    /// The key of the app that it belongs to. Everything else comes from the hub itself.
    pub fn app(self) -> Option<&'static str> {
        match self {
            Self::Messages => Some("messages"),
            Self::Mail => Some("mail"),
            Self::Reminders => Some("calendar"),
            Self::Assistant => Some("assistant"),
            Self::Posts => Some("posts"),
            Self::Attention | Self::Homes | Self::App | Self::Danger => None,
        }
    }
}

/// How much of what comes in can be read on the screen, by anybody who is near it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reveals {
    /// That there is something.
    Nothing,
    /// Also who it is from.
    #[default]
    Name,
    Everything,
}

/// What a nudge says, for each way to choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Says {
    pub everything: Line,
    /// Without anything that somebody wrote, and without what is only for this person.
    pub name: Line,
    /// Also without who it is from.
    pub nothing: Line,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub title: String,
    /// They may be read much later, so they say when something is and not how long that takes.
    pub words: String,
}

pub fn line(title: impl Into<String>, words: impl Into<String>) -> Line {
    Line { title: title.into(), words: words.into() }
}

impl Says {
    /// Something that somebody wrote. `what` is the kind of thing it is, such as "New message".
    pub fn from(name: impl Into<String>, words: impl Into<String>, what: &'static str) -> Self {
        let name = name.into();
        Self { everything: line(name.clone(), words), name: line(name, what), nothing: line(what, "") }
    }

    /// Nothing that other people should not read, such as what the app says about itself.
    pub fn openly(title: impl Into<String>, words: impl Into<String>) -> Self {
        let line = line(title, words);
        Self { everything: line.clone(), name: line.clone(), nothing: line }
    }

    pub fn line(&self, reveals: Reveals) -> &Line {
        match reveals {
            Reveals::Everything => &self.everything,
            Reveals::Name => &self.name,
            Reveals::Nothing => &self.nothing,
        }
    }
}

/// One for all of a kind, the newest first: who they are from, or what they say if all are from the same.
pub fn together<'a>(about: About, all: impl Iterator<Item = &'a Says>, reveals: Reveals) -> Line {
    if reveals == Reveals::Nothing {
        let title = match about {
            About::Mail => "New mail",
            About::Posts => "New posts and comments",
            _ => "New messages",
        };
        return line(title, "");
    }
    let (mut from, mut words): (Vec<&str>, Vec<&str>) = Default::default();
    for says in all {
        let line = says.line(reveals);
        if !from.contains(&line.title.as_str()) {
            from.push(&line.title);
        }
        if !words.contains(&line.words.as_str()) {
            words.push(&line.words);
        }
    }
    let title = match (about, from.as_slice()) {
        (_, [one]) => (*one).to_owned(),
        (About::Messages, from) => format!("New messages in {} chats", from.len()),
        (About::Mail, from) => format!("New mail from {} people", from.len()),
        (About::Posts, _) => "New from family and friends".into(),
        (_, from) => format!("{} updates from your assistant", from.len()),
    };
    let body = match from.as_slice() {
        [_] => words.join("\n"),
        // Those say what happened, and do not only name a chat.
        from if about == About::Posts => from.join("\n"),
        from => from.join(", "),
    };
    line(title, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_near_the_screen_reads_more_than_was_chosen() {
        let kari = Says::from("Kari", "Do not tell Bob", "New message");
        let emma = Says::from("Emma", "The surprise is on Friday", "New message");
        assert_eq!(*kari.line(Reveals::default()), line("Kari", "New message"));
        assert_eq!(*kari.line(Reveals::Nothing), line("New message", ""));

        let both = |reveals| together(About::Messages, [&emma, &kari].into_iter(), reveals);
        assert_eq!(both(Reveals::Everything), line("New messages in 2 chats", "Emma, Kari"));
        assert_eq!(both(Reveals::Name), line("New messages in 2 chats", "Emma, Kari"));
        assert_eq!(both(Reveals::Nothing), line("New messages", ""));

        let mails = [Says::from("Emma", "One", "New mail"), Says::from("Emma", "Two", "New mail")];
        let mails = |reveals| together(About::Mail, mails.iter(), reveals);
        assert_eq!(mails(Reveals::Everything), line("Emma", "One\nTwo"));
        assert_eq!(mails(Reveals::Name), line("Emma", "New mail"));
    }
}

//! What the assistant asks before it goes on, what somebody has to know for the answer, and how they can say yes.

use hub_protocol::ai::{Answer, SignIn, TheirPart, WaitsFor};
use hub_words::{or, sentence};

use super::code::Code;

/// With this, the assistant asks for a yes to one step on the web page that it has open.
pub const CONFIRMS: &str = "browser_confirm";

/// What would happen after a yes, in the form that is the easiest to read.
#[derive(Debug, Clone, PartialEq)]
pub enum Details {
    /// Words that belong to somebody else or go out to them, such as an email.
    Letter(Letter),
    /// Sentences and lists.
    Words(String),
    Code(Code),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Letter {
    /// Who and what about, such as `To` and `anna@example.com`.
    pub head: Vec<(String, String)>,
    pub text: String,
}

impl Details {
    /// `tool` is what the assistant wants to use. None if the question says it all.
    pub fn of(tool: &str, details: &str) -> Option<Self> {
        if details.trim().is_empty() {
            return None;
        }
        Some(match tool {
            "send_mail" | "answer_invitation" | CONFIRMS => Self::Letter(Letter::of(details)),
            _ => match Code::asked(tool, details) {
                Code { language: None, .. } => Self::Words(details.trim().to_owned()),
                code => Self::Code(code),
            },
        })
    }
}

impl Letter {
    fn of(whole: &str) -> Self {
        let (head, text) = whole.split_once("\n\n").unwrap_or(("", whole));
        let head = head.lines().filter_map(|line| line.split_once(": "));
        Self { head: head.map(|(name, what)| (name.into(), what.into())).collect(), text: text.trim_end().into() }
    }
}

/// How somebody can say yes, on the buttons for it. The first is for this one time, and the others count for longer. None
/// for a child, if that is up to somebody else.
/// `is_task` if the conversation is one of a task: each time that it does its work is a conversation of its own.
pub fn ways_to_allow(waits_for: &WaitsFor, is_task: bool) -> Vec<(String, Answer)> {
    let WaitsFor::Approval { can_repeat, can_always, always, .. } = waits_for else { return Vec::new() };
    if !waits_for.decided_by().is_empty() {
        return Vec::new();
    }
    let mut ways = vec![("Allow".to_owned(), Answer::AllowOnce)];
    if *can_repeat {
        let words = if is_task { "Allow for this task" } else { "Allow in this chat" };
        ways.push((words.into(), Answer::AllowInConversation));
    }
    if *can_always {
        let words = always.as_ref().map_or("Always allow".into(), |what| format!("Always allow {what}"));
        ways.push((words, Answer::AllowAlways));
    }
    ways
}

/// On the button for a no. Whoever can't say yes only changes their mind.
pub fn refusal(waits_for: &WaitsFor) -> &'static str {
    if waits_for.decided_by().is_empty() { "Don't allow" } else { "Cancel request" }
}

/// What somebody has to know before they go on themselves, in a line below the question.
pub fn note(waits_for: &WaitsFor) -> Option<String> {
    const THEN: &str = "Your assistant continues once you're signed in.";
    match waits_for {
        WaitsFor::TakeOver { site, .. } => {
            Some(format!("Your assistant can't see the page on {site} until you're done."))
        }
        WaitsFor::Connect { reason: Some(reason), .. } => Some(format!("{} {THEN}", sentence(reason))),
        WaitsFor::Connect { reason: None, .. } => Some(THEN.into()),
        _ => match waits_for.decided_by() {
            [] => None,
            [one] => Some(format!("Only {one} can allow this. {one} gets a notification.")),
            all => Some(format!("Only {} can allow this. They get a notification.", or(all).unwrap_or_default())),
        },
    }
}

/// What a line of [`before_sign_in`] is about, for the picture beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fact {
    /// They have to look closely at whose website it is.
    Address,
    /// What they enter is only for them.
    Secrets,
    Passkey,
    Approval,
    /// Somebody else checks who they are.
    Checks,
    /// Somebody outside of the home reads the pages.
    ReadOutside,
    ReadAtHome,
}

/// What somebody should know before they sign in: what they have to do, where that is and who reads the pages. `has_home`
/// if there is an AI at home that could read them instead.
pub fn before_sign_in(sign_in: &SignIn, has_home: bool) -> Vec<(Fact, String)> {
    let mut facts = Vec::new();
    if sign_in.site.is_empty() {
        let words = "You haven't used this website with your assistant before. Enter the address that you always use, and \
                     not one from the message.";
        facts.push((Fact::Address, words.into()));
    } else if sign_in.is_new {
        let words = format!(
            "You haven't used this website with your assistant before. Check that this is the right address: {}",
            sign_in.host()
        );
        facts.push((Fact::Address, words));
    }
    let (fact, words) = match sign_in.their_part {
        TheirPart::All => (
            Fact::Secrets,
            "You sign in yourself. Your hub remembers the steps for next time, but not your password or codes.",
        ),
        TheirPart::Secrets => (
            Fact::Secrets,
            "Your hub repeats the steps from last time. You do the rest, such as entering a password or code.",
        ),
        TheirPart::Passkey => {
            (Fact::Passkey, "Your hub repeats the steps from last time. You confirm with your passkey.")
        }
        TheirPart::Approval => (
            Fact::Approval,
            "Your hub repeats the steps from last time. You may have to approve it, such as in an app on your phone.",
        ),
    };
    facts.push((fact, words.into()));
    if !sign_in.through.is_empty() {
        let words = format!("The website uses {} to check who you are.", sign_in.through.join(" and "));
        facts.push((Fact::Checks, words));
    }
    facts.push(match &sign_in.reader {
        Some(who) => {
            let words = format!("{who} reads the pages that your assistant opens there.");
            let how = "To use an AI at home instead, go to Settings > Connections.";
            (Fact::ReadOutside, if has_home { format!("{words} {how}") } else { words })
        }
        None => (Fact::ReadAtHome, "An AI at home reads the pages, so they don't leave your home.".into()),
    });
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approval(can_repeat: bool, can_always: bool, always: Option<&str>) -> WaitsFor {
        WaitsFor::Approval {
            question: "Send this email?".into(),
            details: String::new(),
            preview: None,
            code: String::new(),
            can_always,
            always: always.map(str::to_owned),
            can_repeat,
            look: None,
            decided_by: vec![],
        }
    }

    #[test]
    fn an_email_reads_like_one() {
        let whole = "To: anna@example.com\nSubject: Lunch\n\nHi Anna,\n\nTuesday at 12?\n";
        let Some(Details::Letter(letter)) = Details::of("send_mail", whole) else { panic!() };
        let head = [("To", "anna@example.com"), ("Subject", "Lunch")].map(|(name, what)| (name.into(), what.into()));
        assert_eq!(letter, Letter { head: head.into(), text: "Hi Anna,\n\nTuesday at 12?".into() });
    }

    #[test]
    fn code_is_told_from_words() {
        assert!(matches!(Details::of("run_command", "ls -la"), Some(Details::Code(_))));
        assert_eq!(
            Details::of("remind", " Every Monday at 8:00 \n"),
            Some(Details::Words("Every Monday at 8:00".into()))
        );
        assert_eq!(Details::of("remind", " \n"), None);
    }

    #[test]
    fn a_yes_can_count_for_longer() {
        let words = |waits_for: WaitsFor, is_task| {
            ways_to_allow(&waits_for, is_task).into_iter().map(|(words, _)| words).collect::<Vec<_>>()
        };
        assert_eq!(words(approval(false, false, None), false), ["Allow"]);
        assert_eq!(words(approval(true, true, None), false), ["Allow", "Allow in this chat", "Always allow"]);
        let always = Some("emails to Anna");
        assert_eq!(
            words(approval(true, true, always), true),
            ["Allow", "Allow for this task", "Always allow emails to Anna"]
        );
        assert!(words(WaitsFor::TakeOver { what: String::new(), site: String::new() }, false).is_empty());
    }

    #[test]
    fn a_child_sees_who_can_say_yes() {
        let mut waits_for = approval(true, true, None);
        assert_eq!((note(&waits_for), refusal(&waits_for)), (None, "Don't allow"));
        let WaitsFor::Approval { decided_by, .. } = &mut waits_for else { unreachable!() };
        *decided_by = vec!["Anna".into(), "Emil".into()];
        assert!(ways_to_allow(&waits_for, false).is_empty());
        assert_eq!(refusal(&waits_for), "Cancel request");
        assert_eq!(note(&waits_for).unwrap(), "Only Anna or Emil can allow this. They get a notification.");
    }

    #[test]
    fn they_know_who_reads_the_pages() {
        let known =
            SignIn { site: "example.com".into(), address: "https://login.example.com/in".into(), ..SignIn::default() };
        let kinds = |sign_in: &SignIn| before_sign_in(sign_in, true).iter().map(|(fact, _)| *fact).collect::<Vec<_>>();
        assert_eq!(kinds(&known), [Fact::Secrets, Fact::ReadAtHome]);

        let new = SignIn {
            is_new: true,
            through: vec!["bankid.no".into()],
            their_part: TheirPart::Passkey,
            reader: Some("Claude".into()),
            ..known.clone()
        };
        assert_eq!(kinds(&new), [Fact::Address, Fact::Passkey, Fact::Checks, Fact::ReadOutside]);
        let facts = before_sign_in(&new, true);
        assert!(facts[0].1.ends_with("Check that this is the right address: login.example.com"), "{facts:?}");
        assert!(facts[3].1.starts_with("Claude reads the pages") && facts[3].1.contains("AI at home"), "{facts:?}");
        assert!(!before_sign_in(&new, false)[3].1.contains("AI at home"));

        // Whoever has to enter the address must not take it from the message.
        let unknown = before_sign_in(&SignIn::default(), false);
        assert!(unknown[0].1.contains("not one from the message"), "{unknown:?}");
    }
}

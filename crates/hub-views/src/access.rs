//! Who can see one thing and where it is kept: every line of the card that says so, wherever the thing is shown.

use hub_protocol::{
    Audience,
    access::{Access, Added, AppMay, AssistantMay, Kept, KeptIn, SeenByLink, SeenElsewhere, Unasked},
    homes,
    mail::MAIL,
};
use hub_words::{Region, and, capital};
use jiff::ZonedDateTime;

use crate::{ai_sees::with_provider, audience::Everyone};

/// One line. The icon of the assistant stands for what is about it.
pub type Line = (&'static str, String);

/// Everything there is to say beyond who at home can see it, each in one sentence.
pub fn lines(access: &Access, everyone: &Everyone, now: &ZonedDateTime, region: &Region) -> Vec<Line> {
    let why_stays = access.shared_as.as_ref().and_then(|shared| shared.why_stays.as_ref());
    let mut lines: Vec<Line> = why_stays.map(|why| ("person", format!("{why}."))).into_iter().collect();
    lines.push(("homes", other_homes(access, everyone)));
    lines.extend(access.links.iter().map(|link| ("link", by_link(link))));
    if let Some(may) = &access.assistant {
        lines.push(("assistant", assistant(may)));
        lines.extend(may.unasked.as_ref().map(|looks| ("photos", unasked(looks))));
    }
    lines.extend(apps(&access.apps).map(|words| ("puzzle", words)));
    lines.push(("server", kept_at(&access.kept.place)));
    if access.which.source == MAIL {
        lines.push(("mail", "Also stored by your email provider.".into()));
    }
    lines.push(("archive", backups(&access.kept)));
    lines.extend(access.added.as_ref().map(|added| ("clock", added_by(added, everyone, now, region))));
    lines
}

fn other_homes(access: &Access, everyone: &Everyone) -> String {
    if access.homes.is_empty() {
        return match access.shared_as.as_ref().and_then(|shared| shared.why_not.as_deref()) {
            Some(why_not) if access.audience == Audience::Home => format!("Not visible to other homes. {why_not}."),
            _ => "Not visible to other homes.".into(),
        };
    }
    // One line for each way they get to it, because each ends somewhere else.
    let mut ways: Vec<(String, Vec<&str>)> = Vec::new();
    for SeenElsewhere { with, through } in &access.homes {
        let may = match with.access {
            homes::Access::Busy => "can only see that you're busy",
            homes::Access::Read => "can view it",
            homes::Access::Edit => "can edit it",
        };
        let way = match through.as_ref().map(|through| through.name.as_str()) {
            Some("") => format!("{may} as part of a post"),
            Some(name) => format!("{may}, because “{name}” is shared with them"),
            None => may.to_owned(),
        };
        let name = everyone.home(with.home);
        match ways.iter_mut().find(|(known, _)| *known == way) {
            Some((_, homes)) if homes.contains(&name) => {}
            Some((_, homes)) => homes.push(name),
            None => ways.push((way, vec![name])),
        }
    }
    let ways = ways.into_iter().filter_map(|(way, homes)| Some(format!("{} {way}.", and(&homes)?)));
    ways.collect::<Vec<_>>().join(" ")
}

fn by_link(SeenByLink { through, .. }: &SeenByLink) -> String {
    match through {
        Some(through) => format!("Anyone with the link to “{}” can view it.", through.name),
        None => "Anyone with the link can view it.".into(),
    }
}

fn assistant(may: &AssistantMay) -> String {
    match (may.can_read, and(&may.sent_to)) {
        (false, _) => "Hidden from the assistant.".into(),
        (true, None) => "The assistant can read it. Its model runs at home, so nothing is sent anywhere.".into(),
        (true, Some(providers)) => format!("The assistant can read it. What it reads is sent to {providers}."),
    }
}

/// Whether anything of it is read although nobody asks for that.
fn unasked(looks: &Unasked) -> String {
    match looks {
        Unasked::Off => "Automatic analysis of photos is off.".into(),
        Unasked::On(model) if model.at_home => format!("Analyzed automatically by {} at home.", model.name),
        Unasked::On(model) => format!("Analyzed automatically. A small copy can be sent to {}.", with_provider(model)),
    }
}

fn apps(all: &[AppMay]) -> Option<String> {
    let names = |can_write: bool| and(all.iter().filter(|app| app.can_write == can_write).map(|app| &app.name));
    let write = names(true).map(|names| format!("{names} can edit it."));
    let read = names(false).map(|names| format!("{names} can view it."));
    let words: Vec<_> = write.into_iter().chain(read).collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Where it is stored, and who could get at it there.
pub fn kept_at(place: &KeptIn) -> String {
    match place {
        KeptIn::Database => {
            "Stored in the database on your hub. Someone with full access to that computer could read it.".into()
        }
        KeptIn::Files { place: None } => "Stored on your hub as an encrypted file.".into(),
        KeptIn::Files { place: Some(place) } => format!("Stored in {place} as an encrypted file."),
        KeptIn::Devices => "End-to-end encrypted. Your hub can't read it.".into(),
    }
}

fn backups(kept: &Kept) -> String {
    match and(&kept.backups) {
        Some(places) => format!("Backed up to {places}, encrypted."),
        None => "Not backed up. No backup is set up.".into(),
    }
}

fn added_by(added: &Added, everyone: &Everyone, now: &ZonedDateTime, region: &Region) -> String {
    let by = added.by.as_ref().map(|by| if by.id == everyone.me { "you" } else { &by.name });
    let words = match (by, added.by_assistant) {
        (Some(by), true) => format!("added by the assistant for {by}"),
        (Some(by), false) => format!("added by {by}"),
        (None, true) => "added by the assistant".into(),
        (None, false) => "added".into(),
    };
    format!("{} {}.", capital(&words), region.ago(added.at, now))
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn it_says_where_what_the_assistant_reads_goes() {
        let may = |can_read, sent_to: &[&str]| AssistantMay {
            can_read,
            sent_to: sent_to.iter().map(|one| (*one).to_owned()).collect(),
            unasked: None,
        };
        assert_eq!(assistant(&may(false, &["Anthropic"])), "Hidden from the assistant.");
        assert!(assistant(&may(true, &["Anthropic", "OpenAI"])).ends_with("sent to Anthropic and OpenAI."));
        assert!(assistant(&may(true, &[])).ends_with("nothing is sent anywhere."));
    }

    #[test]
    fn apps_that_can_do_more_come_first() {
        let app = |name: &str, can_write| AppMay { id: Uuid::nil(), name: name.into(), can_write };
        assert_eq!(apps(&[]), None);
        let words = apps(&[app("Thunderbird", false), app("Claude", true), app("Obsidian", false)]).unwrap();
        assert_eq!(words, "Claude can edit it. Thunderbird and Obsidian can view it.");
    }
}

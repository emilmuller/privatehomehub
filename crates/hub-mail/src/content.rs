//! What is in a mail: who it is from, what it says, and what came with it.

use std::sync::LazyLock;

use hub_calendar::{
    hosting::{Replied, replied},
    invited::{Invited, Method, invited},
};
use hub_protocol::mail::{Kind, MailFile, Party, Unsubscribe};
use jiff::Timestamp;
use mail_parser::{AddressList, Message, MessageParser, MessagePart};
use regex_lite::Regex;
use serde::{Deserialize, Serialize};

use crate::{
    earlier,
    page::{Page, is_trap},
    text,
};

/// More of a mail than this is not kept, in bytes.
const MOST_TEXT: usize = 200_000;
/// A calendar file that is larger than this invites nobody.
const LARGEST_INVITE: usize = 1 << 20;
/// Goes up when there is more to see in a mail than before. The hub then reads again what it already has.
pub const READING: i16 = 2;
/// Nobody answers a conversation this long, and some programs repeat every mail that ever was.
const MOST_REFS: usize = 60;

#[derive(Debug, Clone)]
pub struct Content {
    /// Made up from the rest if the mail has none.
    pub message_id: String,
    pub refs: Vec<String>,
    pub from: Party,
    pub to: Vec<Party>,
    pub cc: Vec<Party>,
    pub reply_to: Vec<Party>,
    pub subject: String,
    pub at: Option<Timestamp>,
    pub text: String,
    pub quoted: String,
    pub files: Vec<MailFile>,
    pub has_page: bool,
    /// None if nobody needs it now. It can be made again from the mail.
    pub page: Option<Page>,
    /// The ids of the pictures that it shows, of those that came with it.
    pub shown: Vec<String>,
    pub is_designed: bool,
    pub unsubscribe: Option<Stop>,
    /// Whether the service of the mailbox could prove that it came from where it says (RFC 8601). None if it did not say.
    pub is_proven: Option<bool>,
    /// The site of whoever says so, or nothing if nobody checked it.
    pub checked_by: String,
    /// Whether a service brought it. Each one on the way writes that into the mail, and whoever sent it cannot prevent it.
    pub was_delivered: bool,
    /// What it most likely is, going by how it was sent.
    pub kind: Kind,
    /// A program sent it, or it went to many people, so nobody should answer it automatically.
    pub is_automatic: bool,
    pub invite: Option<Invite>,
    /// What somebody says to an invitation of the person.
    pub said: Option<Said>,
}

/// A calendar file that invites the person to something, or that has something for their calendar.
#[derive(Debug, Clone)]
pub struct Invite {
    pub file: String,
    pub says: Invited,
}

/// A calendar file that answers an invitation.
#[derive(Debug, Clone)]
pub struct Said {
    pub file: String,
    pub says: Replied,
}

/// How to tell whoever sends something to stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    /// One request to this address is enough (RFC 8058).
    Ask(String),
    /// A mail to this address, with this subject.
    Write { to: String, subject: String },
    /// Somebody has to press something on a page.
    Visit(String),
}

impl Stop {
    pub fn for_people(&self) -> Unsubscribe {
        match self {
            Self::Ask(_) | Self::Write { .. } => Unsubscribe::ByHub,
            Self::Visit(address) => Unsubscribe::OnPage { address: address.clone() },
        }
    }
}

/// PostgreSQL has no room for this one character, and names with line breaks in them only want to look like something
/// else.
fn line(text: &str) -> String {
    text.replace(['\0', '\u{202e}', '\u{202d}'], "").split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parties(list: Option<AddressList<'_>>) -> Vec<Party> {
    let mailboxes = list.into_iter().flat_map(|list| list.mailboxes());
    let party = |one: mail_parser::Mailbox<'_>| {
        let address = line(one.address()?).to_lowercase();
        let name = line(one.name().unwrap_or_default());
        // Many programs write the address twice.
        let name = if name.eq_ignore_ascii_case(&address) { String::new() } else { name };
        address.contains('@').then_some(Party::new(name, address))
    };
    mailboxes.filter_map(party).take(200).collect()
}

/// What a file that came along is called.
pub fn name_of(part: &MessagePart<'_>, index: usize) -> String {
    if let Some(nested) = part.nested() {
        return format!("{}.eml", line(nested.subject().unwrap_or("Forwarded mail")));
    }
    match part.attachment_name().map(line).filter(|name| !name.is_empty()) {
        Some(name) => name.replace(['/', '\\'], "_"),
        None => {
            let ending = part.content_type().and_then(|kind| kind.subtype().map(str::to_lowercase));
            let ending = ending.filter(|ending| ending.chars().all(char::is_alphanumeric));
            format!("File {}{}", index + 1, ending.map(|ending| format!(".{ending}")).unwrap_or_default())
        }
    }
}

pub fn mime_of(part: &MessagePart<'_>) -> String {
    if part.is_message() {
        return "message/rfc822".into();
    }
    let kind = part.content_type().map(|kind| match kind.subtype() {
        Some(subtype) => format!("{}/{subtype}", kind.ctype()),
        None => kind.ctype().to_owned(),
    });
    kind.unwrap_or_else(|| "application/octet-stream".into()).to_lowercase()
}

static CID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)["'(=]\s*cid:([^"'()<>\s]+)"#).expect("the pattern is right"));

/// The ids of the pictures that a page shows, of those that came with it.
pub fn shown(html: &str) -> Vec<String> {
    CID.captures_iter(html).map(|found| found[1].replace("%40", "@")).collect()
}

/// Whether something that came with a mail is only there for its page, such as the logo in a signature. Some programs give
/// an id to everything, so what counts is that the page has it.
pub fn is_in_page(mime: &str, id: Option<&str>, shown: &[String]) -> bool {
    let id = id.map(|id| id.trim().trim_matches(['<', '>']));
    mime.starts_with("image/") && id.is_some_and(|id| shown.iter().any(|known| known == id))
}

/// Everything in a mail besides its words, in order. Pictures that stand between the words are part of the text for some
/// programs, and of the files for people.
pub fn attached<'m>(mail: &'m Message<'m>) -> Vec<MessagePart<'m>> {
    mail.parts().filter(|part| !part.is_multipart() && (part.is_attachment() || !part.is_text())).collect()
}

/// The text of a file for calendars.
fn for_calendars((index, part): (usize, &MessagePart<'_>)) -> Option<(usize, String)> {
    let mime = mime_of(part);
    let is_calendar = mime == "text/calendar" || mime == "application/ics" || name_of(part, index).ends_with(".ics");
    if !is_calendar || part.decoded_len() > LARGEST_INVITE {
        return None;
    }
    let file = part.text().map(|text| text.into_owned());
    let file = file.unwrap_or_else(|| String::from_utf8_lossy(&part.decoded()).into_owned());
    Some((index, file.replace('\0', "")))
}

/// What a mail answers to an invitation, and which of what is [`attached`] says so.
fn said(parts: &[MessagePart<'_>]) -> (Option<Said>, Vec<usize>) {
    let read = |(index, file): (usize, String)| {
        let says = replied(&file, "UTC").ok()??;
        Some((index, Said { file, says }))
    };
    let (same, all): (Vec<_>, Vec<_>) = parts.iter().enumerate().filter_map(for_calendars).filter_map(read).unzip();
    (all.into_iter().next(), same)
}

/// What a mail invites to, and which of what is [`attached`] says so. Many programs send the same file twice: once for
/// other programs and once for people.
fn invite(parts: &[MessagePart<'_>]) -> (Option<Invite>, Vec<usize>) {
    let read = |(index, file): (usize, String)| {
        let says = invited(&file, "UTC").ok()??;
        Some((index, Invite { file, says }))
    };
    let mut all: Vec<_> = parts.iter().enumerate().filter_map(for_calendars).filter_map(read).collect();
    // What somebody asks counts more than what they only send along.
    all.sort_by_key(|(index, invite)| (invite.says.method == Method::Publish, *index));
    let name = all.first().map(|(_, invite)| invite.says.name());
    let same = all.iter().filter(|(_, invite)| Some(invite.says.name()) == name).map(|(index, _)| *index).collect();
    (all.into_iter().next().map(|(_, invite)| invite), same)
}

/// Whether a part is only there for other programs, such as an answer to an invitation next to the words that say the same.
pub fn is_for_programs(part: &MessagePart<'_>) -> bool {
    mime_of(part) == "text/calendar" && part.attachment_name().is_none()
}

/// The content of one of its files, by its [`MailFile::index`]. The service may have counted them in another way when it
/// described a large mail, so the name counts more.
pub fn file(raw: &[u8], index: u32, name: &str) -> Option<(MailFile, Vec<u8>)> {
    let mail = MessageParser::default().parse(raw)?;
    let parts = attached(&mail);
    let is_it = |at: &usize| parts.get(*at).is_some_and(|part| name_of(part, *at) == name);
    let at = Some(index as usize).filter(is_it).or_else(|| (0..parts.len()).find(is_it)).unwrap_or(index as usize);
    let part = parts.into_iter().nth(at)?;
    let content = match part.nested() {
        Some(nested) => nested.raw().to_vec(),
        None => part.decoded().into_owned(),
    };
    let (name, mime) = (name_of(&part, index as usize), mime_of(&part));
    Some((MailFile { index, name, mime, size: content.len() as u64 }, content))
}

/// The page of a mail as it came, if it has one that somebody could want to read. `between` stands between its parts.
pub fn html(mail: &Message<'_>, between: &str) -> Option<String> {
    mail.html_body().find(|part| part.is_content_type("text", "html"))?;
    Some(mail.html_bodies().collect::<Vec<_>>().join(between)).filter(|html| !is_trap(html))
}

/// Those of its files that go along when somebody passes a mail on. What its page shows goes along with the page.
pub fn passed_on(raw: &[u8], files: &[MailFile]) -> Vec<(MailFile, Vec<u8>)> {
    let Some(mail) = MessageParser::default().parse(raw) else { return vec![] };
    let shown = shown(&html(&mail, "\n").unwrap_or_default());
    let parts = attached(&mail);
    let is_in_page = |file: &&MailFile| {
        parts.get(file.index as usize).is_some_and(|part| is_in_page(&mime_of(part), part.content_id(), &shown))
    };
    files.iter().filter(|file| !is_in_page(file)).filter_map(|one| file(raw, one.index, &one.name)).collect()
}

/// The page of a mail as its sender designed it.
pub fn page(raw: &[u8]) -> Option<Page> {
    let mail = MessageParser::default().parse(raw)?;
    let (_, quoted) = words(&mail);
    page_of(&mail, !quoted.is_empty()).map(|(page, _)| page)
}

/// Also the ids of the pictures that it shows, of those that came with it. `is_answer` if it repeats earlier mails.
fn page_of(mail: &Message<'_>, is_answer: bool) -> Option<(Page, Vec<String>)> {
    let html = html(mail, "<hr>")?;
    let shown = shown(&html);
    let pictures = attached(mail).into_iter().filter_map(|part| {
        let (id, mime) = (part.content_id()?.trim_matches(['<', '>']), mime_of(&part));
        let is_shown = is_in_page(&mime, Some(id), &shown) && !mime.contains("svg");
        is_shown.then(|| (id.to_owned(), part.decoded().into_owned()))
    });
    let mut page = Page::new(&html, pictures.collect())?;
    if let Some(marked) = is_answer.then(|| earlier::mark(&page.html)).flatten() {
        page.html = marked;
    }
    Some((page, shown))
}

/// What a mail says, and what it repeats below that.
fn words(mail: &Message<'_>) -> (String, String) {
    let html = html(mail, "\n");
    let plain = || {
        let is_flowed =
            mail.text_body().next().and_then(|part| part.content_type()).is_some_and(|kind| {
                kind.attribute("format").is_some_and(|format| format.eq_ignore_ascii_case("flowed"))
            });
        text::from_plain(&mail.text_bodies().collect::<Vec<_>>().join("\n\n"), is_flowed)
    };
    let from_page = html.as_deref().map(text::from_page).filter(|text| !text.is_empty());
    let (own, quoted) = from_page.unwrap_or_else(plain).split();
    if is_passed_on(mail.subject().unwrap_or_default()) || own.is_empty() {
        // What was passed on is what this mail is about.
        return ([own, quoted].join("\n\n").trim().to_owned(), String::new());
    }
    (own, quoted)
}

/// Whether a picture within a page is one that somebody wanted to show, and not the logo below their name. Whoever only sees
/// the words finds it among the files.
pub fn is_pasted(is_designed: bool, size: u64) -> bool {
    !is_designed && size >= 20_000
}

/// Whether somebody designed it as a sheet of its own. What people write to each other also has a page, in which their
/// program put a font and maybe a picture, and which goes on where the mail around it stops.
fn is_designed(page: &Page, is_automatic: bool) -> bool {
    // What it repeats of others says nothing about it.
    let own = page.html.split(earlier::MARK).next().unwrap_or_default();
    let tables = own.matches("<table").count();
    let has_looks = own.contains("<img") || own.contains("bgcolor") || own.contains("background");
    let has_ground = GROUND.captures(own).is_some_and(|ground| {
        let color = ground[1].trim().to_ascii_lowercase();
        !["#fff", "#ffffff", "white", "transparent", "none", "inherit", "initial", "windowtext"].contains(&&*color)
    });
    has_ground
        || match is_automatic {
            true => tables > 0 && has_looks || own.contains("<img"),
            false => tables > 2 && has_looks,
        }
}

/// The colour that a page has behind everything.
static GROUND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<body[^>]*?(?:bgcolor="|background(?:-color)?\s*:)\s*([^";]+)"#).expect("the pattern is right")
});

/// Addresses that nobody reads.
static NOBODY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(.*[-_.+])?(no[-_.]?reply|do[-_.]?not[-_.]?reply|ikke[-_.]?svar|notifications?|notify|mailer-daemon|automated|auto-confirm|bounces?)([-_.+].*)?@",
    )
    .expect("the pattern is right")
});

/// Marks in front of a subject that say what somebody did with it, in many languages.
static MARKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\s*((re|sv|aw|antw|ref|odp|vá|ynt|rif|res|r|fwd?|vs|vb|vl|wg|tr|doorst|enc|rv|i)(\[\d+\])?\s*:\s*)+",
    )
    .expect("the pattern is right")
});
static PASSED_ON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(fwd?|vs|vb|wg|tr|doorst|enc|rv)(\[\d+\])?\s*:").expect("the pattern is right")
});

/// Whether a subject says that somebody passes something on.
pub fn is_passed_on(subject: &str) -> bool {
    PASSED_ON.is_match(subject)
}

/// A subject without the marks that programs put in front of it.
pub fn bare_subject(subject: &str) -> &str {
    MARKS.find(subject).map_or(subject, |marks| &subject[marks.end()..]).trim()
}

fn unsubscribe(mail: &Message<'_>) -> Option<Stop> {
    let ways: Vec<String> = mail
        .list_unsubscribe()?
        .mailboxes()
        .filter_map(|way| way.address().map(|address| address.trim().trim_matches(['<', '>']).to_owned()))
        .collect();
    let page = ways.iter().find(|way| way.starts_with("https://"));
    let is_one_click = mail.headers().contains("List-Unsubscribe-Post");
    if let Some(page) = page.filter(|_| is_one_click) {
        return Some(Stop::Ask(page.clone()));
    }
    let mail_to = ways.iter().find_map(|way| {
        let rest = way.strip_prefix("mailto:").or_else(|| way.contains('@').then_some(way.as_str()))?;
        let (to, asks) = rest.split_once('?').unwrap_or((rest, ""));
        let subject = asks.split('&').find_map(|ask| ask.strip_prefix("subject=").or(ask.strip_prefix("Subject=")));
        let subject = subject.map(|subject| {
            let spaces = subject.replace("%20", " ").replace('+', " ");
            line(&spaces)
        });
        to.contains('@').then(|| Stop::Write {
            to: line(to).to_lowercase(),
            subject: subject.unwrap_or_else(|| "unsubscribe".into()),
        })
    });
    mail_to.or_else(|| page.map(|page| Stop::Visit(page.clone())))
}

/// The first word in a header is whoever writes it, and each of the others is what came out of one kind of check.
static DMARC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[;\s])dmarc\s*=\s*([a-z]+)").expect("the pattern is right"));
static SIGNED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[;\s])dkim\s*=\s*pass\b([^;]*)").expect("the pattern is right"));
static SIGNER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bheader\.[di]\s*=\s*([^\s;]+)").expect("the pattern is right"));

/// What the service of the mailbox says about where a mail came from, and the site of whoever says it, which is empty if
/// nobody does. Each service on the way writes at the top. Whoever sent the mail could have written further down, so only
/// those count who belong together with the first.
///
/// A service that never says anything leaves the first place to whoever sent it. See [`crate::store`] for that.
fn is_proven(mail: &Message<'_>, from: &Party) -> (Option<bool>, String) {
    let all = mail.headers().iter().filter(|header| header.raw_name().eq_ignore_ascii_case("Authentication-Results"));
    let all = all.map(|header| String::from_utf8_lossy(header.raw_value()).trim().to_owned());
    let by = |said: &str| {
        let first = said.split([';', ' ', '\t', '\r', '\n']).next().unwrap_or_default();
        // Some services leave out who they are.
        let site = Some(first).filter(|first| !first.contains('=')).and_then(hub_sites::site);
        site.unwrap_or_else(|| "?".into())
    };
    let all: Vec<(String, String)> = all.map(|said| (by(&said), said)).collect();
    let Some((checked_by, _)) = all.first() else { return (None, String::new()) };
    let said = || all.iter().filter(|(by, _)| by == checked_by).map(|(_, said)| said.as_str());
    let result = said().find_map(|said| DMARC.captures(said).map(|found| found[1].to_lowercase()));
    let is_proven = match result.as_deref() {
        Some("pass" | "bestguesspass") => Some(true),
        // Lists change what they pass on, and it does not fit any more what its sender signed.
        Some("fail") => (!mail.headers().contains("List-Id") && !mail.headers().contains("List-Post")).then_some(false),
        // Not every site says what to do with mail that is not from there. What it signed is from there all the same.
        _ => {
            let site = hub_sites::site_of_mail(&from.address);
            let signers = said().flat_map(|said| SIGNED.captures_iter(said));
            let mut signers = signers.flat_map(|signed| {
                let signer = |found: regex_lite::Captures<'_>| hub_sites::site(found[1].rsplit('@').next()?);
                SIGNER
                    .captures_iter(signed.get(1).map_or("", |rest| rest.as_str()))
                    .filter_map(signer)
                    .collect::<Vec<_>>()
            });
            (site.is_some() && signers.any(|signer| Some(signer) == site)).then_some(true)
        }
    };
    (is_proven, checked_by.clone())
}

/// The id of a mail, from as much of its head as there is.
pub fn message_id(head: &[u8]) -> Option<String> {
    MessageParser::default().parse(head)?.message_id().map(line).filter(|id| !id.is_empty())
}

/// Words from the head of a mail, which are written in a special way if there is anything but English in them.
pub fn decoded(words: &str) -> String {
    let head = format!("Subject: {words}\r\n\r\n");
    let read = MessageParser::default().parse(head.as_bytes()).and_then(|mail| mail.subject().map(line));
    read.unwrap_or_else(|| line(words))
}

impl Content {
    /// Stands in for a mail that makes no sense.
    pub fn unreadable(what: &str) -> Self {
        Self {
            message_id: format!("{what}@made-up.homehub"),
            refs: vec![],
            from: Party::new("", "?"),
            to: vec![],
            cc: vec![],
            reply_to: vec![],
            subject: String::new(),
            at: None,
            text: "This email is damaged and can't be read.".into(),
            quoted: String::new(),
            files: vec![],
            has_page: false,
            page: None,
            shown: vec![],
            is_designed: false,
            unsubscribe: None,
            is_proven: None,
            checked_by: String::new(),
            was_delivered: true,
            kind: Kind::Updates,
            is_automatic: true,
            invite: None,
            said: None,
        }
    }
}

/// Reads a mail, also if only its beginning is there.
pub fn read(raw: &[u8]) -> Option<Content> {
    let mail = MessageParser::default().parse(raw)?;
    let from = parties(mail.from()).into_iter().next().unwrap_or(Party::new("", "?"));
    let subject = line(mail.subject().unwrap_or_default());
    let ids = |list: Option<mail_parser::TextList<'_>>| -> Vec<String> {
        list.into_iter().flat_map(|list| list.iter().map(line).collect::<Vec<_>>()).collect()
    };
    let mut refs = ids(mail.references());
    refs.extend(ids(mail.in_reply_to()));
    refs.retain(|id| !id.is_empty());
    let mut known = std::collections::HashSet::new();
    refs.retain(|id| known.insert(id.clone()));
    // The first one began it all, and the last ones are the closest.
    if refs.len() > MOST_REFS {
        refs.drain(1..=refs.len() - MOST_REFS);
    }
    let message_id = mail.message_id().map(line).filter(|id| !id.is_empty());
    let message_id = message_id.unwrap_or_else(|| {
        let head = &raw[..raw.len().min(4096)];
        format!("{}@made-up.homehub", &blake3::hash(head).to_hex()[..32])
    });

    let (text, quoted) = words(&mail);
    let cut = |mut text: String| {
        text.truncate(text.floor_char_boundary(MOST_TEXT));
        text
    };

    let has = |name: &'static str| mail.headers().contains(name);
    let is_bulk = has("List-Unsubscribe") || has("List-Id") || {
        let precedence =
            mail.headers().get("Precedence").and_then(|value| value.value().as_text().map(str::to_lowercase));
        precedence.is_some_and(|precedence| ["bulk", "list", "junk"].contains(&precedence.trim()))
    };
    let is_by_program = has("Auto-Submitted") || has("X-Autoreply") || has("X-Auto-Response-Suppress");
    let is_automatic = is_bulk || is_by_program || NOBODY.is_match(&from.address);
    let kind = if is_bulk {
        Kind::News
    } else if NOBODY.is_match(&from.address) || has("Auto-Submitted") && !has("In-Reply-To") {
        Kind::Updates
    } else {
        Kind::ForYou
    };
    let (page, shown) = page_of(&mail, !quoted.is_empty()).unzip();
    let shown = shown.unwrap_or_default();
    let is_designed = page.as_ref().is_some_and(|page| is_designed(page, is_automatic));
    let is_file = |part: &MessagePart<'_>| {
        !is_in_page(&mime_of(part), part.content_id(), &shown) || is_pasted(is_designed, part.decoded_len() as u64)
    };
    let attached = attached(&mail);
    let (invite, mut same) = invite(&attached);
    let (said, others) = if invite.is_none() { said(&attached) } else { (None, vec![]) };
    same.extend(others);
    let files = attached.into_iter().enumerate();
    let files = files.filter(|(index, part)| is_file(part) && !same.contains(index) && !is_for_programs(part));
    let files = files.map(|(index, part)| MailFile {
        index: index as u32,
        name: name_of(&part, index),
        mime: mime_of(&part),
        size: part.nested().map_or_else(|| part.decoded_len(), |nested| nested.raw().len()) as u64,
    });
    let (is_proven, checked_by) = is_proven(&mail, &from);
    Some(Content {
        message_id,
        refs,
        to: parties(mail.to()),
        cc: parties(mail.cc()),
        reply_to: parties(mail.reply_to()),
        at: mail.date().and_then(|date| Timestamp::from_second(date.to_timestamp()).ok()),
        text: cut(text),
        quoted: cut(quoted),
        files: files.collect(),
        has_page: page.is_some(),
        page,
        shown,
        is_designed,
        unsubscribe: unsubscribe(&mail),
        is_proven,
        checked_by,
        was_delivered: ["Received", "Delivered-To", "Return-Path"].into_iter().any(has),
        from,
        subject,
        kind,
        is_automatic,
        invite,
        said,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(head: &str, body: &str) -> Content {
        read(format!("{head}\r\n\r\n{body}").replace("\r\n", "\n").replace('\n', "\r\n").as_bytes()).unwrap()
    }

    #[test]
    fn a_letter_from_a_friend() {
        let read = mail(
            "From: Kari Berg <Kari@Berg.example>\nTo: bob@example.com, \"Alice\" <alice@example.com>\nSubject: =?utf-8?q?P=C3=A5ske?=\n\
             Date: Thu, 24 Dec 2026 09:15:00 +0100\nMessage-ID: <one@berg.example>\nReferences: <zero@berg.example>\n\
             Content-Type: text/plain; charset=utf-8",
            "Blir dere med på hytta?\n\nKari",
        );
        assert_eq!((read.from.name.as_str(), read.from.address.as_str()), ("Kari Berg", "kari@berg.example"));
        assert_eq!((read.subject.as_str(), read.to.len(), read.kind), ("Påske", 2, Kind::ForYou));
        assert_eq!((read.message_id.as_str(), read.refs), ("one@berg.example", vec!["zero@berg.example".to_owned()]));
        assert_eq!(read.at.unwrap().to_string(), "2026-12-24T08:15:00Z");
        assert_eq!(read.text, "Blir dere med på hytta?\n\nKari");
    }

    #[test]
    fn newsletters_and_notices_are_told_apart() {
        let news = mail(
            "From: Shop <news@shop.example>\nSubject: Sale\nList-Unsubscribe: <mailto:stop@shop.example?subject=stop%20it>, <https://shop.example/stop?x=1>\n\
             List-Unsubscribe-Post: List-Unsubscribe=One-Click",
            "Buy now",
        );
        assert_eq!(
            (news.kind, news.unsubscribe),
            (Kind::News, Some(Stop::Ask("https://shop.example/stop?x=1".into())))
        );
        let by_mail = mail(
            "From: Club <news@club.example>\nSubject: News\nList-Unsubscribe: <mailto:stop@club.example?subject=stop%20it>",
            "Hello",
        );
        let stop = Stop::Write { to: "stop@club.example".into(), subject: "stop it".into() };
        assert_eq!(by_mail.unsubscribe, Some(stop));
        let notice = mail("From: Post <no-reply@post.example>\nSubject: Your parcel", "It is here");
        assert_eq!((notice.kind, notice.unsubscribe), (Kind::Updates, None));
    }

    #[test]
    fn the_first_service_says_whether_a_mail_is_proven() {
        let proven =
            |head: &str| mail(&format!("{head}\nFrom: Bank <info@bank.example>\nSubject: Hello"), "Hi").is_proven;
        let google =
            "Authentication-Results: mx.google.example;\n       dkim=pass header.i=@bank.example;\n       dmarc=";
        assert_eq!(proven(&format!("{google}pass (p=REJECT) header.from=bank.example")), Some(true));
        assert_eq!(proven(&format!("{google}fail (p=NONE) header.from=bank.example")), Some(false));
        assert_eq!(proven(&format!("{google}none")), Some(true), "the bank signed it");
        assert_eq!(proven("X-Nothing: here"), None);
        // Services may write several, and whoever sends it can only write below them.
        let several = |result: &str| {
            proven(&format!(
                "Authentication-Results: bimi.cloud.example; bimi=skipped\nAuthentication-Results: dmarc.cloud.example; \
                 {result}\nReceived: from somewhere\nAuthentication-Results: made.up; dmarc=pass"
            ))
        };
        assert_eq!((several("dmarc=fail"), several("spf=none")), (Some(false), None));
        // Many sites do not say what counts, and sign their mail anyway.
        let signed =
            |by: &str| proven(&format!("Authentication-Results: mx.cloud.example;\n dkim=pass {by}; spf=pass"));
        assert_eq!(signed("(2048-bit key) header.d=mail.bank.example header.b=ab"), Some(true));
        assert_eq!(signed("header.i=news@bank.example header.s=x"), Some(true));
        assert_eq!((signed("header.d=other.example"), signed("")), (None, None));
        assert_eq!(proven(&format!("{google}fail header.from=bank.example\nList-Id: <news.example>")), None);
    }

    #[test]
    fn subjects_lose_their_marks() {
        assert_eq!(bare_subject("Re: SV: Fwd: Dinner on Friday"), "Dinner on Friday");
        assert_eq!(bare_subject("Regarding: the roof"), "Regarding: the roof");
    }

    #[test]
    fn files_come_out_as_they_went_in() {
        let raw = "From: a@b.example\r\nSubject: Photo\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\n\
            Content-Type: text/plain\r\n\r\nHere it is\r\n--x\r\nContent-Type: image/png\r\nContent-Disposition: attachment; filename=\"../sea.png\"\r\n\
            Content-Transfer-Encoding: base64\r\n\r\naGVsbG8=\r\n--x--\r\n";
        let read = read(raw.as_bytes()).unwrap();
        assert_eq!((read.files.len(), read.files[0].name.as_str(), read.files[0].size), (1, ".._sea.png", 5));
        assert_eq!(file(raw.as_bytes(), 0, "").unwrap().1, b"hello");
    }

    #[test]
    fn pictures_that_came_with_a_mail_are_in_its_page() {
        let raw = "From: a@b.example\r\nSubject: Sale\r\nContent-Type: multipart/related; boundary=x\r\n\r\n--x\r\n\
            Content-Type: text/html\r\n\r\n<img src=\"cid:sea@b\"><p style=\"background:url('cid:sky@b')\">Hi</p>\r\n--x\r\n\
            Content-Type: image/png\r\nContent-Disposition: inline\r\nContent-ID: <sea@b>\r\n\
            Content-Transfer-Encoding: base64\r\n\r\nc2Vh\r\n--x\r\n\
            Content-Type: image/png; name=sky.png\r\nContent-ID: <sky@b>\r\n\
            Content-Transfer-Encoding: base64\r\n\r\nc2t5\r\n--x--\r\n";
        for kind in ["related", "mixed"] {
            let raw = raw.replace("related", kind);
            let page = page(raw.as_bytes()).unwrap();
            let own: Vec<_> = page.own.iter().map(|(_, content)| content.as_slice()).collect();
            assert_eq!(own, [b"sea", b"sky"], "{kind}: {}", page.html);
            assert_eq!(read(raw.as_bytes()).unwrap().files, []);
        }
    }

    #[test]
    fn what_is_misplaced_in_a_table_is_still_there() {
        let html = "<table>Before<tr>In a row<td>Cell</td><b>Bold</b></tr><div>A box</div><tbody><p>A line</p><tr>
            <a href='https://shop.example/sale'>To the sale</a><img src='https://shop.example/hat.png' width=90 height=90>
            <td><table><tr><td>Inner</td></tr>Between</table></td></tr></tbody><center><h1>Big</h1></center></table>After";
        let raw = format!("From: a@b.example\nSubject: Sale\nContent-Type: text/html\n\n{html}");
        let (text, page) = (read(raw.as_bytes()).unwrap().text, page(raw.as_bytes()).unwrap());
        for words in
            ["Before", "In a row", "Cell", "Bold", "A box", "A line", "To the sale", "Inner", "Between", "Big", "After"]
        {
            for (at, all) in [("text", &text), ("page", &page.html)] {
                assert_eq!(all.matches(words).count(), 1, "{words} in the {at}: {all}");
            }
        }
        let sale = "https://shop.example/sale";
        assert!(text.contains(sale) && page.html.contains(sale), "{text}\n{}", page.html);
        assert_eq!(page.pictures.len(), 1);
    }

    #[test]
    fn photos_between_the_words_are_files() {
        // This is how phones send them.
        let raw = "From: a@b.example\r\nSubject: The sea\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\n\
            Content-Type: text/plain\r\n\r\nLook!\r\n--x\r\n\
            Content-Type: image/jpeg; name=IMG_1.jpeg\r\nContent-Disposition: inline; filename=IMG_1.jpeg\r\n\
            Content-Id: <0A1B@icloud.example>\r\nContent-Transfer-Encoding: base64\r\n\r\nc2Vh\r\n--x\r\n\
            Content-Type: text/plain\r\n\r\nSent from my phone\r\n--x--\r\n";
        let read = read(raw.as_bytes()).unwrap();
        assert_eq!(read.files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(), ["IMG_1.jpeg"]);
        assert_eq!(file(raw.as_bytes(), read.files[0].index, "IMG_1.jpeg").unwrap().1, b"sea");
        assert!(read.text.contains("Look!") && read.text.contains("Sent from my phone"), "{}", read.text);
    }

    #[test]
    fn what_somebody_designed_is_told_apart() {
        let html = |head: &str, html: &str| {
            mail(&format!("From: a@b.example\nSubject: Hi\n{head}Content-Type: text/html"), html)
        };
        let table = "<table bgcolor=#eeeeee><tr><td>Sale</td></tr></table>";
        assert!(html("List-Id: <news>\n", table).is_designed && !html("", table).is_designed);
        let sheet = table.repeat(3);
        assert!(html("", &sheet).is_designed);
        let answer = html("In-Reply-To: <x@y>\n", &format!("<p>Yes!</p><div class=gmail_quote>{sheet}</div>"));
        assert!(
            !answer.is_designed && answer.page.unwrap().html.contains("<div data-earlier=\"\" class=\"gmail_quote\">")
        );
        assert!(html("", "<body bgcolor=#223344><p>Hi</p>").is_designed);
        assert!(!html("", "<body style='background-color:#ffffff'><p>Hi</p>").is_designed);
        assert!(
            !html("List-Id: <news>\n", "<p>Hi<img width=1 height=1 src='https://x.example/a.gif'></p>").is_designed
        );
    }
}

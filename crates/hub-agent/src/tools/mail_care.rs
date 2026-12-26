//! What the AI does so that somebody has less to do with their mail: rules for what comes in, newsletters that stop, and
//! automatic replies. The hub keeps to a rule by itself, so the AI does not have to look at every mail.

use hub_protocol::{
    ai::Area,
    changes::{ChangedThing, How, Said},
    mail::{
        Away, Change, Fits, FolderRole, Kind, Label, Mailbox, NewLabel, NewRule, Rule, RuleDetails, StopSubscription,
        Subscription, Template, TriedRule, Unsubscribe,
    },
};
use hub_words::shortened;
use jiff::Timestamp;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::{
    Failure, Job, Output, Request, Sent, Work, is_helper,
    mail::{ask, get, mailbox_called, may_act_in, may_send, post, zone},
};
use crate::{backs::Back, books::Talk, clock, secrecy::Secrecy};

/// The permission to have rules that keep mail out of somebody's sight.
const HIDES_MAIL: &str = "mail:rules";
/// How many newsletters one look shows. The rest rarely write.
const MOST_NEWSLETTERS: usize = 80;

fn listed(words: &[String]) -> String {
    words.iter().map(|word| format!("“{word}”")).collect::<Vec<_>>().join(" or ")
}

/// What stands in rules by its id.
struct Names {
    mailboxes: Vec<Mailbox>,
    labels: Vec<Label>,
}

impl Names {
    async fn of(work: &Work) -> Result<Self, Failure> {
        Ok(Self { mailboxes: get(work, "/mail/mailboxes").await?, labels: get(work, "/mail/labels").await? })
    }

    fn fits(&self, details: &RuleDetails) -> String {
        let Fits { from, to, subject, words, has_files, from_stranger, about } = &details.fits;
        let mut all = vec![];
        let lists = [("from", from), ("to", to), ("with the subject", subject), ("containing", words)];
        all.extend(
            lists.iter().filter(|(_, list)| !list.is_empty()).map(|(what, list)| format!("{what} {}", listed(list))),
        );
        all.extend(has_files.map(|has| if has { "with attachments" } else { "without attachments" }.to_owned()));
        all.extend(from_stranger.map(|is| {
            if is { "from senders they have never written to" } else { "from people they have written to" }.to_owned()
        }));
        if !about.trim().is_empty() {
            all.push(format!("that are about: {}", about.trim()));
        }
        if let Some(mailbox) = details.mailbox.and_then(|id| self.mailboxes.iter().find(|one| one.id == id)) {
            all.push(format!("in {}", mailbox.address));
        }
        format!("Emails {}", all.join(", "))
    }

    fn changes(&self, details: &RuleDetails) -> String {
        let folder = |id: Uuid| {
            let mut folders = self.mailboxes.iter().flat_map(|mailbox| &mailbox.folders);
            folders.find(|folder| folder.id == id).map_or("a deleted folder", |folder| &folder.name).to_owned()
        };
        let label = |id: Uuid| {
            self.labels.iter().find(|label| label.id == id).map_or("a deleted label", |label| &label.name).to_owned()
        };
        let one = |change: &Change| match change {
            Change::Read(true) => "mark as read".to_owned(),
            Change::Read(false) => "mark as unread".into(),
            Change::Flag(true) => "flag".into(),
            Change::Flag(false) => "remove the flag".into(),
            Change::Move(role) => match role {
                FolderRole::Archive => "archive".into(),
                FolderRole::Trash => "move to the trash".into(),
                FolderRole::Spam => "move to spam".into(),
                FolderRole::Inbox => "keep in the inbox".into(),
                FolderRole::Sent | FolderRole::Drafts => "move".into(),
            },
            Change::MoveTo(id) => format!("move to “{}”", folder(*id)),
            Change::Sort(kind) => format!("show under {}", kind.name()),
            Change::ToAnswer(on) => if *on { "mark as needing a reply" } else { "mark as needing no reply" }.into(),
            Change::Done(on) => if *on { "mark as done" } else { "mark as not done" }.into(),
            Change::NoToDo(_) => "say that there is nothing to do".into(),
            Change::Label { label: id, on: true } => format!("add the label “{}”", label(*id)),
            Change::Label { label: id, on: false } => format!("remove the label “{}”", label(*id)),
            Change::Mute(_) => "mute".into(),
            Change::Snooze(_) => "snooze".into(),
            Change::Remind(_) => "set a reminder".into(),
            Change::Vouch(_) => "mark as safe".into(),
        };
        details.changes.iter().map(one).collect::<Vec<_>>().join(", ")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// What happens with mail that comes in, and who is blocked.
    Rules,
    LabelsAndFolders,
    /// Everybody who sends newsletters, offers and the like, how often, and how much of it is read.
    Newsletters,
    /// What the person writes again and again.
    Templates,
    /// Whether somebody who writes gets an answer automatically.
    AutomaticReplies,
}

#[derive(Deserialize, JsonSchema)]
pub struct MailSettingsInput {
    what: Vec<Topic>,
}

pub struct LookAtMailSettings;

impl Job for LookAtMailSettings {
    type Input = MailSettingsInput;
    const NAME: &'static str = "look_at_mail_settings";
    const ABOUT: &'static str = "Shows how the person's mail is set up: rules for incoming mail and blocked senders, \
        labels and folders, templates, automatic replies, and all newsletters with how often they come and how much of \
        them is read. Look here before you make a rule or unsubscribe from something.";

    fn title(_: &Self::Input) -> String {
        "Checking the mail settings".into()
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let names = Names::of(work).await?;
        let zone = zone(work).await?;
        let mut parts = vec![];
        let mut add = |title: &str, lines: Vec<String>| {
            let lines = if lines.is_empty() { "None.".into() } else { lines.join("\n") };
            parts.push(format!("{title}\n{lines}"));
        };
        for topic in &input.what {
            match topic {
                Topic::Rules => {
                    let rules: Vec<Rule> = get(work, "/mail/rules").await?;
                    let line = |rule: &Rule| {
                        let state = if rule.details.is_on { "" } else { " (turned off)" };
                        let by = if rule.by_ai { ", made by you" } else { "" };
                        let last = rule.last_at.map(|at| format!(", last on {}", clock::written(at, &zone)));
                        format!(
                            "- {}{state} {}: {}. Used {} times{}{by}",
                            rule.id,
                            names.fits(&rule.details),
                            names.changes(&rule.details),
                            rule.times,
                            last.unwrap_or_default(),
                        )
                    };
                    add("Rules", rules.iter().map(line).collect());
                }
                Topic::LabelsAndFolders => {
                    add("Labels", names.labels.iter().map(|label| format!("- {}", label.name)).collect());
                    let folders = names.mailboxes.iter().map(|mailbox| {
                        let folders = mailbox.folders.iter().filter(|folder| folder.label.is_none());
                        let folders: Vec<_> = folders.map(|folder| folder.name.as_str()).collect();
                        format!("- {}: {}", mailbox.address, folders.join(", "))
                    });
                    add("Folders", folders.collect());
                }
                Topic::Newsletters => {
                    let all: Vec<Subscription> = get(work, "/mail/subscriptions").await?;
                    let line = |one: &Subscription| {
                        let mut about =
                            format!("- {}: {} emails in half a year, {} read", one.from, one.mails, one.read);
                        about += &format!(", last on {}", clock::written_briefly(one.last_at, &zone));
                        if let Unsubscribe::OnPage { address } = &one.how {
                            about += &format!(". Only stops on their page: {address}");
                        }
                        if let Some(at) = one.stopped_at {
                            about += &format!(". Unsubscribed on {}", clock::written_briefly(at, &zone));
                            if one.goes_on() {
                                about += ", but still sends. A rule can block it";
                            }
                        }
                        about
                    };
                    let mut lines: Vec<_> = all.iter().take(MOST_NEWSLETTERS).map(line).collect();
                    if all.len() > MOST_NEWSLETTERS {
                        lines.push(format!("{} more that rarely write", all.len() - MOST_NEWSLETTERS));
                    }
                    add("Newsletters, the most frequent first", lines);
                }
                Topic::Templates => {
                    let all: Vec<Template> = get(work, "/mail/templates").await?;
                    let line = |one: &Template| {
                        format!(
                            "- “{}”, with the subject “{}”:\n{}",
                            one.content.name, one.content.subject, one.content.text
                        )
                    };
                    add("Templates", all.iter().map(line).collect());
                }
                Topic::AutomaticReplies => {
                    let line = |mailbox: &Mailbox| match &mailbox.away {
                        None => format!("- {}: off", mailbox.address),
                        Some(away) => format!("- {}: {}", mailbox.address, written_away(away, &zone)),
                    };
                    add("Automatic replies", names.mailboxes.iter().map(line).collect());
                }
            }
        }
        Ok(Output::new(parts.join("\n\n"), Secrecy::Own))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    /// Out of the inbox. It can still be found.
    Archive,
    MarkRead,
    Flag,
    /// Blocks these senders: their mail goes to spam.
    Block,
    /// The mail service empties the trash after a while.
    Trash,
    /// To the folder in `folder`.
    ToFolder,
    /// Adds the label in `label`, which is made if there is none.
    AddLabel,
    /// Into the part of the inbox for what people write to them.
    SortForYou,
    /// The same for receipts, parcels and notices.
    SortUpdates,
    /// The same for newsletters and advertising.
    SortNews,
}

impl Then {
    /// Whether somebody might not see the mail any more because of it.
    fn hides(self) -> bool {
        matches!(self, Self::Archive | Self::MarkRead | Self::Block | Self::Trash | Self::ToFolder)
    }
}

#[derive(Clone, Deserialize, JsonSchema)]
pub struct MailRuleInput {
    /// The id of a rule, to change it. What you leave out stays as it is.
    #[serde(default)]
    id: Option<Uuid>,
    /// Removes the rule with this id.
    #[serde(default)]
    remove: bool,
    /// False to turn it off for now.
    #[serde(default)]
    on: Option<bool>,
    /// Addresses, whole domains such as @shop.example, or parts of a name. One of them is enough.
    #[serde(default)]
    from: Option<Vec<String>>,
    /// The same for whoever it is sent to.
    #[serde(default)]
    to: Option<Vec<String>>,
    /// Words of which one is in the subject.
    #[serde(default)]
    subject: Option<Vec<String>>,
    /// Words of which one is anywhere in it.
    #[serde(default)]
    contains: Option<Vec<String>>,
    #[serde(default)]
    has_files: Option<bool>,
    /// True for senders they have never written to, false for the others.
    #[serde(default)]
    from_stranger: Option<bool>,
    /// Which mails, in plain words, for what cannot be said with the fields above. A small model reads each mail that fits
    /// the rest and decides, so prefer the others.
    #[serde(default)]
    about: Option<String>,
    /// The address of a mailbox, if it is only for that one.
    #[serde(default)]
    mailbox: Option<String>,
    /// Everything that happens with these mails.
    #[serde(default)]
    then: Option<Vec<Then>>,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    label: Option<String>,
    /// Also for what is in the inbox already.
    #[serde(default)]
    also_old: bool,
}

/// What the rule will be. Labels that are missing are only made if `makes` says so, and stand in for themselves otherwise.
async fn details(
    work: &Work,
    input: &MailRuleInput,
    before: Option<&Rule>,
    names: &mut Names,
    makes: bool,
) -> Result<RuleDetails, Failure> {
    let mut details = before.map(|rule| rule.details.clone()).unwrap_or_else(|| RuleDetails {
        mailbox: None,
        fits: Fits::default(),
        changes: vec![],
        is_on: true,
    });
    let fits = &mut details.fits;
    let lists = [
        (&input.from, &mut fits.from),
        (&input.to, &mut fits.to),
        (&input.subject, &mut fits.subject),
        (&input.contains, &mut fits.words),
    ];
    for (new, old) in lists {
        if let Some(new) = new {
            *old = new.iter().map(|word| word.trim().to_owned()).filter(|word| !word.is_empty()).collect();
        }
    }
    fits.has_files = input.has_files.or(fits.has_files);
    fits.from_stranger = input.from_stranger.or(fits.from_stranger);
    if let Some(about) = &input.about {
        fits.about = about.trim().into();
    }
    if let Some(address) = &input.mailbox {
        details.mailbox = Some(mailbox_called(&names.mailboxes, address)?.id);
    }
    details.is_on = input.on.unwrap_or(details.is_on);
    let Some(then) = &input.then else { return Ok(details) };
    details.changes.clear();
    for then in then {
        details.changes.push(match then {
            Then::Archive => Change::Move(FolderRole::Archive),
            Then::MarkRead => Change::Read(true),
            Then::Flag => Change::Flag(true),
            Then::Block => Change::Move(FolderRole::Spam),
            Then::Trash => Change::Move(FolderRole::Trash),
            Then::SortForYou => Change::Sort(Kind::ForYou),
            Then::SortUpdates => Change::Sort(Kind::Updates),
            Then::SortNews => Change::Sort(Kind::News),
            Then::ToFolder => {
                let name = input.folder.as_deref().unwrap_or_default().trim().to_lowercase();
                let of = |mailbox: &&Mailbox| details.mailbox.is_none_or(|id| id == mailbox.id);
                let mut folders = names.mailboxes.iter().filter(of).flat_map(|mailbox| &mailbox.folders);
                let found = folders.find(|folder| folder.name.to_lowercase() == name);
                let missing = || Failure(format!("There is no folder “{name}”. Use a label, which is made if needed"));
                Change::MoveTo(found.ok_or_else(missing)?.id)
            }
            Then::AddLabel => {
                let name = input.label.as_deref().unwrap_or_default();
                Change::Label { label: label(work, name, &mut names.labels, makes).await?, on: true }
            }
        });
    }
    Ok(details)
}

/// The label with this name.
pub(super) async fn label(work: &Work, name: &str, known: &mut Vec<Label>, makes: bool) -> Result<Uuid, Failure> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Failure("Say which label".into()));
    }
    if let Some(known) = known.iter().find(|label| label.name.to_lowercase() == name.to_lowercase()) {
        return Ok(known.id);
    }
    let new = match makes {
        true => post(work, "/mail/labels", &NewLabel { name: name.into(), color: None }).await?,
        false => Label { id: Uuid::nil(), name: name.into(), color: String::new(), unread: 0 },
    };
    known.push(new);
    Ok(known.last().expect("just added").id)
}

async fn before(work: &Work, input: &MailRuleInput) -> Result<Option<Rule>, Failure> {
    let Some(id) = input.id else { return Ok(None) };
    let rules: Vec<Rule> = get(work, "/mail/rules").await?;
    let found = rules.into_iter().find(|rule| rule.id == id);
    found.map(Some).ok_or_else(|| Failure("There is no rule with this id. Take one from look_at_mail_settings".into()))
}

pub struct SaveMailRule;

impl Job for SaveMailRule {
    type Input = MailRuleInput;
    const NAME: &'static str = "save_mail_rule";
    const ABOUT: &'static str = "Makes, changes or removes a rule for incoming mail: which mails, and what happens with \
        each of them as soon as it arrives. The hub applies it automatically and exactly, so make a rule when something \
        should happen from now on, instead of looking at every mail yourself. It also blocks senders. Look at the \
        existing rules first, and change one instead of making a second that does nearly the same.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Mail);

    fn cannot_undo(work: &Work, input: &Self::Input) -> Option<String> {
        if input.id.is_some() && !work.may_replace(Area::Mail) {
            return Some("People have this rule as they want it".into());
        }
        let hides = input.then.iter().flatten().any(|then| then.hides());
        (hides || input.also_old).then(|| "They would not know where their mail went".into())
    }

    fn title(input: &Self::Input) -> String {
        match (input.id, input.remove) {
            (_, true) => "Removing a mail rule",
            (Some(_), _) => "Changing a mail rule",
            (None, _) => "Creating a mail rule",
        }
        .into()
    }

    /// Mails can talk the AI into hiding others, such as a warning from a bank.
    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        if input.remove || !work.is_private() {
            return Ok(None);
        }
        let before = before(work, input).await?;
        let mut names = Names::of(work).await?;
        let details = details(work, input, before.as_ref(), &mut names, false).await?;
        let hides = |change: &Change| {
            matches!(change, Change::Read(true) | Change::Move(_) | Change::MoveTo(_) | Change::Mute(true))
        };
        if !details.is_on || !details.changes.iter().any(hides) {
            return Ok(None);
        }
        let shown = RuleDetails {
            // The hub does not know a label that is still to be made.
            changes: details.changes.iter().filter(|change| !matches!(change, Change::Label { .. })).copied().collect(),
            ..details.clone()
        };
        let tried: TriedRule = post(work, "/mail/rules/try", &shown).await?;
        let mut text = format!("{}: {}", names.fits(&details), names.changes(&details));
        if input.also_old && tried.in_inbox > 0 {
            text += &format!("\n\nThis also applies to {} conversations in the inbox.", tried.in_inbox);
        }
        if !tried.newest.is_empty() {
            let line = |line: &hub_protocol::mail::ThreadLine| {
                let from = line.people.last().map(|party| party.called()).unwrap_or_default();
                format!("- {from}: {}", shortened(&line.subject, 80))
            };
            let lines: Vec<_> = tried.newest.iter().map(line).collect();
            text += &format!("\n\nFor example:\n{}", lines.join("\n"));
        }
        Ok(Some(Request {
            keys: vec![HIDES_MAIL.into()],
            question: if before.is_some() { "Change this mail rule?" } else { "Create this mail rule?" }.into(),
            details: text,
            can_always: true,
            always: Some("rules for incoming mail".into()),
            ..Request::default()
        }))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let before = before(work, &input).await?;
        if input.remove {
            let rule = before.ok_or_else(|| Failure("Say which rule".into()))?;
            let id = rule.id;
            let told = ChangedThing::new(How::Deleted, "rule", id, Names::of(work).await?.fits(&rule.details));
            work.can_go_back(Back::NewMailRule { details: rule.details, task: rule.task }, vec![told]).await?;
            let _: Value = ask(&work.account, "DELETE", format!("/mail/rules/{id}"), None::<&()>).await?;
            return Ok("Removed. What it did stays.".into());
        }
        let mut names = Names::of(work).await?;
        let details = details(work, &input, before.as_ref(), &mut names, true).await?;
        if work.is_unasked() {
            let mailboxes: Vec<Mailbox> = get(work, "/mail/mailboxes").await?;
            for mailbox in mailboxes.iter().filter(|one| details.mailbox.is_none_or(|only| only == one.id)) {
                may_act_in(work, mailbox.id)?;
            }
        }
        let rule: Rule = match &before {
            Some(before) => ask(&work.account, "PUT", format!("/mail/rules/{}", before.id), Some(&details)).await?,
            None => {
                post(work, "/mail/rules", &NewRule { details, also_old: input.also_old, task: work.task() }).await?
            }
        };
        let (how, back) = match before {
            Some(before) => (How::Changed, Back::MailRuleWas { id: rule.id, details: before.details }),
            None => (How::Added, Back::MailRule { id: rule.id }),
        };
        let told = ChangedThing::new(how, "rule", rule.id, names.fits(&rule.details));
        work.can_go_back(back, vec![told.with("Action", None, Said::from(names.changes(&rule.details)))]).await?;
        let mut text = format!("Rule {}. {}: {}.", rule.id, names.fits(&rule.details), names.changes(&rule.details));
        if input.also_old {
            text += &match rule.details.fits.about.trim().is_empty() {
                true => format!(" It was used for {} conversations that were in the inbox.", rule.times),
                false => " The conversations in the inbox are being checked now.".into(),
            };
        }
        Ok(Output::new(text, Secrecy::Own))
    }
}

#[derive(Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Old {
    #[default]
    Keep,
    Archive,
    Trash,
}

#[derive(Deserialize, JsonSchema)]
pub struct UnsubscribeInput {
    /// The addresses of the senders, from look_at_mail_settings.
    senders: Vec<String>,
    /// What happens with everything that they have sent so far.
    #[serde(default)]
    old_mail: Old,
}

pub struct UnsubscribeFrom;

impl Job for UnsubscribeFrom {
    type Input = UnsubscribeInput;
    const NAME: &'static str = "unsubscribe";
    const ABOUT: &'static str = "Unsubscribes the person from newsletters, as many at once as you like. The hub shows \
        them the list and asks automatically, so do not ask as well. Leave out what they seem to read or need, such as \
        receipts, and say so. For senders who go on, make a rule that blocks them.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match input.senders.as_slice() {
            [one] => format!("Unsubscribing from {}", shortened(one, 60)),
            all => format!("Unsubscribing from {} newsletters", all.len()),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    /// It goes out in their name, and tells the sender that somebody reads mail at this address.
    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let (found, _) = chosen(work, input).await?;
        if found.is_empty() {
            return Ok(None);
        }
        let line =
            |one: &Subscription| format!("- {} ({} emails in half a year, {} read)", one.from, one.mails, one.read);
        let mut details = found.iter().map(line).collect::<Vec<_>>().join("\n");
        details += match input.old_mail {
            Old::Keep => "",
            Old::Archive => "\n\nTheir old emails are archived.",
            Old::Trash => "\n\nTheir old emails are moved to the trash.",
        };
        let question = match found.as_slice() {
            [one] => format!("Unsubscribe from {}?", one.from.called()),
            all => format!("Unsubscribe from these {} newsletters?", all.len()),
        };
        Ok(Some(Request { question, details, ..Request::default() }))
    }

    async fn sent(work: &Work, input: &Self::Input) -> Result<Vec<Sent>, Failure> {
        let (found, _) = chosen(work, input).await?;
        let sent = found.into_iter().map(|one| Sent { to: one.from.address, what: "Request to unsubscribe".into() });
        Ok(sent.collect())
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let (found, mut lines) = chosen(work, &input).await?;
        let moves_old = match input.old_mail {
            Old::Keep => None,
            Old::Archive => Some(FolderRole::Archive),
            Old::Trash => Some(FolderRole::Trash),
        };
        for one in found {
            let stop = StopSubscription { address: one.from.address.clone(), moves_old };
            let done = post::<Value>(work, "/mail/subscriptions/stop", &stop).await;
            lines.push(match done {
                Ok(_) => format!("- {}: unsubscribed. It can take them a few days", one.from),
                Err(Failure(why)) => format!("- {}: failed. {why}", one.from),
            });
        }
        Ok(Output::new(lines.join("\n"), Secrecy::Own))
    }
}

/// Those that the hub can stop, and a line for each of the others.
async fn chosen(work: &Work, input: &UnsubscribeInput) -> Result<(Vec<Subscription>, Vec<String>), Failure> {
    if input.senders.is_empty() {
        return Err(Failure("Say which senders".into()));
    }
    let mut known: Vec<Subscription> = get(work, "/mail/subscriptions").await?;
    let mailboxes: Vec<Mailbox> = get(work, "/mail/mailboxes").await?;
    let (mut found, mut lines) = (vec![], vec![]);
    for sender in &input.senders {
        let sender = sender.trim().trim_end_matches('>').rsplit('<').next().unwrap_or_default();
        let at = known.iter().position(|one| one.from.address.eq_ignore_ascii_case(sender));
        match at.map(|at| known.swap_remove(at)) {
            None => lines.push(format!("- {sender}: there is no newsletter from this address")),
            Some(one) => match &one.how {
                // Nobody should be asked about something that cannot happen.
                Unsubscribe::ByHub => match mailboxes.iter().find(|mailbox| mailbox.id == one.mailbox).map(may_send) {
                    Some(Err(Failure(why))) => lines.push(format!("- {}: not possible. {why}", one.from)),
                    _ => found.push(one),
                },
                Unsubscribe::OnPage { address } => {
                    lines.push(format!("- {}: only stops on their page, {address}", one.from));
                }
            },
        }
    }
    Ok((found, lines))
}

fn written_away(away: &Away, zone: &jiff::tz::TimeZone) -> String {
    let until = away.until.map(|at| format!(" until {}", clock::written_briefly(at, zone)));
    let whom = if away.only_known { "people they have written to" } else { "everyone who writes" };
    let from = clock::written_briefly(away.from, zone);
    format!("on from {from}{}, to {whom}:\n{}", until.unwrap_or_default(), away.text)
}

#[derive(Deserialize, JsonSchema)]
pub struct AutomaticReplyInput {
    /// The address of the mailbox, if they have several.
    #[serde(default)]
    mailbox: Option<String>,
    /// Turns it off.
    #[serde(default)]
    off: bool,
    /// What it says, in the person's name. It gets the same text to everybody, so leave out what strangers should not
    /// know, such as that nobody is at home.
    #[serde(default)]
    text: String,
    /// Local time, such as 2026-07-01T00:00. Now when left out.
    #[serde(default)]
    from: Option<String>,
    /// The first moment at which it is off again. It goes on until somebody turns it off when left out.
    #[serde(default)]
    until: Option<String>,
    /// Also to senders they have never written to.
    #[serde(default)]
    also_strangers: bool,
}

async fn mailbox_and_away(work: &Work, input: &AutomaticReplyInput) -> Result<(Mailbox, Option<Away>), Failure> {
    let mut mailboxes: Vec<Mailbox> = get(work, "/mail/mailboxes").await?;
    let mailbox = match &input.mailbox {
        Some(address) => mailbox_called(&mailboxes, address)?.clone(),
        None if mailboxes.len() == 1 => mailboxes.remove(0),
        None => return Err(Failure("They have several mailboxes. Say which one".into())),
    };
    may_send(&mailbox)?;
    if input.off {
        return Ok((mailbox, None));
    }
    if input.text.trim().is_empty() {
        return Err(Failure("Say what the reply says".into()));
    }
    let zone = zone(work).await?;
    let read = |at: &Option<String>| at.as_deref().map(|at| clock::read(at, &zone)).transpose().map_err(Failure);
    let away = Away {
        from: read(&input.from)?.unwrap_or_else(Timestamp::now),
        until: read(&input.until)?,
        text: input.text.trim().into(),
        only_known: !input.also_strangers,
    };
    Ok((mailbox, Some(away)))
}

pub struct SetAutomaticReply;

impl Job for SetAutomaticReply {
    type Input = AutomaticReplyInput;
    const NAME: &'static str = "set_automatic_reply";
    const ABOUT: &'static str = "Turns on an automatic reply for a mailbox, such as for a vacation, or turns it off. \
        Everyone gets it once in a few days, and newsletters never. The hub shows it to the person and asks \
        automatically, so do not ask as well.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        if input.off { "Turning off automatic replies" } else { "Turning on automatic replies" }.into()
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let (mailbox, Some(away)) = mailbox_and_away(work, input).await? else { return Ok(None) };
        Ok(Some(Request {
            question: format!("Turn on automatic replies for {}?", mailbox.address),
            details: written_away(&away, &zone(work).await?),
            ..Request::default()
        }))
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let (mailbox, away) = mailbox_and_away(work, &input).await?;
        let path = format!("/mail/mailboxes/{}/away", mailbox.id);
        let _: Mailbox = ask(&work.account, "PUT", path, Some(&away)).await?;
        Ok(if away.is_some() { "Automatic replies are on." } else { "Automatic replies are off." }.into())
    }
}

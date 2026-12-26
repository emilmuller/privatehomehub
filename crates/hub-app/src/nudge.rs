//! Getting somebody's attention, also while the app is behind other windows or has none: with the notifications of the
//! system, so that they follow its rules, such as for quiet hours, and can be found again in its list.
//!
//! There are few of them. They are only for what somebody would be sorry to miss, and never for what is in front of
//! them or what they just did themselves.
//!
//! Other people may be looking at the screen, or find the list later. So each of them [`Says`] what it is about in three
//! ways, and the person chooses how much of it there is to read.
//!
//! Each comes from the app that it belongs to, such as Messages, and not from the hub as a whole.

#[cfg(windows)]
mod toast;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{App, Global, SharedString};
use hub_ui::{Icon, Sign};
use serde::{Deserialize, Serialize};

use crate::{app_id_of, own_folder, thing};

type Then = Rc<dyn Fn(&mut App)>;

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
    fn app(self) -> Option<&'static str> {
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
    pub title: SharedString,
    /// They may be read much later, so they say when something is and not how long that takes.
    pub words: SharedString,
}

pub fn line(title: impl Into<SharedString>, words: impl Into<SharedString>) -> Line {
    Line { title: title.into(), words: words.into() }
}

impl Says {
    /// Something that somebody wrote. `what` is the kind of thing it is, such as "New message".
    pub fn from(name: impl Into<SharedString>, words: impl Into<SharedString>, what: &'static str) -> Self {
        let name = name.into();
        Self { everything: line(name.clone(), words), name: line(name, what), nothing: line(what, "") }
    }

    /// Nothing that other people should not read, such as what the app says about itself.
    pub fn openly(title: impl Into<SharedString>, words: impl Into<SharedString>) -> Self {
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

/// Something worth looking up for.
#[derive(Clone)]
pub struct Nudge {
    /// Another one with the same id takes its place, and [`take_back`] finds it.
    pub id: SharedString,
    pub about: About,
    pub says: Says,
    /// What a click on it does. Going somewhere brings a window to the front, or opens one.
    pub open: Then,
    /// A second thing to do without opening the app.
    pub or: Option<Or>,
}

#[derive(Clone)]
pub enum Or {
    /// A button with this on it, such as for being told again later.
    Press(SharedString, Then),
    /// Somebody can answer right there, if the system has that and they can read what they answer to.
    Reply(Rc<dyn Fn(String, &mut App)>),
}

/// From this many of one kind on, within a while, they become one.
const MANY: usize = 3;
const WHILE: Duration = Duration::from_secs(5 * 60);
/// Somebody who writes ten messages in a row makes one sound and not ten: for this long, nothing new comes up about a
/// chat that is up already, or about all of them.
const BREATH: Duration = Duration::from_secs(60);
/// Many of one of these become one that stands for all of them.
const MERGE: [About; 4] = [About::Messages, About::Mail, About::Assistant, About::Posts];
#[derive(Default)]
struct Nudges {
    /// Those that the system has and when each came up, the newest last.
    up: Vec<(Nudge, Instant)>,
    /// Kinds of which there is only one for all of them now, and when that came up.
    together: BTreeMap<About, Instant>,
    /// Kinds of which something came while there was to be rest.
    late: BTreeSet<About>,
    chosen: Chosen,
    /// Somebody else has one of these for as long as others see the screen.
    watched: Rc<()>,
    #[cfg(windows)]
    toasts: Option<toast::Toasts>,
}

/// What a person wants on this computer.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Chosen {
    off: BTreeSet<About>,
    reveals: Reveals,
}

/// Others see the screen, for as long as this is there.
pub struct Watched {
    _watched: Rc<()>,
}

impl Global for Nudges {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(Nudges::default());
    listen(cx);
}

/// What somebody did with one that is up.
enum Did {
    Open,
    Press,
    Reply(String),
}

fn answer(tag: &str, did: Did, cx: &mut App) {
    let Some(nudge) = find(tag, cx) else { return };
    if let Some(about) = all_of(tag) {
        forget_kind(about, cx);
    } else {
        take_back(&nudge.id, cx);
    }
    // Whatever it does may ask for the app, too.
    cx.defer(move |cx| match (did, nudge.or) {
        (Did::Press, Some(Or::Press(_, then))) => then(cx),
        (Did::Reply(words), Some(Or::Reply(send))) if !words.trim().is_empty() => send(words, cx),
        _ => (nudge.open)(cx),
    });
}

#[cfg(windows)]
fn listen(cx: &mut App) {
    use futures::StreamExt as _;

    let (toasts, mut done) = match toast::Toasts::new() {
        Ok(new) => new,
        Err(error) => return tracing::warn!(%error, "there are no notifications"),
    };
    cx.global_mut::<Nudges>().toasts = Some(toasts);
    cx.spawn(async move |cx| {
        while let Some((tag, did)) = done.next().await {
            let did = match did {
                toast::Did::Open => Did::Open,
                toast::Did::Press => Did::Press,
                toast::Did::Reply(words) => Did::Reply(words),
            };
            cx.update(|cx| answer(&tag, did, cx));
        }
    })
    .detach();
}

#[cfg(not(windows))]
fn listen(cx: &mut App) {
    cx.on_system_notification_response(|response, cx| {
        let did = if response.action_id.is_some() { Did::Press } else { Did::Open };
        answer(&response.tag, did, cx);
    });
}

/// Has the system show it.
#[cfg(windows)]
fn put_up(about: About, tag: SharedString, line: Line, or: Option<&Or>, cx: &mut App) {
    use toast::{Button, From, Manner, Toast};

    let (id, name, icon) = sender(about, cx);
    let toast = Toast {
        from: From { id, name, icon, painter: hub_ui::IconPainter::of(cx) },
        tag,
        line,
        manner: match about {
            About::Danger => Manner::Alarm,
            About::Messages => Manner::Message,
            About::Mail => Manner::Mail,
            About::Reminders => Manner::Reminder,
            About::Assistant | About::Attention | About::Homes | About::Posts | About::App => Manner::Plain,
        },
        button: or.map(|or| match or {
            Or::Press(label, _) => Button::Press(label.clone()),
            Or::Reply(_) => Button::Reply,
        }),
    };
    if let Some(toasts) = &cx.global::<Nudges>().toasts {
        toasts.show(toast);
    }
}

#[cfg(not(windows))]
fn put_up(about: About, tag: SharedString, line: Line, or: Option<&Or>, cx: &mut App) {
    use gpui_kit::{SystemNotification, SystemNotificationAction};

    let (id, name, _) = sender(about, cx);
    // It is asked for with each of them.
    cx.set_app_identity(&id, &name);
    let button = match or {
        Some(Or::Press(label, _)) => Some(SystemNotificationAction { id: "press".into(), label: label.clone() }),
        Some(Or::Reply(_)) | None => None,
    };
    let Line { title, words } = line;
    cx.show_system_notification(SystemNotification { tag, title, body: words, actions: button.into_iter().collect() });
}

fn put_down(tag: &SharedString, cx: &App) {
    #[cfg(windows)]
    if let Some(toasts) = &cx.global::<Nudges>().toasts {
        toasts.dismiss(tag.clone());
    }
    #[cfg(not(windows))]
    cx.dismiss_system_notification(tag).detach();
}

/// What the system knows the app by that something comes from, with its name and its icon.
fn sender(about: About, cx: &mut App) -> (String, SharedString, Icon) {
    let app = about.app().and_then(|key| Some((key, thing(key, cx)?)));
    match app {
        Some((key, app)) if let Sign::Icon(icon) = app.sign => (app_id_of(Some(key)), app.title, icon),
        _ => (app_id_of(None), "Private Home Hub".into(), Icon::Named("homehub")),
    }
}

/// From now on, it goes by what the person who has come in wants.
pub(crate) fn enter(cx: &mut App) {
    let read = || serde_json::from_slice(&fs::read(file(cx)?).ok()?).ok();
    let chosen = read().unwrap_or_default();
    cx.global_mut::<Nudges>().chosen = chosen;
}

pub fn nudge(nudge: Nudge, cx: &mut App) {
    let (about, id) = (nudge.about, nudge.id.clone());
    let reveals = reveals(cx);
    let line = nudge.says.line(reveals).clone();
    let nudges = cx.global_mut::<Nudges>();
    if nudges.chosen.off.contains(&about) {
        return;
    }
    let before = nudges.up.extract_if(.., |(other, _)| other.id == id).last().map(|(_, since)| since);
    let calm = about == About::Messages && before.is_some_and(|since| since.elapsed() < BREATH);
    nudges.up.push((nudge.clone(), before.filter(|_| calm).unwrap_or_else(Instant::now)));
    let kind = || nudges.up.iter().filter(|(other, _)| other.about == about);
    // Reminders are for different moments, so each of them counts.
    let merges = MERGE.contains(&about);
    if nudges.together.contains_key(&about) {
        return show_together_when_calm(about, cx);
    }
    if merges && kind().filter(|(_, since)| since.elapsed() < WHILE).count() >= MANY {
        let alone: Vec<_> = kind().map(|(other, _)| other.id.clone()).collect();
        for id in alone {
            put_down(&id, cx);
        }
        return show_together(about, cx);
    }
    if calm {
        return;
    }
    let or = nudge.or.as_ref().filter(|or| matches!(or, Or::Press(..)) || reveals == Reveals::Everything);
    put_up(about, id, line, or, cx);
}

/// Several of one kind that come up at the same moment, as one.
pub fn nudge_all(all: Vec<Nudge>, cx: &mut App) {
    let Some(about) = all.first().map(|first| first.about).filter(|_| all.len() > 1) else {
        return all.into_iter().for_each(|one| nudge(one, cx));
    };
    let nudges = cx.global_mut::<Nudges>();
    if nudges.chosen.off.contains(&about) {
        return;
    }
    nudges.up.retain(|(other, _)| all.iter().all(|one| one.id != other.id));
    nudges.up.extend(all.into_iter().map(|one| (one, Instant::now())));
    show_together_when_calm(about, cx);
}

fn show_together_when_calm(about: About, cx: &mut App) {
    let since = cx.global::<Nudges>().together.get(&about);
    match since.and_then(|since| BREATH.checked_sub(since.elapsed())) {
        Some(left) => catch_up(about, left, cx),
        None => show_together(about, cx),
    }
}

/// Shows what came in the meantime once there was some rest, unless somebody has seen it by then.
fn catch_up(about: About, rest: Duration, cx: &mut App) {
    if !cx.global_mut::<Nudges>().late.insert(about) {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(rest).await;
        cx.update(|cx| {
            let nudges = cx.global_mut::<Nudges>();
            nudges.late.remove(&about);
            let Some(shown) = nudges.together.get(&about) else { return };
            if nudges.up.iter().any(|(nudge, since)| nudge.about == about && since > shown) {
                show_together(about, cx);
            }
        })
    })
    .detach();
}

fn show_together(about: About, cx: &mut App) {
    let reveals = reveals(cx);
    let nudges = cx.global_mut::<Nudges>();
    nudges.together.insert(about, Instant::now());
    let all = nudges.up.iter().rev().map(|(nudge, _)| nudge).filter(|nudge| nudge.about == about);
    let line = together(about, all.map(|nudge| &nudge.says), reveals);
    put_up(about, tag_of(about), line, None, cx);
}

/// One for all of a kind, the newest first: who they are from, or what they say if all are from the same.
fn together<'a>(about: About, all: impl Iterator<Item = &'a Says>, reveals: Reveals) -> Line {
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
        if !from.contains(&line.title.as_ref()) {
            from.push(&line.title);
        }
        if !words.contains(&line.words.as_ref()) {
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

fn tag_of(about: About) -> SharedString {
    format!("all-{about:?}").into()
}

fn all_of(tag: &str) -> Option<About> {
    MERGE.into_iter().find(|about| tag_of(*about) == tag)
}

/// The nudge that somebody clicked, or the newest of those that are one.
fn find(tag: &str, cx: &App) -> Option<Nudge> {
    let up = cx.global::<Nudges>().up.iter().map(|(nudge, _)| nudge);
    match all_of(tag) {
        Some(about) => up.rev().find(|nudge| nudge.about == about).cloned(),
        None => up.rev().find(|nudge| nudge.id == tag).cloned(),
    }
}

/// It is no longer true, or somebody has seen to it, maybe on another device.
pub fn take_back(id: &str, cx: &mut App) {
    let nudges = cx.global_mut::<Nudges>();
    let Some(at) = nudges.up.iter().position(|(nudge, _)| nudge.id == id) else { return };
    let about = nudges.up.remove(at).0.about;
    if !nudges.together.contains_key(&about) {
        put_down(&SharedString::from(id.to_owned()), cx);
    } else if !nudges.up.iter().any(|(nudge, _)| nudge.about == about) {
        forget_kind(about, cx);
    }
}

fn forget_kind(about: About, cx: &mut App) {
    let nudges = cx.global_mut::<Nudges>();
    let gone: Vec<_> = nudges.up.extract_if(.., |(nudge, _)| nudge.about == about).map(|(nudge, _)| nudge.id).collect();
    if nudges.together.remove(&about).is_some() {
        put_down(&tag_of(about), cx);
    } else {
        for id in gone {
            put_down(&id, cx);
        }
    }
}

/// Which ones there are.
pub fn nudges(cx: &App) -> Vec<SharedString> {
    cx.global::<Nudges>().up.iter().map(|(nudge, _)| nudge.id.clone()).collect()
}

/// Takes all of them away, so that nobody reads what was meant for somebody else.
pub(crate) fn hush(cx: &mut App) {
    let all = [
        About::Messages,
        About::Mail,
        About::Reminders,
        About::Assistant,
        About::Attention,
        About::Homes,
        About::Posts,
        About::App,
        About::Danger,
    ];
    for about in all {
        forget_kind(about, cx);
    }
}

/// How much of what comes in may be on the screen right now. Anything that comes up by itself has to ask.
pub fn reveals(cx: &App) -> Reveals {
    match cx.global::<Nudges>().chosen.reveals {
        _ if is_watched(cx) => Reveals::Nothing,
        chosen if is_screen_locked() => chosen.min(Reveals::Name),
        chosen => chosen,
    }
}

/// What the person has chosen, for when nobody else is known to look.
pub fn chosen_to_reveal(cx: &App) -> Reveals {
    cx.global::<Nudges>().chosen.reveals
}

pub fn choose_to_reveal(reveals: Reveals, cx: &mut App) {
    let before = std::mem::replace(&mut cx.global_mut::<Nudges>().chosen.reveals, reveals);
    // The list of the system still has those that say more.
    if reveals < before {
        hush(cx);
    }
    save(cx);
}

/// Whether others see the screen right now.
pub fn is_watched(cx: &App) -> bool {
    Rc::strong_count(&cx.global::<Nudges>().watched) > 1
}

/// Somebody lets others see the screen, such as in a call. Whoever does that draws all windows again when it begins and
/// when it ends, because what they show can depend on it.
pub fn others_watch(cx: &App) -> Watched {
    Watched { _watched: cx.global::<Nudges>().watched.clone() }
}

/// Whether the screen is locked. Windows shows notifications there, with everything in them unless somebody changes that for
/// each app. Other systems hide the words there themselves.
pub fn is_screen_locked() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{QUNS_NOT_PRESENT, SHQueryUserNotificationState};
        // SAFETY: only asks.
        #[allow(unsafe_code)]
        let state = unsafe { SHQueryUserNotificationState() };
        state.is_ok_and(|state| state == QUNS_NOT_PRESENT)
    }
    #[cfg(not(windows))]
    false
}

/// Whether this computer tells about these.
pub fn tells_about(about: About, cx: &App) -> bool {
    !cx.global::<Nudges>().chosen.off.contains(&about)
}

pub fn tell_about(about: About, tells: bool, cx: &mut App) {
    let nudges = cx.global_mut::<Nudges>();
    if tells {
        nudges.chosen.off.remove(&about);
    } else {
        nudges.chosen.off.insert(about);
        forget_kind(about, cx);
    }
    save(cx);
}

fn save(cx: &App) {
    let write = || {
        let file = file(cx).ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::write(file, serde_json::to_vec_pretty(&cx.global::<Nudges>().chosen)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "what to tell about could not be saved");
    }
}

fn file(cx: &App) -> Option<PathBuf> {
    Some(own_folder(cx)?.join("notifications.json"))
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

    #[test]
    fn what_was_not_chosen_yet_hides_the_words() {
        let chosen: Chosen = serde_json::from_str(r#"{"off":["mail"]}"#).unwrap();
        assert_eq!(chosen.reveals, Reveals::Name);
        assert!(chosen.off.contains(&About::Mail));
    }
}

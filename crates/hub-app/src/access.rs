//! Who can see something and where it is kept, in the same small sign wherever the app shows anything.
//!
//! [`AccessChip`] says it in a word or two. Whoever rests on it or clicks it gets the whole of it on a card: who that is by
//! name, other homes, what the assistant can read and where that goes, apps, the place where it is stored, and who added
//! it. The card is also where they change it.
//!
//! What somebody saved a while ago can be for others by now. [`stands`] says how it is, for lists of such things.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, ElementId, Entity, SharedString, Window, div, px};
use hub_client::{
    Session,
    protocol::{
        Audience,
        access::{Access, Added, AppMay, AssistantMay, Kept, KeptIn, SeenElsewhere, SharedAs, Standing, Unasked},
        homes,
        mail::MAIL,
        search::Named,
    },
};
use hub_ui::{ActiveStyle, AssistantIcon, Button, Close, Icon, Kind, Peek, StyledText};
use hub_views::ai_sees::with_provider;
use uuid::Uuid;

use crate::{
    Account, HomePeople, Loaded, OtherHomes, ToShare, ask_for_whom, can_undo, did_not_work, faces, go_to, keep,
    news::on_news,
    online, online_aside, seen_by, seen_by_icon, seen_by_members, share,
    words::{ago, and, capital, listed},
};

/// How wide the card is.
const WIDTH: f32 = 348.;

/// Many of them come into view at once, and the hub is only asked one time.
const GATHER: Duration = Duration::from_millis(30);

/// One line on the card, for what the hub doesn't know anything about by itself, such as a chat.
#[derive(Clone)]
pub struct Fact {
    pub icon: Icon,
    pub words: SharedString,
}

impl Fact {
    pub fn new(icon: Icon, words: impl Into<SharedString>) -> Self {
        Self { icon, words: words.into() }
    }

    /// Where everything is that isn't a file.
    pub fn in_the_database() -> Self {
        Self::new(Icon::Server, kept_at(&KeptIn::Database))
    }

    /// For what is read by the people who are in it, and by nobody on the way.
    pub fn end_to_end() -> Self {
        Self::new(Icon::Lock, kept_at(&KeptIn::Devices))
    }
}

#[derive(Clone)]
enum About {
    /// The hub is asked for everything once somebody wants to see it.
    Thing(Named),
    Facts {
        people: SharedString,
        facts: Rc<[Fact]>,
        change: Option<Change>,
    },
}

/// What happens when somebody lets other people at home see something.
type Change = Rc<dyn Fn(Audience, &mut Window, &mut App)>;

/// Who can see something, in a word or two. More is on a card behind it.
#[derive(IntoElement)]
pub struct AccessChip {
    id: ElementId,
    audience: Audience,
    words: Option<SharedString>,
    about: About,
    look: ChipLook,
}

#[derive(Clone, Copy, PartialEq)]
enum ChipLook {
    Bordered,
    Plain,
    Icon,
}

impl AccessChip {
    /// For something in the hub. `audience` is what is known of it already, and how it is now replaces that.
    pub fn new(id: impl Into<ElementId>, which: Named, audience: Audience) -> Self {
        Self { id: id.into(), audience, words: None, about: About::Thing(which), look: ChipLook::Bordered }
    }

    /// For what the hub doesn't keep as a thing. `people` are those who can see it, and `facts` say the rest.
    pub fn of(
        id: impl Into<ElementId>,
        audience: Audience,
        people: impl Into<SharedString>,
        facts: impl IntoIterator<Item = Fact>,
    ) -> Self {
        let about = About::Facts { people: people.into(), facts: facts.into_iter().collect(), change: None };
        Self { id: id.into(), audience, words: None, about, look: ChipLook::Bordered }
    }

    /// The same for whoever is in the audience, and nobody else.
    pub fn for_all_of(
        id: impl Into<ElementId>,
        audience: Audience,
        facts: impl IntoIterator<Item = Fact>,
        cx: &App,
    ) -> Self {
        Self::of(id, audience, people(audience, cx), facts)
    }

    /// Offers to let other people at home see it, for what the hub doesn't keep as a thing.
    pub fn on_change(mut self, act: impl Fn(Audience, &mut Window, &mut App) + 'static) -> Self {
        if let About::Facts { change, .. } = &mut self.about {
            *change = Some(Rc::new(act));
        }
        self
    }

    /// Other words than those for the audience, such as “This chat”.
    pub fn words(mut self, words: impl Into<SharedString>) -> Self {
        self.words = Some(words.into());
        self
    }

    /// Without a line around it, for a line of small text.
    pub fn plain(mut self) -> Self {
        self.look = ChipLook::Plain;
        self
    }

    /// Only the icon, beside something small that has many others around it.
    pub fn icon_only(mut self) -> Self {
        self.look = ChipLook::Icon;
        self
    }
}

impl RenderOnce for AccessChip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, audience, words, about, look } = self;
        let now = match &about {
            About::Thing(which) => stands(which, cx).flatten(),
            About::Facts { .. } => None,
        };
        let audience = now.as_ref().map_or(audience, |now| now.audience);
        let homes = now.and_then(|now| homes_in_short(&now.homes, cx));
        let words = words.unwrap_or_else(|| seen_by(audience, cx));
        let style = cx.style();
        let c = &style.colors;
        let chip = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .max_w(px(260.))
            .text_caption(&style)
            .text_color(c.text_secondary)
            .child(seen_by_icon(audience).size(px(12.)).flex_none())
            .when(look != ChipLook::Icon, |this| this.child(div().min_w_0().truncate().child(words.clone())))
            // Nobody should take something for theirs alone that another home can see as well.
            .children(homes.clone().map(|homes| {
                let sign = Icon::Named("homes").size(px(12.)).flex_none();
                let name = (look != ChipLook::Icon).then(|| div().truncate().child(homes));
                div().flex().min_w_0().items_center().gap(px(4.)).child(sign).children(name)
            }));
        let chip = match look {
            ChipLook::Plain | ChipLook::Icon => chip,
            ChipLook::Bordered => chip
                .h(px(22.))
                .px(px(8.))
                .rounded_full()
                .border_1()
                .border_color(c.divider)
                .hover(|this| this.bg(c.subtle_hover).text_color(c.text)),
        };
        let label = match homes {
            Some(homes) => format!("Visible to: {words}, {homes}"),
            None => format!("Visible to: {words}"),
        };
        Peek::new(id, label, chip).card(move |close, window, cx| match &about {
            About::Thing(which) => thing_card(which, audience, close, window, cx),
            About::Facts { people, facts, change } => {
                let change = change.as_ref().map(|act| {
                    let act = act.clone();
                    ask_button(audience, close, move |audience, window, cx| act(audience, window, cx))
                });
                let head = head(audience, words.clone(), people.clone(), change, cx);
                let lines = facts.iter().map(|fact| line(fact.icon, fact.words.clone(), cx)).collect::<Vec<_>>();
                card(head, lines, None, close).into_any_element()
            }
        })
    }
}

/// What the hub says about one thing while its card is there.
struct Looked {
    access: Loaded<Access>,
}

impl Looked {
    fn new(which: Named, cx: &mut Context<Self>) -> Self {
        // Anything can be a reason for it to be different: another group, an app, a backup.
        Loaded::follow_closely(
            cx,
            &[homes::HOMES],
            |this: &mut Self| &mut this.access,
            move |session| {
                let which = which.clone();
                async move { session.access(&which).await }
            },
            |_| true,
        );
        Self { access: Loaded::Loading }
    }
}

fn thing_card(which: &Named, audience: Audience, close: &Close, window: &mut Window, cx: &mut App) -> AnyElement {
    let key = SharedString::from(format!("access-{}-{}", which.source, which.id));
    let looked = window.use_keyed_state(key, cx, |_, cx| Looked::new(which.clone(), cx));
    let (access, trouble) = match &looked.read(cx).access {
        Loaded::Ready(access) => (Some(access.clone()), None),
        Loaded::Failed(why) => (None, Some(why.clone())),
        Loaded::Loading => (None, None),
    };
    let audience = access.as_ref().map_or(audience, |access| access.audience);
    let change = access.as_ref().and_then(|access| change_button(access, close));
    let head = head(audience, seen_by(audience, cx), people(audience, cx), change, cx);
    let Some(access) = access else {
        let words = trouble.unwrap_or_else(|| "Loading…".into());
        // As much room as it needs in a moment, so that nothing jumps.
        return card(head, vec![line(Icon::Info, words, cx)], None, close).min_h(px(220.)).into_any_element();
    };
    let lines = facts_of(&access, cx).into_iter().map(|(icon, words)| match icon {
        Some(icon) => line(icon, words, cx),
        None => line_with(AssistantIcon::new("access-assistant", px(15.)).into_any_element(), words, cx),
    });
    let lines = lines.collect();
    let share = access.shared_as.as_ref().filter(|shared| shared.can_move || shared.why_not.is_none()).map(|shared| {
        let to_share = ToShare::new(shared.area.clone(), &shared.item, access.name.clone());
        let close = close.clone();
        Button::new("access-share", "Share…").small().icon(Icon::Named("share")).on_click(move |_, window, cx| {
            close.now(cx);
            share(to_share.clone(), window, cx);
        })
    });
    card(head, lines, share, close).into_any_element()
}

/// Lets other people at home see it, if that can be chosen.
fn change_button(access: &Access, close: &Close) -> Option<Button> {
    let SharedAs { area, item, .. } = access.shared_as.clone().filter(|shared| shared.can_move)?;
    let now = access.audience;
    Some(ask_button(now, close, move |audience, _, cx| show_to(area.clone(), item.clone(), now, audience, cx)))
}

fn ask_button(now: Audience, close: &Close, act: impl Fn(Audience, &mut Window, &mut App) + 'static) -> Button {
    let (close, act) = (close.clone(), Rc::new(act));
    Button::new("access-change", "Change").small().opens_menu().on_click(move |event, window, cx| {
        let (close, act) = (close.clone(), act.clone());
        let choose = move |audience: Audience, window: &mut Window, cx: &mut App| {
            close.now(cx);
            act(audience, window, cx);
        };
        ask_for_whom(event.position(), Some(now), choose, window, cx);
    })
}

/// Lets these people see something from now on, and nobody else.
fn show_to(area: String, item: String, was: Audience, audience: Audience, cx: &mut App) {
    if was == audience {
        return;
    }
    let session = Account::session(cx);
    let answer = {
        let (area, item) = (area.clone(), item.clone());
        online(cx, async move { session.show_to(&area, &item, audience).await })
    };
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(()) => {
                can_undo(move |session: Session| async move { session.show_to(&area, &item, was).await }, cx);
                Standings::of(cx).update(cx, Standings::all_may_differ);
            }
            Err(error) => did_not_work("Couldn't change who can see it.", &error, cx),
        });
    })
    .detach();
}

fn card(head: Div, lines: Vec<Div>, share: Option<Button>, close: &Close) -> Div {
    let close = close.clone();
    // What it means that something is private, and who could still get at it.
    let about = Button::new("access-about", "About privacy").small().kind(Kind::Subtle).on_click(move |_, _, cx| {
        close.now(cx);
        go_to("privacy", cx);
    });
    div()
        .w(px(WIDTH))
        .p(px(16.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(head)
        .child(div().flex().flex_col().gap(px(8.)).children(lines))
        .child(div().flex().items_center().gap(px(6.)).children(share).child(about))
}

fn head(audience: Audience, words: SharedString, people: SharedString, change: Option<Button>, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let sign = match faces(audience, 26., c.flyout, cx) {
        Some(faces) => faces.into_any_element(),
        None => div()
            .size(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(9.))
            .bg(c.accent.opacity(0.12))
            .text_color(c.accent_text)
            .child(seen_by_icon(audience).size(px(16.)))
            .into_any_element(),
    };
    div()
        .flex()
        .items_center()
        .gap(px(11.))
        .child(sign)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_caption(&style).text_color(c.text_tertiary).child("Visible to"))
                .child(div().text_strong(&style).truncate().child(words.clone()))
                .when(people != words && !people.is_empty(), |this| {
                    this.child(div().text_caption(&style).text_color(c.text_secondary).child(people))
                }),
        )
        .children(change)
}

fn line(icon: Icon, words: impl Into<SharedString>, cx: &App) -> Div {
    line_with(icon.size(px(15.)).text_color(cx.style().colors.text_tertiary).into_any_element(), words, cx)
}

fn line_with(sign: AnyElement, words: impl Into<SharedString>, cx: &App) -> Div {
    let style = cx.style();
    div()
        .flex()
        .items_start()
        .gap(px(9.))
        .text_caption(&style)
        .text_color(style.colors.text_secondary)
        .child(div().flex_none().pt(px(1.)).child(sign))
        .child(div().flex_1().min_w_0().child(words.into()))
}

/// Which other homes, in as little room as there is for it.
fn homes_in_short(homes: &[Uuid], cx: &App) -> Option<SharedString> {
    match homes {
        [] => None,
        [home] => Some(OtherHomes::name(*home, cx)),
        many => Some(format!("{} homes", many.len()).into()),
    }
}

/// Who that is by name.
fn people(audience: Audience, cx: &App) -> SharedString {
    match audience {
        Audience::Home => listed(HomePeople::with_account(cx).iter().map(|(_, name)| name)).into(),
        Audience::Private => "Only you. Administrators can't see it either.".into(),
        Audience::Circle(_) => seen_by_members(audience, cx).unwrap_or_default(),
    }
}

/// This person and `others`, who share nothing yet that only they can see.
pub fn you_and(others: &[Uuid], cx: &App) -> SharedString {
    let names = others.iter().filter_map(|id| HomePeople::name(*id, cx));
    listed(std::iter::once("You").chain(names)).into()
}

/// All the rest, each in one sentence. Without an icon it is about the assistant.
fn facts_of(access: &Access, cx: &App) -> Vec<(Option<Icon>, SharedString)> {
    let mut facts = vec![(Some(Icon::Named("homes")), other_homes(access, cx))];
    if let Some(may) = &access.assistant {
        facts.push((None, assistant(may)));
        facts.extend(may.unasked.as_ref().map(|looks| (Some(Icon::Photos), unasked(looks))));
    }
    facts.extend(apps(&access.apps).map(|words| (Some(Icon::Named("puzzle")), words)));
    facts.push((Some(Icon::Server), kept_at(&access.kept.place)));
    if access.which.source == MAIL {
        facts.push((Some(Icon::Named("mail")), "Also stored by your email provider.".into()));
    }
    facts.push((Some(Icon::Archive), backups(&access.kept)));
    facts.extend(access.added.as_ref().map(|added| (Some(Icon::Clock), added_by(added, cx))));
    facts
}

fn other_homes(access: &Access, cx: &App) -> SharedString {
    if access.homes.is_empty() {
        return match access.shared_as.as_ref().and_then(|shared| shared.why_not.as_deref()) {
            Some(_) if access.audience != Audience::Home => "Not visible to other homes.".into(),
            Some(why_not) => format!("Not visible to other homes. {why_not}.").into(),
            None => "Not visible to other homes.".into(),
        };
    }
    // One line for each way they get to it, because each ends somewhere else.
    let mut ways: Vec<(String, Vec<String>)> = Vec::new();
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
        let name = OtherHomes::name(with.home, cx).to_string();
        match ways.iter_mut().find(|(known, _)| *known == way) {
            Some((_, homes)) if homes.contains(&name) => {}
            Some((_, homes)) => homes.push(name),
            None => ways.push((way, vec![name])),
        }
    }
    let ways = ways.into_iter().filter_map(|(way, homes)| Some(format!("{} {way}.", and(&homes)?)));
    ways.collect::<Vec<_>>().join(" ").into()
}

fn assistant(may: &AssistantMay) -> SharedString {
    match (may.can_read, and(&may.sent_to)) {
        (false, _) => "Hidden from the assistant.".into(),
        (true, None) => "The assistant can read it. Its model runs at home, so nothing is sent anywhere.".into(),
        (true, Some(providers)) => format!("The assistant can read it. What it reads is sent to {providers}.").into(),
    }
}

/// Whether anything of it is read although nobody asks for that.
fn unasked(looks: &Unasked) -> SharedString {
    match looks {
        Unasked::Off => "Automatic analysis of photos is off.".into(),
        Unasked::On(model) if model.at_home => format!("Analyzed automatically by {} at home.", model.name).into(),
        Unasked::On(model) => {
            format!("Analyzed automatically. A small copy can be sent to {}.", with_provider(model)).into()
        }
    }
}

fn apps(all: &[AppMay]) -> Option<SharedString> {
    let names = |can_write: bool| and(all.iter().filter(|app| app.can_write == can_write).map(|app| &app.name));
    let write = names(true).map(|names| format!("{names} can edit it."));
    let read = names(false).map(|names| format!("{names} can view it."));
    let words: Vec<_> = write.into_iter().chain(read).collect();
    (!words.is_empty()).then(|| words.join(" ").into())
}

fn kept_at(place: &KeptIn) -> SharedString {
    match place {
        KeptIn::Database => {
            "Stored in the database on your hub. Someone with full access to that computer could read it.".into()
        }
        KeptIn::Files { place: None } => "Stored on your hub as an encrypted file.".into(),
        KeptIn::Files { place: Some(place) } => format!("Stored in {place} as an encrypted file.").into(),
        KeptIn::Devices => "End-to-end encrypted. Your hub can't read it.".into(),
    }
}

fn backups(kept: &Kept) -> SharedString {
    match and(&kept.backups) {
        Some(places) => format!("Backed up to {places}, encrypted.").into(),
        None => "Not backed up. No backup is set up.".into(),
    }
}

fn added_by(added: &Added, cx: &App) -> SharedString {
    let me = cx.global::<Account>().me.person.id;
    let by = added.by.as_ref().map(|by| if by.id == me { "you".to_owned() } else { by.name.clone() });
    let words = match (by, added.by_assistant) {
        (Some(by), true) => format!("added by the assistant for {by}"),
        (Some(by), false) => format!("added by {by}"),
        (None, true) => "added by the assistant".into(),
        (None, false) => "added".into(),
    };
    format!("{} {}.", capital(&words), ago(added.at)).into()
}

/// What is known about things that are in view somewhere, so that each is only asked for once.
#[derive(Default)]
struct Standings {
    known: HashMap<Key, Option<Standing>>,
    /// Those somebody has wanted to know since the last time that something changed.
    asked: HashSet<Key>,
    wanted: Vec<Named>,
}

type Key = (String, Uuid);

impl Standings {
    fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            on_news(cx, |this: &mut Self, changed, cx| {
                if !changed.is_sealed() {
                    this.all_may_differ(cx);
                }
            });
            Self::default()
        })
    }

    /// Whatever is still in view is asked for again.
    fn all_may_differ(&mut self, cx: &mut Context<Self>) {
        self.asked.clear();
        cx.notify();
    }

    fn want(&mut self, which: &Named, cx: &mut Context<Self>) {
        let is_first = self.wanted.is_empty();
        // Something may have changed since it was wanted the last time, a moment ago.
        if !self.wanted.contains(which) {
            self.wanted.push(which.clone());
        }
        if !is_first {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(GATHER).await;
            let Ok((wanted, answer)) = this.update(cx, |this, cx| {
                let wanted = std::mem::take(&mut this.wanted);
                let (session, which) = (Account::session(cx), wanted.clone());
                (wanted, online_aside(cx, async move { session.standing(&which).await }))
            }) else {
                return;
            };
            // Without an answer, what was known before stays.
            let Ok(found) = answer.await else { return };
            _ = this.update(cx, |this, cx| {
                let mut found: HashMap<Key, Standing> =
                    found.into_iter().map(|one| ((one.which.source.clone(), one.which.id), one)).collect();
                let mut is_different = false;
                for Named { source, id } in wanted {
                    let key = (source, id);
                    let now = found.remove(&key);
                    is_different |= this.known.get(&key) != Some(&now);
                    this.known.insert(key, now);
                }
                if is_different {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// What something is called now and who can see it. `None` until the hub has said so, and then `Some(None)` if it is gone, or
/// not for this person any more. Whoever asks while drawing is drawn again when it is different.
pub fn stands(which: &Named, cx: &mut App) -> Option<Option<Standing>> {
    let standings = Standings::of(cx);
    let key = (which.source.clone(), which.id);
    let this = standings.read(cx);
    let (now, is_asked) = (this.known.get(&key).cloned(), this.asked.contains(&key));
    if !is_asked {
        let which = which.clone();
        standings.update(cx, |this, cx| {
            this.asked.insert(key);
            this.want(&which, cx);
        });
    }
    now
}

#[cfg(test)]
mod tests {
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

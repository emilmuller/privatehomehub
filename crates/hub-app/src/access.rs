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

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, ElementId, Entity, Role, SharedString, Stateful, Window, div, px};
use hub_client::{
    Session,
    protocol::{
        Audience, Extent,
        access::{Access, KeptIn, SharedAs, Standing},
        homes,
        search::Named,
    },
};
use hub_ui::{ActiveStyle, AssistantIcon, Button, Close, Icon, Kind, LEAST_FACE, Peek, StyledText, region};
use hub_views::access::{self, kept_at};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    Account, Loaded, ToShare, audience::everyone, can_undo, did_not_work, faces, go_to, keep, news::on_news, online,
    online_aside, seen_by, seen_by_icon, share, visible::ask_who_else,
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
    /// What the people in the audience can do.
    can: &'static str,
    about: About,
    look: ChipLook,
}

const SEE: &str = "Visible to";
/// Whoever got a link, whether the family knows them or not.
const ANYONE: &str = "anyone with the link";

#[derive(Clone, Copy, PartialEq)]
enum ChipLook {
    Bordered,
    Plain,
    Icon,
}

impl AccessChip {
    /// For something in the hub. `audience` is what is known of it already, and how it is now replaces that.
    pub fn new(id: impl Into<ElementId>, which: Named, audience: Audience) -> Self {
        Self { id: id.into(), audience, words: None, can: SEE, about: About::Thing(which), look: ChipLook::Bordered }
    }

    /// For what the hub doesn't keep as a thing. `people` are those who can see it, and `facts` say the rest.
    pub fn of(
        id: impl Into<ElementId>,
        audience: Audience,
        people: impl Into<SharedString>,
        facts: impl IntoIterator<Item = Fact>,
    ) -> Self {
        let about = About::Facts { people: people.into(), facts: facts.into_iter().collect(), change: None };
        Self { id: id.into(), audience, words: None, can: SEE, about, look: ChipLook::Bordered }
    }

    /// The same for whoever is in the audience, and nobody else.
    pub fn for_all_of(
        id: impl Into<ElementId>,
        audience: Audience,
        facts: impl IntoIterator<Item = Fact>,
        cx: &App,
    ) -> Self {
        Self::of(id, audience, everyone(cx).one_by_one(audience), facts)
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

    /// For something that people don't look at, such as a computer: “Can be used by”.
    pub fn can(mut self, what: &'static str) -> Self {
        self.can = what;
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
        let Self { id, audience, words, can, about, look } = self;
        let now = match &about {
            About::Thing(which) => stands(which, cx).flatten(),
            About::Facts { .. } => None,
        };
        let audience = now.as_ref().map_or(audience, |now| now.audience);
        let by_link = now.as_ref().is_some_and(|now| now.by_link);
        let homes = now.and_then(|now| everyone(cx).homes_in_short(&now.homes));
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
            }))
            .when(by_link, |this| this.child(Icon::Link.size(px(12.)).flex_none()));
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
        let mut label = format!("{can}: {words}");
        for more in homes.into_iter().chain(by_link.then(|| ANYONE.into())) {
            label.push_str(", ");
            label.push_str(&more);
        }
        Peek::new(id, label, chip).card(move |close, window, cx| match &about {
            About::Thing(which) => thing_card(which, audience, close, window, cx),
            About::Facts { people, facts, change } => {
                let change = change.as_ref().map(|act| {
                    let act = act.clone();
                    ask_button(audience, None, close, move |audience, window, cx| act(audience, window, cx))
                });
                let head = head(can, audience, words.clone(), people.clone(), change, cx);
                let lines = facts.iter().map(|fact| line(fact.icon, fact.words.clone(), cx)).collect::<Vec<_>>();
                card(head, lines, None, close).into_any_element()
            }
        })
    }
}

/// Who can see one of many things in a list, as small as it gets. When it differs from one to the next, every line has it,
/// also those that everyone at home can see: nobody should have to guess what a line without it means.
pub fn seen_sign(id: impl Into<ElementId>, audience: Audience, cx: &App) -> Stateful<Div> {
    let words: SharedString = format!("Visible to: {}", seen_by(audience, cx)).into();
    let sign = seen_by_icon(audience).size(px(13.)).text_color(cx.style().colors.text_tertiary);
    div()
        .id(id)
        .role(Role::Image)
        .aria_label(words.clone())
        .flex_none()
        .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
        .child(sign)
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
    let head = head(SEE, audience, seen_by(audience, cx), everyone(cx).one_by_one(audience).into(), change, cx);
    let Some(access) = access else {
        let words = trouble.unwrap_or_else(|| "Loading…".into());
        // As much room as it needs in a moment, so that nothing jumps.
        return card(head, vec![line(Icon::Info, words, cx)], None, close).min_h(px(220.)).into_any_element();
    };
    let lines = access::lines(&access, &everyone(cx), &ZonedDateTime::now(), region());
    let lines = lines.into_iter().map(|(icon, words)| match icon {
        "assistant" => line_with(AssistantIcon::new("access-assistant", px(15.)).into_any_element(), words, cx),
        icon => line(Icon::Named(icon), words, cx),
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
    let SharedAs { area, item, why_stays, .. } = access.shared_as.clone().filter(|shared| shared.can_move)?;
    let now = access.audience;
    Some(ask_button(now, why_stays, close, move |audience, _, cx| {
        show_to(area.clone(), item.clone(), now, audience, cx)
    }))
}

fn ask_button(
    now: Audience,
    why_stays: Option<String>,
    close: &Close,
    act: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Button {
    let (close, act) = (close.clone(), Rc::new(act));
    Button::new("access-change", "Change").small().opens_menu().on_click(move |event, window, cx| {
        let (close, act) = (close.clone(), act.clone());
        let choose = move |audience: Audience, window: &mut Window, cx: &mut App| {
            close.now(cx);
            act(audience, window, cx);
        };
        ask_who_else(event.position(), now, why_stays.clone(), choose, window, cx);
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

fn head(
    can: &'static str,
    audience: Audience,
    words: SharedString,
    people: SharedString,
    change: Option<Button>,
    cx: &App,
) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let sign = match faces(audience, LEAST_FACE, c.flyout, cx) {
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
                .child(div().text_caption(&style).text_color(c.text_tertiary).child(can))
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
                // No number that is measured decides who may do what.
                if changed.extent() == Extent::Anything {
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

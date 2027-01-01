use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    path::PathBuf,
    rc::Rc,
};

use gpui_kit::{AnyElement, AnyView, App, BorrowAppContext, Context, Global, IntoElement, SharedString, Task, Window};
use hub_client::protocol::Audience;
use hub_ui::{Button, Icon, with_title_sign};
use uuid::Uuid;

use crate::{AccessChip, Account, Fact, Go, Handles, Reference, Taker, Thing};

/// Makes something to look at. It is made anew at every visit. [`Account::session`] gives it the session.
type Open = fn(&mut Window, &mut App) -> AnyView;

/// Looks for words, in small letters, and answers with the best things first.
pub type Find = fn(&str, &mut App) -> Task<Vec<Hit>>;

/// How to make something new in a section, in a window that shows it.
#[derive(Clone, Copy)]
pub struct Create {
    pub name: &'static str,
    pub make: fn(&mut Window, &mut App),
    /// See [`Section::also`].
    pub also: &'static str,
}

impl Create {
    pub const fn of(name: &'static str, make: fn(&mut Window, &mut App)) -> Self {
        Self { name, make, also: "" }
    }

    /// What else people type who look for it, see [`Section::also`].
    pub const fn also(mut self, also: &'static str) -> Self {
        self.also = also;
        self
    }
}

/// Something that the search for everything found.
#[derive(Clone)]
pub struct Hit {
    pub icon: Icon,
    /// Whether the icon has the accent color, because this one matters more than the others.
    pub is_accent: bool,
    pub title: SharedString,
    pub note: SharedString,
    /// Who can see it, if it is something that the hub keeps for somebody.
    pub seen_by: Option<Audience>,
    /// The words around what was found, and where the words are that somebody typed.
    pub text: SharedString,
    pub marks: Vec<Range<usize>>,
    /// How good it is, on the scale of what the hub finds. It stands among that then, and not in a group of its own.
    pub good: Option<f32>,
    /// The photo to show in place of the icon.
    pub picture: Option<Uuid>,
    /// Whether it leads to a page or an app, whose icon has its own colors.
    pub is_place: bool,
    /// Shows it, from the window that is in front.
    pub open: Go,
    /// Whether it does something with that window. Otherwise it is the same from anywhere, also if there is none.
    pub needs_window: bool,
    /// What else people type who look for it, see [`Section::also`].
    pub also: SharedString,
}

impl Hit {
    pub fn new(
        icon: Icon,
        title: impl Into<SharedString>,
        note: impl Into<SharedString>,
        open: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            icon,
            is_accent: false,
            title: title.into(),
            note: note.into(),
            seen_by: None,
            text: "".into(),
            marks: Vec::new(),
            good: None,
            picture: None,
            is_place: false,
            open: Rc::new(open),
            needs_window: true,
            also: "".into(),
        }
    }

    /// Something that has a window of its own.
    pub fn apart(
        icon: Icon,
        title: impl Into<SharedString>,
        note: impl Into<SharedString>,
        open: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self { needs_window: false, ..Self::new(icon, title, note, move |_, cx| open(cx)) }
    }

    pub fn place(mut self) -> Self {
        self.is_place = true;
        self
    }

    pub fn also(mut self, also: impl Into<SharedString>) -> Self {
        self.also = also.into();
        self
    }

    /// See [`Self::good`].
    pub fn good(mut self, good: f32) -> Self {
        self.good = Some(good);
        self
    }
}

/// A place to go in the app, such as the calendar. Every feature brings its own and Home lists them.
///
/// ```ignore
/// pub const PHOTOS: Section =
///     Section::new("photos", "Photos", Icon::Photos, |window, cx| cx.new(|cx| Photos::new(window, cx)).into())
///         .about("Photos and videos of the family");
/// ```
#[derive(Clone, Copy)]
pub struct Section {
    /// For [`go_to`]. Never shown.
    pub id: &'static str,
    pub name: &'static str,
    /// What it is for, in a few words, see [`Self::about`].
    pub about: &'static str,
    /// See [`Self::also`].
    pub also: &'static str,
    pub icon: Icon,
    /// The page. It may use everything between the navigation and the edge of the window.
    pub open: Open,
    pub administrators_only: bool,
    pub setting: bool,
    /// Something else leads there already, so Home does not list it.
    pub unlisted: bool,
    /// Whether this system can do it.
    pub possible: bool,
    pub start: Option<fn(&mut App)>,
    pub things: Option<fn(&str, &mut App) -> Option<Thing>>,
    pub opens: Option<fn(&Reference, &App) -> Option<Go>>,
    /// See [`Self::shows`].
    pub shown: Option<fn(&Reference, &App) -> Option<Hit>>,
    pub size: (f32, f32),
    pub comes_back: bool,
    pub find: Option<Find>,
    pub take: Option<fn(&[PathBuf], &mut App) -> Vec<Taker>>,
    pub handles: &'static [Handles],
    pub create: Option<Create>,
    /// See [`Self::also_creates`].
    pub more: &'static [Create],
    pub within: Option<Within>,
    pub parts: &'static [Part],
    /// See [`Self::seen`].
    pub seen: Option<Seen>,
}

/// Who can see what is on a page. Every section says so, and nobody should have to guess.
#[derive(Clone, Copy)]
pub enum Seen {
    /// Everything there is for the same people, such as somebody's mail. A sign beside the title says who that is, and the
    /// card behind it has these facts as well, such as who can change something.
    By(Audience, &'static [(Icon, &'static str)]),
    /// The same where it depends on who looks, such as on a page that others can see for a child.
    Sign(fn(&App) -> AccessChip),
    /// It differs from one thing there to the next, so each of them says it itself, or the heading above them.
    Each,
    /// Nobody keeps anything there that others could see. It is about the app or this computer, and the page says so.
    App,
}

/// What people look for by its own name although it is a part of a page, such as a view of the calendar or a setting. The
/// search finds it.
#[derive(Clone, Copy)]
pub struct Part {
    pub name: &'static str,
    pub icon: Icon,
    /// Shows it on the page.
    pub enter: Option<fn(&mut Window, &mut App)>,
    /// What stands above it there. See [`hub_ui::place`].
    pub title: &'static str,
    /// See [`Section::also`].
    pub also: &'static str,
    pub administrators_only: bool,
}

impl Part {
    /// One that is in view as soon as the page is.
    pub const fn of(name: &'static str, icon: Icon) -> Self {
        Self { name, icon, enter: None, title: name, also: "", administrators_only: false }
    }

    /// Where the page calls it something else than what most people look for.
    pub const fn titled(mut self, title: &'static str) -> Self {
        self.title = title;
        self
    }

    /// What else people type who look for it, see [`Section::also`].
    pub const fn also(mut self, also: &'static str) -> Self {
        self.also = also;
        self
    }

    pub const fn entered(mut self, enter: fn(&mut Window, &mut App)) -> Self {
        self.enter = Some(enter);
        self
    }

    /// Only for whoever takes care of the hub, on a page that everybody has.
    pub const fn for_administrators(mut self) -> Self {
        self.administrators_only = true;
        self
    }
}

/// Where a section is that has no window of its own.
#[derive(Clone, Copy)]
pub struct Within {
    /// [`Section::id`] of the one it is a part of.
    pub section: &'static str,
    /// Shows it there.
    pub enter: fn(&mut Window, &mut App),
}

impl Section {
    pub const fn new(id: &'static str, name: &'static str, icon: Icon, open: Open) -> Self {
        Self {
            id,
            name,
            about: "",
            also: "",
            icon,
            open,
            administrators_only: false,
            setting: false,
            unlisted: false,
            possible: true,
            start: None,
            things: None,
            opens: None,
            shown: None,
            size: (1080., 740.),
            comes_back: false,
            find: None,
            take: None,
            handles: &[],
            create: None,
            more: &[],
            within: None,
            parts: &[],
            seen: None,
        }
    }

    /// Who can see what is on it. See [`Self::signed`].
    pub const fn seen(mut self, seen: Seen) -> Self {
        self.seen = Some(seen);
        self
    }

    /// Its page, with a sign beside each of its titles that says who can see what is there, if that is the same people for
    /// all of it.
    pub fn signed(&self, page: impl IntoElement) -> AnyElement {
        let id = self.id;
        let draw: Rc<dyn Fn(&App) -> AccessChip> = match self.seen {
            Some(Seen::By(audience, facts)) => Rc::new(move |cx| {
                let facts = facts.iter().map(|(icon, words)| Fact::new(*icon, *words));
                AccessChip::for_all_of(id, audience, facts.chain([Fact::in_the_database()]), cx)
            }),
            Some(Seen::Sign(sign)) => Rc::new(sign),
            _ => return page.into_any_element(),
        };
        with_title_sign(id, move |_, cx| draw(cx).into_any_element(), page).into_any_element()
    }

    /// Says what it is for in a few words, for whoever sees it for the first time. It stands under the name in the list of
    /// everything, which everybody has from the first day, so that nothing comes as a surprise.
    pub const fn about(mut self, about: &'static str) -> Self {
        self.about = about;
        self
    }

    /// What else people type who look for it, separated by commas: `font size, bigger text`. Most of them do not know what
    /// the app calls a thing, and not finding it looks as if it was not there. The words are in English and Norwegian, and
    /// nobody sees them. See [`hub_views::called`] for what fits.
    pub const fn also(mut self, also: &'static str) -> Self {
        self.also = also;
        self
    }

    /// Only for whoever takes care of the hub. The hub checks this too, so it only keeps the list tidy.
    pub const fn for_administrators(mut self) -> Self {
        self.administrators_only = true;
        self
    }

    /// Something to set up once and then forget about. It is listed under Settings.
    pub const fn setting(mut self) -> Self {
        self.setting = true;
        self
    }

    /// For what something on Home or in another section leads to anyway. The search still finds it.
    pub const fn unlisted(mut self) -> Self {
        self.unlisted = true;
        self
    }

    /// For what not every system can do.
    pub const fn if_possible(mut self, possible: bool) -> Self {
        self.possible = possible;
        self
    }

    /// What it does as soon as somebody signs in, without being opened, such as reminding them of things. Something has
    /// to [`keep`](crate::keep) it, and it ends when they leave.
    pub const fn starts(mut self, start: fn(&mut App)) -> Self {
        self.start = Some(start);
        self
    }

    /// What can be shown on its own, in a window or a tab, such as one chat. It gets what stands behind the first colon of
    /// [`Thing::key`], and is also how things come back after the app was closed.
    pub const fn things(mut self, things: fn(&str, &mut App) -> Option<Thing>) -> Self {
        self.things = Some(things);
        self
    }

    /// How it opens what belongs to it, see [`Reference`]. `None` for everything else.
    pub const fn opens(mut self, opens: fn(&Reference, &App) -> Option<Go>) -> Self {
        self.opens = Some(opens);
        self
    }

    /// How the search shows what belongs to it, where the app knows more about that than the search of the hub, such as how
    /// warm it is in a room now. It opens that way from everywhere else, too. `None` for everything else.
    pub const fn shows(mut self, shown: fn(&Reference, &App) -> Option<Hit>) -> Self {
        self.shown = Some(shown);
        self
    }

    /// How large its window is the first time.
    pub const fn size(mut self, width: f32, height: f32) -> Self {
        self.size = (width, height);
        self
    }

    /// It opens with what somebody saw there last, see [`Thing::comes_back`].
    pub const fn comes_back(mut self) -> Self {
        self.comes_back = true;
        self
    }

    /// The whole section, for a window or a tab.
    ///
    /// `key` is what the page says to [`InTab::shows`](crate::InTab::shows) there.
    pub fn thing_at<V: Into<AnyView>>(
        &self,
        key: impl Into<SharedString>,
        open: impl Fn(&mut Window, &mut App) -> V + 'static,
    ) -> Thing {
        let thing = Thing::new(key, self.name, self.icon, self.size, open).whole();
        if self.comes_back { thing.comes_back() } else { thing }
    }

    /// What the search for everything finds in it, if the hub does not know about it. The hub finds all the rest itself.
    pub const fn finds(mut self, find: Find) -> Self {
        self.find = Some(find);
        self
    }

    /// What in it takes these files from this computer, such as each of its chats. What somebody most likely means comes
    /// first.
    pub const fn takes(mut self, take: fn(&[PathBuf], &mut App) -> Vec<Taker>) -> Self {
        self.take = Some(take);
        self
    }

    /// What it opens for other programs, such as links to write an email.
    pub const fn handles(mut self, handles: &'static [Handles]) -> Self {
        self.handles = handles;
        self
    }

    /// Makes something new in it, such as an event. Its name says what, and Ctrl+N does it.
    pub const fn creates(mut self, create: Create) -> Self {
        self.create = Some(create);
        self
    }

    /// What else can be made in it, such as an album next to a photo. The search offers it.
    pub const fn also_creates(mut self, more: &'static [Create]) -> Self {
        self.more = more;
        self
    }

    /// A part of another section, which is where [`go_to`] leads. It has no window of its own, and what is new in it
    /// counts there.
    pub const fn within(mut self, section: &'static str, enter: fn(&mut Window, &mut App)) -> Self {
        self.within = Some(Within { section, enter });
        self
    }

    pub const fn parts(mut self, parts: &'static [Part]) -> Self {
        self.parts = parts;
        self
    }

    pub fn is_for_me(&self, cx: &App) -> bool {
        self.possible && (!self.administrators_only || cx.global::<Account>().me.role.is_in_charge())
    }

    /// The [`parts`](Self::parts) that somebody can go to, who takes care of the hub or not.
    pub fn parts_for(&self, is_in_charge: bool) -> impl Iterator<Item = &'static Part> + use<> {
        self.parts.iter().filter(move |part| is_in_charge || !part.administrators_only)
    }
}

/// Where somebody can ask to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Goal {
    /// By [`Section::id`].
    Section(&'static str),
    /// A [`Part`] of a section, by the name of both.
    Part(&'static str, &'static str),
    /// A screen that the AI made.
    Screen(Uuid),
    /// The same, by its name.
    ScreenCalled(SharedString),
}

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

/// Where somebody asked to go, and what should happen there. The app takes it, and chooses the window for it.
#[derive(Default)]
pub struct Destination(pub Option<(Goal, Option<Then>)>);

impl Global for Destination {}

/// Whose things the assistant does something with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Whose {
    Mine,
    /// What everyone at home shares.
    Household,
}

/// See [`offer_access`].
#[derive(Default)]
struct AccessRows(BTreeMap<(Whose, &'static str), fn(&mut App) -> AnyView>);

impl Global for AccessRows {}

/// Adds something to the page where people say how much the assistant does: how much it does in this section, as
/// a [`row_within`](hub_ui::row_within). Call it when the section [starts](Section::starts).
pub fn offer_access(section: &'static str, whose: Whose, make: fn(&mut App) -> AnyView, cx: &mut App) {
    cx.default_global::<AccessRows>().0.insert((whose, section), make);
}

/// What the sections have offered.
pub fn access_rows(whose: Whose, cx: &mut App) -> Vec<AnyView> {
    let all = cx.default_global::<AccessRows>().0.iter();
    let all: Vec<_> = all.filter(|((one, _), _)| *one == whose).map(|(_, make)| *make).collect();
    all.into_iter().map(|make| make(cx)).collect()
}

/// How many things wait in each section. Home shows it.
#[derive(Default)]
pub struct Badges(HashMap<&'static str, Waiting>);

/// What somebody has not seen yet in one section.
#[derive(Default, PartialEq)]
struct Waiting {
    count: usize,
    /// How much of that is in what can have a window of its own, by its key.
    within: HashMap<SharedString, usize>,
    /// How many times something came in since the app was opened.
    news: usize,
}

impl Waiting {
    fn new(each: impl IntoIterator<Item = (Option<SharedString>, usize)>) -> Self {
        let mut waiting = Self::default();
        for (key, count) in each {
            waiting.count += count;
            if let Some(key) = key.filter(|_| count > 0) {
                *waiting.within.entry(key).or_default() += count;
            }
        }
        waiting
    }
}

impl Global for Badges {}

impl Badges {
    #[cfg(test)]
    pub(crate) fn with<const N: usize>(mut self, section: &'static str, each: [(&'static str, usize); N]) -> Self {
        self.0.insert(section, Waiting::new(each.map(|(key, count)| (Some(key.into()), count))));
        self
    }

    pub fn of(section: &'static str, cx: &App) -> usize {
        cx.try_global::<Self>().and_then(|badges| badges.0.get(section)).map_or(0, |waiting| waiting.count)
    }

    /// How many times something came in there since the app was opened. When this is more than before, it happened just now.
    /// What was there already, or came while the app was closed, doesn't count.
    pub fn news(section: &'static str, cx: &App) -> usize {
        cx.try_global::<Self>().and_then(|badges| badges.0.get(section)).map_or(0, |waiting| waiting.news)
    }

    /// How many of them are in the thing with this key.
    pub(crate) fn within(&self, key: &str) -> usize {
        self.0.values().find_map(|waiting| waiting.within.get(key).copied()).unwrap_or(0)
    }

    /// Every section that has some.
    pub fn all(&self) -> impl Iterator<Item = (&'static str, usize)> {
        self.0.iter().map(|(section, waiting)| (*section, waiting.count))
    }
}

impl<const N: usize> From<[(&'static str, usize); N]> for Badges {
    fn from(badges: [(&'static str, usize); N]) -> Self {
        Self(badges.map(|(section, count)| (section, Waiting { count, ..Waiting::default() })).into())
    }
}

/// Calls `then` when more or less is new somewhere.
pub fn when_badges(then: fn(&mut App), cx: &mut App) {
    cx.observe_global::<Badges>(then).detach();
}

/// The same for a view.
pub fn on_badges<V: 'static>(cx: &mut Context<V>, then: impl Fn(&mut V, &mut Context<V>) + 'static) {
    cx.observe_global::<Badges>(then).detach();
}

/// Says how many things in a section somebody has not seen yet.
pub fn set_badge(section: &'static str, count: usize, cx: &mut App) {
    set_waiting(section, Waiting { count, ..Waiting::default() }, true, cx);
}

/// The same for a section whose things can have windows of their own, such as chats. `each` is where something waits:
/// the key of its window, or nothing if it has none, and how much that is. The same key may come more than once.
pub fn set_badges(section: &'static str, each: impl IntoIterator<Item = (Option<SharedString>, usize)>, cx: &mut App) {
    set_waiting(section, Waiting::new(each), true, cx);
}

/// The same while the section still finds out what came in before, so that nobody takes that for news.
pub fn catch_up(section: &'static str, each: impl IntoIterator<Item = (Option<SharedString>, usize)>, cx: &mut App) {
    set_waiting(section, Waiting::new(each), false, cx);
}

fn set_waiting(section: &'static str, mut waiting: Waiting, is_news: bool, cx: &mut App) {
    let badges = cx.default_global::<Badges>();
    if let Some(before) = badges.0.get(section) {
        waiting.news = before.news + usize::from(is_news && waiting.count > before.count);
        // Whoever follows it only hears of what is different.
        if *before == waiting {
            return;
        }
    }
    badges.0.insert(section, waiting);
}

fn go(goal: Goal, then: Option<Then>, cx: &mut App) {
    cx.update_global::<Destination, _>(|destination, _| destination.0 = Some((goal, then)));
}

/// The [`Section::id`] of the page where people bring along what they have elsewhere. Pages with nothing in them yet lead
/// there.
pub const BRING: &str = "bring";

/// The [`Section::id`] of the page with everything that the hub is connected with, see
/// [`Connected`](crate::Connected).
pub const CONNECTIONS: &str = "connections";

/// The [`Section::id`] of the page where people decide what the assistant may do, see [`offer_access`].
pub const ASSISTANT_MAY: &str = "assistant-mind";

/// The [`Section::id`] of the page with all AI models, and its [`Part`]s that say which model does what, for everyone at
/// home and for whoever looks.
pub const AI_MODELS: &str = "ai-models";
pub const MODEL_RANKING: &str = "Model ranking";
pub const MODELS_BY_TASK: &str = "Models by task";
pub const OWN_MODELS_BY_TASK: &str = "Your models by task";

/// The [`Section::id`] of the page with everybody, and its [`Part`] that asks whom somebody wants to add.
pub const PEOPLE: &str = "people";
pub const INVITE: &str = "Invite";

/// The [`Section::id`]s of what the assistant goes by: what people want it to do, and how it does a certain kind of work.
/// Both are in its window.
pub const INSTRUCTIONS: &str = "instructions";
pub const SKILLS: &str = "skills";

/// All sections there are. The app knows them and sets this.
pub struct Sections(pub fn() -> Vec<&'static Section>);

impl Global for Sections {}

/// What is [within](Section::within) a section, for the list in its window.
pub fn sections_within(section: &str, cx: &App) -> Vec<&'static Section> {
    let all = cx.try_global::<Sections>().map(|all| (all.0)()).unwrap_or_default();
    let is_in_it = |one: &&Section| one.within.is_some_and(|within| within.section == section) && one.is_for_me(cx);
    all.into_iter().filter(is_in_it).collect()
}

/// Asks whom to invite. It is the same question wherever somebody begins: someone at home, another home or a guest.
pub fn invite(cx: &mut App) {
    go_to_part(PEOPLE, INVITE, cx);
}

/// Opens another section, from anywhere in the app.
pub fn go_to(section: &'static str, cx: &mut App) {
    go(Goal::Section(section), None, cx);
}

/// The same, and then does something in the window that shows it. [`keep_in`](crate::keep_in) finds the page there.
pub fn go_to_and(section: &'static str, then: impl FnOnce(&mut Window, &mut App) + 'static, cx: &mut App) {
    go(Goal::Section(section), Some(Box::new(then)), cx);
}

/// The button in an app that opens its page under Settings.
pub fn app_settings(page: Section) -> Button {
    Button::icon_only("app-settings", Icon::Settings, format!("{} settings", page.name))
        .on_click(move |_, _, cx| go_to(page.id, cx))
}

/// Opens one of the [`parts`](Section::parts) of a section.
pub fn go_to_part(section: &'static str, part: &'static str, cx: &mut App) {
    go(Goal::Part(section, part), None, cx);
}

/// Opens a screen that the AI made.
pub fn go_to_screen(screen: Uuid, cx: &mut App) {
    go(Goal::Screen(screen), None, cx);
}

/// Opens a screen that the AI made and that people know by this name.
pub fn go_to_screen_called(name: SharedString, cx: &mut App) {
    go(Goal::ScreenCalled(name), None, cx);
}

/// The same, and does something there as soon as it is open.
pub fn go_to_screen_called_and(name: SharedString, then: impl FnOnce(&mut Window, &mut App) + 'static, cx: &mut App) {
    go(Goal::ScreenCalled(name), Some(Box::new(then)), cx);
}

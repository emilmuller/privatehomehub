//! Choosing who at home can see something. It looks and works the same wherever people can say so.

use std::rc::Rc;

use gpui_kit::{Anchor, App, Div, ElementId, Pixels, Point, Window};
use hub_client::protocol::{Audience, Circle};
use hub_ui::{Button, Choice, Icon, Menu, Picked, Sign, menu, open_menu, options};
use uuid::Uuid;

use crate::{
    HomePeople, add_group_with, audience::everyone, audiences, choose_people_and_groups, edit_group, group_sign,
    named_group, seen_by, seen_by_icon, seen_by_means,
};

/// Who can see something, and a list to choose somebody else from. `on_pick` hears what somebody chose, also when they
/// first had to say which people they mean. `now` is `None` for several things that different people see.
pub fn visible_to(
    id: impl Into<ElementId>,
    now: impl Into<Option<Audience>>,
    cx: &App,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Choice {
    choice(id, ForWhom::new(now.into(), cx), on_pick)
}

/// What somebody chose in a list of [`visible_to_others`].
pub enum ForOthers {
    AtHome(Audience),
    /// Another home is added, or left out again. It is the one at this place in the list.
    OtherHome(usize),
}

/// The same for what somebody writes for others, such as a post, as a menu that opens next to `trigger`. It can't be
/// private. After the people at home come the `homes` that are connected, which can see it besides them: any number of
/// them can be chosen.
pub fn visible_to_others(
    id: impl Into<ElementId>,
    trigger: Button,
    now: Audience,
    homes: Vec<Picked>,
    cx: &App,
    on_pick: impl Fn(ForOthers, &mut Window, &mut App) + 'static,
) -> Menu {
    let all = audiences(cx).into_iter().filter(|one| *one != Audience::Private).collect();
    let whom = ForWhom::of(all, Some(now), None, cx);
    let mut options = whom.options.clone();
    if let Some(chosen) = whom.chosen {
        options[chosen] = options[chosen].clone().chosen(true);
    }
    let here = options.len();
    options.extend(homes);
    // With people from one place only, nobody has to be told from where they are.
    if options.len() > here {
        options[0] = options[0].clone().heading("At home");
        options[here] = options[here].clone().divided().heading("Connected homes");
    }
    let on_pick = Rc::new(on_pick);
    menu(id, trigger, Anchor::TopRight, options, move |index, window, cx| match index.checked_sub(here) {
        Some(home) => on_pick(ForOthers::OtherHome(home), window, cx),
        None => {
            let on_pick = on_pick.clone();
            let pick = move |audience, window: &mut Window, cx: &mut App| {
                on_pick(ForOthers::AtHome(audience), window, cx);
            };
            whom.pick(index, Rc::new(pick), window, cx);
        }
    })
}

fn choice(
    id: impl Into<ElementId>,
    whom: ForWhom,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Choice {
    let (options, chosen, on_pick) = (whom.options.clone(), whom.chosen, Rc::new(on_pick));
    Choice::new(id, options, chosen)
        .label("Visible to")
        .on_pick(move |index, window, cx| whom.pick(index, on_pick.clone(), window, cx))
}

/// The same as a menu at some place of the window, for something new or from the menu of a right click.
pub fn ask_for_whom(
    at: Point<Pixels>,
    now: Option<Audience>,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    ask_among(at, ForWhom::new(now, cx), on_pick, window, cx);
}

/// The same for something that is there already. With a reason `why_stays`, everyone who sees it now still does with
/// whatever people can choose.
pub(crate) fn ask_who_else(
    at: Point<Pixels>,
    now: Audience,
    why_stays: Option<String>,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    ask_among(at, ForWhom::of(audiences(cx), Some(now), why_stays, cx), on_pick, window, cx);
}

fn ask_among(
    at: Point<Pixels>,
    whom: ForWhom,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let on_pick = Rc::new(on_pick);
    let mut options = whom.with_title();
    if let Some(chosen) = whom.chosen {
        options[chosen] = options[chosen].clone().chosen(true);
    }
    open_menu(at, options, move |index, window, cx| whom.pick(index, on_pick.clone(), window, cx), window, cx);
}

/// The same as a menu that opens next to `trigger`.
pub fn for_whom(
    id: impl Into<ElementId>,
    trigger: Button,
    cx: &App,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Menu {
    let (whom, on_pick) = (ForWhom::new(None, cx), Rc::new(on_pick));
    let options = whom.with_title();
    menu(id, trigger, Anchor::TopRight, options, move |index, window, cx| {
        whom.pick(index, on_pick.clone(), window, cx);
    })
}

/// The same as a button that says who it is `now`, for beside a field, where a label has no room.
pub fn seen_by_button(
    id: &'static str,
    now: Audience,
    cx: &App,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Menu {
    let (whom, on_pick) = (ForWhom::new(Some(now), cx), Rc::new(on_pick));
    let mut options = whom.with_title();
    if let Some(chosen) = whom.chosen {
        options[chosen] = options[chosen].clone().chosen(true);
    }
    let name = seen_by(now, cx);
    let trigger = Button::new((id, 0_usize), name).icon(seen_by_icon(now)).opens_menu();
    menu(id, trigger, Anchor::TopRight, options, move |index, window, cx| {
        whom.pick(index, on_pick.clone(), window, cx);
    })
}

/// The same as a list that is in view all the time, for where it is the first thing to decide. `homes` are others that see
/// it as well, whoever does here. For `why_stays` see [`ask_who_else`].
pub(crate) fn whom_list(
    now: Option<Audience>,
    homes: &[Uuid],
    why_stays: Option<String>,
    cx: &App,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Div {
    let (whom, on_pick) = (ForWhom::of(audiences(cx), now, why_stays, cx), Rc::new(on_pick));
    let mut all = whom.options.clone();
    if let Some((chosen, now)) = whom.chosen.zip(now) {
        let means = everyone(cx).means_with(now, homes);
        all[chosen] = all[chosen].clone().chosen(true).note(and_why(means, whom.why_stays.as_deref()));
    }
    options(&all, move |index, window, cx| whom.pick(index, on_pick.clone(), window, cx), cx)
}

/// One audience in a list to choose from, with what it means.
pub fn seen_by_option(audience: Audience, cx: &App) -> Picked {
    let option = Picked::from(seen_by(audience, cx)).note(seen_by_means(audience, cx));
    match audience {
        Audience::Circle(id) if let sign @ Sign::Emoji { .. } = group_sign(id, cx) => option.sign(sign),
        _ => option.icon(seen_by_icon(audience)),
    }
}

/// What an audience means, and why it can't be fewer people.
fn and_why(means: String, why_stays: Option<&str>) -> String {
    match why_stays {
        Some(why) => format!("{means} {why}."),
        None => means,
    }
}

/// How many of those without a name are in a list, besides the one that something is for now.
const RECENT: usize = 4;

/// Whom something can be for. After them come ways to choose any other people and groups, and to change the group that has
/// it now.
struct ForWhom {
    now: Option<Audience>,
    /// Why everyone who sees it now has to be among them.
    why_stays: Option<String>,
    all: Vec<Audience>,
    chosen: Option<usize>,
    /// What comes after them.
    more: Vec<More>,
    options: Vec<Picked>,
}

enum More {
    PeopleAndGroups,
    NewGroup,
    Edit(Circle),
}

impl ForWhom {
    fn new(now: Option<Audience>, cx: &App) -> Self {
        Self::of(audiences(cx), now, None, cx)
    }

    /// Those of `all` that it can be for.
    fn of(mut all: Vec<Audience>, now: Option<Audience>, why_stays: Option<String>, cx: &App) -> Self {
        if let Some(now) = now.filter(|_| why_stays.is_some()) {
            all.retain(|one| everyone(cx).is_within(now, *one));
        }
        let is_group = |one: &Audience| named_group(*one, cx).is_some();
        let (circles, mut all): (Vec<_>, Vec<_>) = all.into_iter().partition(|one| matches!(one, Audience::Circle(_)));
        let (groups, mut recent): (Vec<_>, Vec<_>) = circles.into_iter().partition(is_group);
        // Every choice of people and groups makes one. The ids of later ones are higher.
        recent.sort_by(|one, other| other.cmp(one));
        let mut count = 0;
        recent.retain(|one| {
            count += 1;
            count <= RECENT || Some(*one) == now
        });
        let headings =
            [(all.len(), "Groups", groups.is_empty()), (all.len() + groups.len(), "Recent", recent.is_empty())];
        all.extend(groups.into_iter().chain(recent));
        all.extend(now.filter(|now| !all.contains(now)));
        let mut options: Vec<Picked> = all.iter().map(|one| seen_by_option(*one, cx)).collect();
        let chosen = all.iter().position(|one| Some(*one) == now);
        if let Some((chosen, now)) = chosen.zip(now).filter(|_| why_stays.is_some()) {
            let note = and_why(everyone(cx).means(now), why_stays.as_deref());
            options[chosen] = options[chosen].clone().note(note);
        }
        for (first, words, _) in headings.into_iter().filter(|(.., is_empty)| !is_empty) {
            options[first] = options[first].clone().heading(words);
        }
        let (mut more, mut words) = (Vec::new(), Vec::new());
        let others = HomePeople::with_account(cx).len().saturating_sub(1);
        // With one other person, everyone is the same as the two of them.
        if others > 1 {
            more.push(More::PeopleAndGroups);
            words.push(Picked::from("People and groups…").icon(Icon::Named("group")));
        }
        // A new one would have to have all of them in it.
        if others > 0 && why_stays.is_none() {
            more.push(More::NewGroup);
            words.push(Picked::from("New group…").icon(Icon::Named("people-add")));
        }
        if let Some(group) = now.and_then(|now| named_group(now, cx)) {
            more.push(More::Edit(group.clone()));
            words.push(Picked::from("Edit group…").icon(Icon::Edit));
        }
        options.extend(words.into_iter().enumerate().map(|(index, one)| if index == 0 { one.divided() } else { one }));
        Self { now, why_stays, all, chosen, more, options }
    }

    /// For a menu, where nothing else says what the list is about.
    fn with_title(&self) -> Vec<Picked> {
        let mut options = self.options.clone();
        options[0] = options[0].clone().heading("Visible to");
        options
    }

    fn pick(
        &self,
        index: usize,
        on_pick: Rc<impl Fn(Audience, &mut Window, &mut App) + 'static>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(index) = index.checked_sub(self.all.len()) else { return on_pick(self.all[index], window, cx) };
        let on_done = move |circle: Circle, window: &mut Window, cx: &mut App| {
            on_pick(Audience::Circle(circle.id), window, cx);
        };
        match self.more.get(index) {
            Some(More::PeopleAndGroups) => {
                choose_people_and_groups(self.now, self.why_stays.clone(), on_done, window, cx);
            }
            Some(More::NewGroup) => add_group_with(Vec::new(), on_done, window, cx),
            Some(More::Edit(group)) => edit_group(group.clone(), window, cx),
            None => {}
        }
    }
}

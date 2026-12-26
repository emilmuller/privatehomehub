//! Choosing who at home can see something. It looks and works the same wherever people can say so.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, App, Context, ElementId, Entity, Pixels, Point, SharedString, Subscription, Window,
    component::input::InputState, div, px,
};
use hub_client::protocol::{Audience, Circle, Person};
use hub_ui::{
    ActiveStyle, Button, Choice, Field, Icon, Kind, Menu, Notice, Picked, StyledText, Tone, close_dialog,
    dialog_buttons, menu, open_dialog, open_menu, smooth,
};
use uuid::Uuid;

use crate::{Account, Circles, HomePeople, audiences, failure, online, seen_by, seen_by_icon, seen_by_means, who};

/// Who can see something, and a list to choose somebody else from. `on_pick` hears what somebody chose, also when they
/// first had to say which people they mean. `now` is `None` for several things that different people see.
pub fn visible_to(
    id: impl Into<ElementId>,
    now: impl Into<Option<Audience>>,
    cx: &App,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Choice {
    let (whom, on_pick) = (ForWhom::new(now.into(), cx), Rc::new(on_pick));
    let (options, chosen) = (whom.options.clone(), whom.chosen);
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
    let (whom, on_pick) = (ForWhom::new(now, cx), Rc::new(on_pick));
    let mut options = whom.options.clone();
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
    let options = whom.options.clone();
    menu(id, trigger, Anchor::TopRight, options, move |index, window, cx| {
        whom.pick(index, on_pick.clone(), window, cx);
    })
}

/// One audience in a list to choose from, with what it means.
pub fn seen_by_option(audience: Audience, cx: &App) -> Picked {
    Picked::from(seen_by(audience, cx)).note(seen_by_means(audience, cx)).icon(seen_by_icon(audience))
}

/// Whom something can be for. After them come ways to choose other people, and to change the group that has it now.
struct ForWhom {
    all: Vec<Audience>,
    chosen: Option<usize>,
    asks: bool,
    group: Option<Circle>,
    options: Vec<Picked>,
}

impl ForWhom {
    fn new(now: Option<Audience>, cx: &App) -> Self {
        let mut all = audiences(cx);
        all.extend(now.filter(|now| !all.contains(now)));
        let mut options: Vec<Picked> = all.iter().map(|one| seen_by_option(*one, cx)).collect();
        // With one other person, everyone is the same as the two of them.
        let asks = HomePeople::with_account(cx).len() > 2;
        if asks {
            options.push(Picked::from("Choose people…").icon(Icon::PersonAdd).divided());
        }
        let group = match now {
            Some(Audience::Circle(id)) => Circles::get(id, cx).filter(|circle| circle.name.is_some()).cloned(),
            _ => None,
        };
        if group.is_some() {
            options.push(Picked::from("Edit group…").icon(Icon::Edit));
        }
        Self { chosen: all.iter().position(|one| Some(*one) == now), all, asks, group, options }
    }

    fn pick(
        &self,
        index: usize,
        on_pick: Rc<impl Fn(Audience, &mut Window, &mut App) + 'static>,
        window: &mut Window,
        cx: &mut App,
    ) {
        match index.checked_sub(self.all.len()) {
            None => on_pick(self.all[index], window, cx),
            Some(0) if self.asks => {
                let on_done = move |circle: Circle, window: &mut Window, cx: &mut App| {
                    on_pick(Audience::Circle(circle.id), window, cx);
                };
                choose_people(on_done, window, cx);
            }
            Some(_) => {
                if let Some(group) = self.group.clone() {
                    edit_group(group, window, cx);
                }
            }
        }
    }
}

/// Asks which people at home are meant.
pub fn choose_people(on_done: impl Fn(Circle, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let from = window.window_handle();
    let on_done = move |circle: Circle, cx: &mut App| {
        // What was chosen is about the window that asked.
        let _ = from.update(cx, |_, window, cx| on_done(circle, window, cx));
    };
    ask(Wanted::People, Rc::new(on_done), window, cx);
}

/// Asks who belongs to a new group, and what it is called.
pub fn add_group(window: &mut Window, cx: &mut App) {
    ask(Wanted::NewGroup, Rc::new(|_, _| {}), window, cx);
}

/// Asks who belongs to a group from now on.
pub fn edit_group(group: Circle, window: &mut Window, cx: &mut App) {
    ask(Wanted::Group(group), Rc::new(|_, _| {}), window, cx);
}

fn ask(wanted: Wanted, on_done: OnDone, window: &mut Window, cx: &mut App) {
    let title = match wanted {
        Wanted::People => "Choose people",
        Wanted::NewGroup => "New group",
        Wanted::Group(_) => "Edit group",
    };
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| ChoosePeople::new(wanted, on_done, window, cx));
    open_dialog(title, px(460.), make, window, cx);
}

type OnDone = Rc<dyn Fn(Circle, &mut App)>;

enum Wanted {
    /// For one thing. They can become a group, too.
    People,
    NewGroup,
    /// Whoever is in it, it stays the same group.
    Group(Circle),
}

struct ChoosePeople {
    wanted: Wanted,
    people: Vec<Uuid>,
    name: Entity<InputState>,
    is_saving: bool,
    trouble: Option<SharedString>,
    on_done: OnDone,
    _hears: Subscription,
}

impl ChoosePeople {
    fn new(wanted: Wanted, on_done: OnDone, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (named, people) = match &wanted {
            Wanted::Group(group) => (group.name.clone().unwrap_or_default(), group.people.clone()),
            _ => Default::default(),
        };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Such as Parents").default_value(named));
        let _hears = cx.observe(&name, |_, _, cx| cx.notify());
        Self { wanted, people, name, is_saving: false, trouble: None, on_done, _hears }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        (self.is_saving, self.trouble) = (true, None);
        let (session, people) = (Account::session(cx), self.people.clone());
        let name = self.name.read(cx).value().trim().to_owned();
        let group = if let Wanted::Group(group) = &self.wanted { Some(group.id) } else { None };
        let answer = online(cx, async move {
            match group {
                Some(id) => session.change_circle(id, name, people).await,
                None => session.choose_people(Some(name).filter(|name| !name.is_empty()), people).await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_saving = false;
                match answer {
                    Ok(circle) => {
                        // The hub tells it too, but whoever asked shows it right away.
                        Circles::learn(circle.clone(), cx);
                        close_dialog(window, cx);
                        (this.on_done)(circle, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for ChoosePeople {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let me = cx.global::<Account>().me.person.id;
        let with_account = HomePeople::with_account(cx).iter();
        // Whoever leaves a group does so by taking themselves out, but nobody chooses people without being one of them.
        let is_there = matches!(self.wanted, Wanted::Group(_));
        let shown = with_account.filter(|(id, _)| *id != me || is_there);
        let shown: Vec<Person> = shown.map(|(id, name)| Person { id: *id, name: name.clone() }).collect();
        let pick = cx.listener(|this, id: &Uuid, _, cx| {
            match this.people.iter().position(|one| one == id) {
                Some(index) => drop(this.people.remove(index)),
                None => this.people.push(*id),
            }
            this.trouble = None;
            cx.notify();
        });
        let people = who("People", &shown, &self.people, pick, cx);
        let name = self.name.read(cx).value().trim().to_owned();
        let mut all = self.people.clone();
        if !is_there && !all.contains(&me) {
            all.push(me);
        }
        let without_me = !all.contains(&me);
        let count = all.len();
        let seen = Circle { id: Uuid::nil(), name: None, people: all }.label(me, HomePeople::with_account(cx));
        let words = match (count, without_me) {
            (0, _) => "Select at least one person.".into(),
            (1, false) if is_there => "Only you can see what is in the group.".into(),
            (1, false) => "Select at least one other person.".into(),
            (_, true) => "You leave the group and can't see what is in it any more.".into(),
            (_, false) => SharedString::from(format!("Visible to: {seen}. Hidden from everyone else.")),
        };
        let missing = match (&self.wanted, count) {
            (Wanted::People | Wanted::NewGroup, 0 | 1) => Some("Select at least one other person"),
            (Wanted::Group(_), 0) => Some("Select at least one person"),
            (Wanted::NewGroup | Wanted::Group(_), _) if name.is_empty() => Some("Enter a name"),
            _ => None,
        };
        let (hint, button) = match self.wanted {
            Wanted::People => {
                ("Optional. With a name, you can use the group again and add or remove people later.", "Done")
            }
            Wanted::NewGroup => ("You can add or remove people later.", "Create"),
            Wanted::Group(_) => (
                "Someone you add can see everything in the group. Someone you remove can't see any of it any more.",
                "Save",
            ),
        };
        let done = Button::new("done", button)
            .kind(Kind::Primary)
            .needs(missing)
            .busy(self.is_saving)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(people)
            .child(Field::new(&self.name, "Group name").hint(hint))
            // As tall as two lines from the start, so that the buttons stay where they are.
            .child(div().min_h(px(40.)).text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .child(dialog_buttons(done, cancel, None, cx))
    }
}

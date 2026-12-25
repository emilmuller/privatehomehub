//! Choosing who at home can see something. It looks and works the same wherever people can say so.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, ElementId, Entity, SharedString, Subscription, Window, component::input::InputState, div, px,
};
use hub_client::protocol::{Audience, Circle, Person};
use hub_ui::{
    ActiveStyle, Button, Choice, Field, Icon, Kind, Notice, Picked, StyledText, Tone, close_dialog, dialog_buttons,
    open_dialog, smooth,
};
use uuid::Uuid;

use crate::{Account, Circles, HomePeople, audiences, failure, online, seen_by, seen_by_icon, who};

/// Who can see something, and a list to choose somebody else from. `on_pick` hears what somebody chose, also when they
/// first had to say which people they mean.
pub fn visible_to(
    id: impl Into<ElementId>,
    now: Audience,
    cx: &App,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Choice {
    let mut all = audiences(cx);
    if !all.contains(&now) {
        all.push(now);
    }
    let mut options: Vec<Picked> =
        all.iter().map(|one| Picked::from(seen_by(*one, cx)).icon(seen_by_icon(*one))).collect();
    // With one other person, everyone is the same as the two of them.
    if HomePeople::with_account(cx).len() > 2 {
        options.push(Picked::from("Choose people…").icon(Icon::PersonAdd).divided());
    }
    let (chosen, on_pick) = (all.iter().position(|one| *one == now), Rc::new(on_pick));
    Choice::new(id, options, chosen).label("Visible to").on_pick(move |index, window, cx| match all.get(index) {
        Some(one) => on_pick(*one, window, cx),
        None => {
            let on_pick = on_pick.clone();
            choose_people(None, move |circle, window, cx| on_pick(Audience::Circle(circle.id), window, cx), window, cx);
        }
    })
}

/// Asks which people at home are meant, or who belongs to a group that is there already.
pub fn choose_people(
    group: Option<Circle>,
    on_done: impl Fn(Circle, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let title = if group.is_some() { "Edit group" } else { "Choose people" };
    let from = window.window_handle();
    let on_done = move |circle: Circle, cx: &mut App| {
        // What was chosen is about the window that asked.
        let _ = from.update(cx, |_, window, cx| on_done(circle, window, cx));
    };
    let make =
        move |window: &mut Window, cx: &mut App| cx.new(|cx| ChoosePeople::new(group, Rc::new(on_done), window, cx));
    open_dialog(title, px(460.), make, window, cx);
}

type OnDone = Rc<dyn Fn(Circle, &mut App)>;

struct ChoosePeople {
    group: Option<Circle>,
    people: Vec<Uuid>,
    name: Entity<InputState>,
    is_saving: bool,
    trouble: Option<SharedString>,
    on_done: OnDone,
    _hears: Subscription,
}

impl ChoosePeople {
    fn new(group: Option<Circle>, on_done: OnDone, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let named = group.as_ref().and_then(|group| group.name.clone()).unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Such as Parents").default_value(named));
        let _hears = cx.observe(&name, |_, _, cx| cx.notify());
        let people = group.as_ref().map(|group| group.people.clone()).unwrap_or_default();
        Self { group, people, name, is_saving: false, trouble: None, on_done, _hears }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        (self.is_saving, self.trouble) = (true, None);
        let (session, people) = (Account::session(cx), self.people.clone());
        let name = self.name.read(cx).value().trim().to_owned();
        let group = self.group.as_ref().map(|group| group.id);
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
        let shown = with_account.filter(|(id, _)| *id != me || self.group.is_some());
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
        if self.group.is_none() && !all.contains(&me) {
            all.push(me);
        }
        let without_me = !all.contains(&me);
        let count = all.len();
        let seen = Circle { id: Uuid::nil(), name: None, people: all }.label(me, HomePeople::with_account(cx));
        let words = match (count, without_me) {
            (0, _) | (1, false) => "Select who can see it.".into(),
            (_, true) => "You leave the group and can't see what is in it any more.".into(),
            (_, false) => SharedString::from(format!("Visible to: {seen}. No one else can tell that it exists.")),
        };
        let hint = match self.group {
            Some(_) => {
                "Someone you add can see everything in the group. Someone you remove can't see any of it any more."
            }
            None => "Optional. With a name, you can use the group again and add or remove people later.",
        };
        let is_ready = !self.is_saving && if self.group.is_some() { count > 0 && !name.is_empty() } else { count > 1 };
        let done = Button::new("done", if self.group.is_some() { "Save" } else { "Done" })
            .kind(Kind::Primary)
            .disabled(!is_ready)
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

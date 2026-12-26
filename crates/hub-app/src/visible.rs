//! Choosing who at home can see something. It looks and works the same wherever people can say so.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Div, ElementId, Pixels, Point, SharedString, Window, div, px};
use hub_client::protocol::{Audience, Circle};
use hub_ui::{
    ActiveStyle, Avatar, Button, CARD_EDGE, Choice, FORM_PICTURE, FormGroup, FormOption, Icon, Kind, Menu, Notice,
    Picked, StyledText, Tone, close_dialog, dialog_buttons, menu, open_dialog, open_menu, options, smooth,
};
use uuid::Uuid;

use crate::{
    Account, Circles, HomePeople, add_group_with, audience::seen_with_homes, audiences, edit_group, failure,
    group_sign, online, seen_by, seen_by_icon, seen_by_means,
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
    let whom = ForWhom::among(all, Some(now), cx);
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

/// The same as a list that is in view all the time, for where it is the first thing to decide. `homes` are others that see
/// it as well, whoever does here.
pub(crate) fn whom_list(
    now: Option<Audience>,
    homes: &[Uuid],
    cx: &App,
    on_pick: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> Div {
    let (whom, on_pick) = (ForWhom::new(now, cx), Rc::new(on_pick));
    let mut all = whom.options.clone();
    if let Some(chosen) = whom.chosen {
        let note = whom.all.get(chosen).map(|audience| seen_with_homes(*audience, homes, cx)).unwrap_or_default();
        all[chosen] = all[chosen].clone().chosen(true).note(note);
    }
    options(&all, move |index, window, cx| whom.pick(index, on_pick.clone(), window, cx), cx)
}

/// One audience in a list to choose from, with what it means.
pub fn seen_by_option(audience: Audience, cx: &App) -> Picked {
    let option = Picked::from(seen_by(audience, cx)).note(seen_by_means(audience, cx));
    let sign = if let Audience::Circle(id) = audience { group_sign(id, cx) } else { None };
    match sign {
        Some(sign) => option.sign(sign),
        None => option.icon(seen_by_icon(audience)),
    }
}

/// Whom something can be for. After them come ways to choose other people, and to change the group that has it now.
struct ForWhom {
    all: Vec<Audience>,
    chosen: Option<usize>,
    /// What comes after them.
    more: Vec<More>,
    options: Vec<Picked>,
}

enum More {
    People,
    NewGroup,
    Edit(Circle),
}

impl ForWhom {
    fn new(now: Option<Audience>, cx: &App) -> Self {
        Self::among(audiences(cx), now, cx)
    }

    fn among(mut all: Vec<Audience>, now: Option<Audience>, cx: &App) -> Self {
        all.extend(now.filter(|now| !all.contains(now)));
        let mut options: Vec<Picked> = all.iter().map(|one| seen_by_option(*one, cx)).collect();
        let (mut more, mut words) = (Vec::new(), Vec::new());
        let others = HomePeople::with_account(cx).len().saturating_sub(1);
        // With one other person, everyone is the same as the two of them.
        if others > 1 {
            more.push(More::People);
            words.push(Picked::from("Choose people…").icon(Icon::Person));
        }
        if others > 0 {
            more.push(More::NewGroup);
            words.push(Picked::from("New group…").icon(Icon::PersonAdd));
        }
        if let Some(Audience::Circle(id)) = now
            && let Some(group) = Circles::get(id, cx).filter(|circle| circle.name.is_some())
        {
            more.push(More::Edit(group.clone()));
            words.push(Picked::from("Edit group…").icon(Icon::Edit));
        }
        options.extend(words.into_iter().enumerate().map(|(index, one)| if index == 0 { one.divided() } else { one }));
        Self { chosen: all.iter().position(|one| Some(*one) == now), all, more, options }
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
            Some(More::People) => choose_people(on_done, window, cx),
            Some(More::NewGroup) => add_group_with(Vec::new(), on_done, window, cx),
            Some(More::Edit(group)) => edit_group(group.clone(), window, cx),
            None => {}
        }
    }
}

/// Asks which people at home are meant, for one thing.
pub fn choose_people(on_done: impl Fn(Circle, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let from = window.window_handle();
    let on_done = move |circle: Circle, cx: &mut App| {
        // What was chosen is about the window that asked.
        let _ = from.update(cx, |_, window, cx| on_done(circle, window, cx));
    };
    let view = ChoosePeople { people: Vec::new(), is_saving: false, trouble: None, on_done: Rc::new(on_done) };
    open_dialog("Choose people", px(460.), move |_, cx| cx.new(|_| view), window, cx);
}

struct ChoosePeople {
    people: Vec<Uuid>,
    is_saving: bool,
    trouble: Option<SharedString>,
    on_done: Rc<dyn Fn(Circle, &mut App)>,
}

impl ChoosePeople {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        (self.is_saving, self.trouble) = (true, None);
        let (session, people) = (Account::session(cx), self.people.clone());
        let answer = online(cx, async move { session.choose_people(None, people).await });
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
        let others: Vec<_> = HomePeople::with_account(cx).iter().filter(|(id, _)| *id != me).cloned().collect();
        let people = others.into_iter().map(|(id, name)| {
            FormOption::new(ElementId::Uuid(id), name.clone())
                .picture(Avatar::new(name).of(Some(id)).size(FORM_PICTURE))
                .ticked(self.people.contains(&id))
                .on_click(cx.listener(move |this, _, _, cx| {
                    match this.people.iter().position(|one| *one == id) {
                        Some(index) => drop(this.people.remove(index)),
                        None => this.people.push(id),
                    }
                    this.trouble = None;
                    cx.notify();
                }))
        });
        let words = match self.people.is_empty() {
            true => "Select at least one other person.".into(),
            false => {
                let all = Circle::of(self.people.iter().copied().chain([me]).collect());
                let all = all.label(me, HomePeople::with_account(cx));
                SharedString::from(format!("Visible to: {all}. Hidden from everyone else."))
            }
        };
        // As tall as two lines from the start, so that the buttons stay where they are.
        let words = div().px(CARD_EDGE).min_h(px(34.)).text_caption(&style).child(words);
        let done = Button::new("done", "Done")
            .kind(Kind::Primary)
            .needs(self.people.is_empty().then_some("Select at least one other person"))
            .busy(self.is_saving)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().flex().flex_col().gap(px(7.)).child(FormGroup::new().children(people)).child(words))
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .child(dialog_buttons(done, cancel, None, cx))
    }
}

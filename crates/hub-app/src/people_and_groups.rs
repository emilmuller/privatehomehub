//! Selecting any groups and people who can see something together, and showing who that is in the end.

use std::{collections::BTreeSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, ElementId, SharedString, Window, div, px, relative};
use hub_client::protocol::{Audience, Chosen, Circle};
use hub_ui::{
    ActiveStyle, Avatar, Button, CARD_EDGE, FORM_PICTURE, FormGroup, FormOption, LEAST_FACE, Link, Notice, StyledText,
    Tone, close_dialog, dialog_buttons, dialog_content, form_row, open_dialog, smooth,
};
use uuid::Uuid;

use crate::{
    Account, AskHub, Circles, HomePeople, add_group_with,
    audience::{everyone, faces_of},
    failure, group_face,
};

/// Asks which groups and people are meant, for one thing. Those that it is for `now` are selected already, and with a
/// reason `why_stays` none of them can be left out.
pub fn choose_people_and_groups(
    now: Option<Audience>,
    why_stays: Option<String>,
    on_done: impl Fn(Circle, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let from = window.window_handle();
    let on_done = move |circle: Circle, cx: &mut App| {
        // What was chosen is about the window that asked.
        let _ = from.update(cx, |_, window, cx| on_done(circle, window, cx));
    };
    let make = move |cx: &mut Context<PeopleAndGroups>| {
        cx.observe_global::<HomePeople>(|_, cx| cx.notify()).detach();
        cx.observe_global::<Circles>(|this: &mut PeopleAndGroups, cx| {
            // Somebody can delete a group in the meantime.
            this.chosen.groups.retain(|id| Circles::get(*id, cx).is_some());
            cx.notify();
        })
        .detach();
        let chosen = now.map(|now| everyone(cx).chosen_for(now)).unwrap_or_default();
        let before = now.map(|now| (now, chosen.clone()));
        PeopleAndGroups { before, why_stays, chosen, is_saving: false, trouble: None, on_done: Rc::new(on_done) }
    };
    open_dialog("Select people and groups", px(460.), move |_, cx| cx.new(make), window, cx);
}

struct PeopleAndGroups {
    /// Who can see it so far, and what that is made of.
    before: Option<(Audience, Chosen)>,
    why_stays: Option<String>,
    chosen: Chosen,
    is_saving: bool,
    trouble: Option<SharedString>,
    on_done: Rc<dyn Fn(Circle, &mut App)>,
}

impl PeopleAndGroups {
    /// Why this can't be for those who are selected now.
    fn hides(&self, cx: &App) -> Option<SharedString> {
        let (why, (now, _)) = self.why_stays.as_ref().zip(self.before.as_ref())?;
        let names = everyone(cx).left_out(*now, &self.chosen)?;
        Some(format!("{names} can already see this. {why}.").into())
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        // The same again can be for more than somebody knows, such as for a group that they are not in.
        if let Some((Audience::Circle(id), before)) = &self.before
            && *before == self.chosen
            && let Some(circle) = Circles::get(*id, cx).cloned()
        {
            return self.close(circle, window, cx);
        }
        (self.is_saving, self.trouble) = (true, None);
        let (session, chosen) = (Account::session(cx), self.chosen.clone());
        cx.ask_in(window, async move { session.choose(chosen).await }, |this, answer, window, cx| {
            this.is_saving = false;
            match answer {
                Ok(circle) => {
                    // The hub tells it too, but whoever asked shows it right away.
                    Circles::learn(circle.clone(), cx);
                    this.close(circle, window, cx);
                }
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn close(&self, circle: Circle, window: &mut Window, cx: &mut Context<Self>) {
        close_dialog(window, cx);
        (self.on_done)(circle, cx);
    }

    fn groups(&self, cx: &Context<Self>) -> FormGroup {
        let rows = Circles::groups(cx).map(|group| {
            let id = group.id;
            let row = FormOption::new(ElementId::Uuid(id), group.name.clone().unwrap_or_default())
                .picture(group_face(group, FORM_PICTURE, cx))
                .text(everyone(cx).members(group))
                .ticked(self.chosen.groups.contains(&id))
                .on_click(cx.listener(move |this, _, _, cx| {
                    toggle(&mut this.chosen.groups, id);
                    this.trouble = None;
                    cx.notify();
                }));
            (id, row)
        });
        let rows: Vec<_> = rows.collect();
        let new = Link::new("new-group", "New group", cx.listener(|this, _, window, cx| this.add_group(window, cx)));
        let groups = FormGroup::new().title("Groups");
        match rows.is_empty() {
            true => groups.child(form_row("You're not in a group yet.", new, cx)),
            false => groups.aside(new).in_order("groups", rows),
        }
    }

    /// Makes a group of those who are selected, and selects it.
    fn add_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let people = self.chosen.people.iter().copied().collect();
        let this = cx.weak_entity();
        let on_made = move |group: Circle, _: &mut Window, cx: &mut App| {
            _ = this.update(cx, |this, cx| {
                this.chosen.groups.insert(group.id);
                cx.notify();
            });
        };
        add_group_with(people, on_made, window, cx);
    }

    fn people(&self, cx: &Context<Self>) -> FormGroup {
        let (all, style) = (everyone(cx), cx.style());
        let others = all.people.iter().filter(|(id, _)| *id != all.me);
        let rows = others.map(|(id, name)| {
            let id = *id;
            let row = FormOption::new(ElementId::Uuid(id), name.clone())
                .picture(Avatar::new(name.clone()).of(Some(id)).size(FORM_PICTURE));
            match all.comes_with(id, &self.chosen) {
                Some(groups) => {
                    let words = div().flex_none().max_w(relative(0.55)).truncate().text_caption(&style);
                    row.ticked(true).settled().child(words.child(format!("In {groups}")))
                }
                None => row.ticked(self.chosen.people.contains(&id)).on_click(cx.listener(move |this, _, _, cx| {
                    toggle(&mut this.chosen.people, id);
                    this.trouble = None;
                    cx.notify();
                })),
            }
        });
        FormGroup::new().title("People").children(rows)
    }

    /// Who sees it in the end, with their faces.
    fn result(&self, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let all = everyone(cx);
        let line = div().flex().items_center().gap(px(12.)).px(CARD_EDGE).text_caption(&style);
        // As tall as three lines from the start, so that the buttons stay where they are.
        let line = line.min_h(style.metrics.caption.line * 3.);
        if self.chosen.is_empty() {
            return line.child("Select any groups and people. They can all see it.");
        }
        let seen = self.chosen.circle(all.me, all.circles).people;
        let faces = faces_of(&|id| seen.contains(&id), seen.len(), LEAST_FACE, style.colors.window, cx);
        let words = [Some(all.visible_to(&self.chosen)), all.visible_later(&self.chosen)];
        let words = words.into_iter().flatten().collect::<Vec<_>>().join(" ");
        line.child(div().flex().flex_none().items_center().children(faces)).child(div().flex_1().min_w_0().child(words))
    }
}

fn toggle(all: &mut BTreeSet<Uuid>, one: Uuid) {
    if !all.remove(&one) {
        all.insert(one);
    }
}

impl Render for PeopleAndGroups {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hides = self.hides(cx);
        let needs = match &hides {
            _ if self.chosen.is_empty() => Some("Select a group or someone"),
            Some(_) => Some("Select everyone who can already see it"),
            None => None,
        };
        let notices = [everyone(cx).visible_anyway(&self.chosen).map(Into::into), hides, self.trouble.clone()];
        let notices = notices.into_iter().flatten().map(|words: SharedString| Notice::new(Tone::Caution, words));
        let notices: Vec<_> = notices.collect();
        let done = Button::new("done", "Done")
            .primary()
            .needs(needs)
            .busy(self.is_saving)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let lists = div().flex().flex_col().gap(px(18.)).child(self.groups(cx)).child(self.people(cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(dialog_content(lists, window, cx))
            .child(self.result(cx))
            .child(
                smooth("notices")
                    .in_gap(px(14.))
                    .children((!notices.is_empty()).then(|| div().flex().flex_col().gap(px(8.)).children(notices))),
            )
            .child(dialog_buttons(done, cancel, None, cx))
    }
}

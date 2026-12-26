//! What is good to know about somebody, such as a personal number or a shoe size: who may know it, to copy it with a click,
//! and the small window where people write it down.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClipboardItem, Context, Div, Entity, SharedString, Window, div, px};
use hub_app::{
    AccessChip, Account, Circles, Loaded, can_undo, did_not_work, failure, gone, online, seen_by_means, visible_to,
};
use hub_client::{
    Session,
    protocol::{
        Audience, PersonSummary,
        about::{FACTS, Fact},
        search::Named,
    },
};
use hub_ui::{
    ActiveStyle, Button, Field, FormGroup, Icon, Kind, Link, LongField, Notice, StyledText, Tone, close_dialog,
    dialog_buttons, form_block, form_clickable, form_words, open_one_beside, smooth,
};
use uuid::Uuid;

/// Fetches what whoever looks may know about somebody now, and whenever it changes.
pub fn follow<V: 'static>(person: Uuid, cx: &mut Context<V>, into: fn(&mut V) -> &mut Loaded<Vec<Fact>>) {
    Loaded::follow(cx, &["entities", FACTS], into, move |session: Session| async move { session.facts(person).await });
}

/// All of them by what they belong to, and a button for another one.
pub fn list(person: &PersonSummary, facts: &[Fact], cx: &App) -> AnyElement {
    let mut categories: Vec<&str> = Vec::new();
    for fact in facts {
        if !categories.contains(&fact.category.as_str()) {
            categories.push(&fact.category);
        }
    }
    // Those without one are just details, so they stand first.
    categories.sort_by_key(|category| !category.is_empty());
    let about = person.clone();
    let mut add = Some(Link::new("add-fact", "Add detail", move |_, window, cx| add(&about, window, cx)));
    let groups = categories.into_iter().map(|category| {
        let lines = facts.iter().filter(|fact| fact.category == category).map(|fact| form_clickable(line(fact, cx)));
        let title = if category.is_empty() { "Details".to_owned() } else { category.to_owned() };
        let group = FormGroup::new().title(title).children(lines.collect::<Vec<_>>());
        if let Some(add) = add.take() { group.aside(add) } else { group }
    });
    let mut groups: Vec<_> = groups.collect();
    if let Some(add) = add {
        let words = "Such as a clothing size, an allergy or a personal number. You choose who can see each one.";
        let words = form_block().text_body(&cx.style()).text_color(cx.style().colors.text_secondary).child(words);
        groups.push(FormGroup::new().title("Details").aside(add).child(words));
    }
    smooth("facts").child(div().flex().flex_col().gap(px(20.)).children(groups)).into_any_element()
}

fn line(fact: &Fact, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let (id, value) = (fact.id, SharedString::from(fact.value.clone()));
    let (copied, edited) = (value.clone(), fact.clone());
    let copy = Button::icon_only(("copy-fact", id.as_u64_pair().1), Icon::Copy, "Copy")
        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string())));
    let name = div()
        .flex()
        .gap(px(6.))
        .text_caption(&style)
        .text_color(c.text_secondary)
        .child(div().min_w_0().truncate().child(fact.name.clone()))
        .child(AccessChip::new(("fact-access", id.as_u64_pair().1), Named::thing(id), fact.audience).plain());
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(
            div()
                .id(id)
                .role(gpui_kit::Role::Button)
                .aria_label(format!("Edit {}", fact.name))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(10.))
                .py(px(5.))
                .rounded(style.metrics.control_radius)
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .on_click(move |_, window, cx| ask(edited.clone(), false, window, cx))
                .child(div().flex_1().min_w_0().child(name).child(div().text_body(&style).child(value))),
        )
        .child(copy)
}

fn add(person: &PersonSummary, window: &mut Window, cx: &mut App) {
    let carers = (person.person.id != cx.global::<Account>().me.person.id).then(|| person.carers.clone());
    let fact = Fact {
        id: Uuid::now_v7(),
        audience: Audience::Private,
        about: person.person.id,
        name: String::new(),
        value: String::new(),
        category: String::new(),
    };
    let title = format!("Add detail about {}", super::first_name(&person.person.name));
    let key = format!("new-fact:{}", person.person.id);
    let make = move |window: &mut Window, cx: &mut App| {
        cx.new(|cx| {
            let mut form = Form::new(fact, true, window, cx);
            form.for_carers(carers.unwrap_or_default(), cx);
            form
        })
    };
    open_one_beside(key, title, px(460.), make, window, cx);
}

/// Opens the window for one of them.
fn ask(fact: Fact, is_new: bool, window: &mut Window, cx: &mut App) {
    let key = format!("fact:{}", fact.id);
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Form::new(fact, is_new, window, cx));
    open_one_beside(key, "Edit detail", px(460.), make, window, cx);
}

struct Form {
    /// As it was, or as somebody chose who sees it.
    fact: Fact,
    before: Option<Fact>,
    name: Entity<InputState>,
    value: Entity<TextareaState>,
    category: Entity<InputState>,
    /// Whether somebody has said who may know it. Until then the hub may suggest it.
    has_chosen: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Form {
    fn new(fact: Fact, is_new: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let [name, category] =
            [("Such as Shoe size", &fact.name), ("Such as Health", &fact.category)].map(|(example, text)| {
                let text = text.clone();
                let field = cx.new(|cx| InputState::new(window, cx).placeholder(example).default_value(text));
                cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                })
                .detach();
                field
            });
        let value =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("Add details").default_value(fact.value.clone()));
        cx.observe(&value, |_, _, cx| cx.notify()).detach();
        if is_new {
            let first = name.clone();
            window.defer(cx, move |window, cx| first.update(cx, |field, cx| field.focus(window, cx)));
        }
        let before = (!is_new).then(|| fact.clone());
        Self { fact, before, name, value, category, has_chosen: false, busy: false, trouble: None }
    }

    /// Suggests that those who look after somebody together all know it.
    fn for_carers(&mut self, carers: Vec<Uuid>, cx: &mut Context<Self>) {
        let me = cx.global::<Account>().me.person.id;
        if carers.len() < 2 || !carers.contains(&me) {
            return;
        }
        let is_they = |people: &[Uuid]| people.len() == carers.len() && people.iter().all(|one| carers.contains(one));
        if let Some(group) = Circles::all(cx).iter().find(|circle| is_they(&circle.people)) {
            self.fact.audience = Audience::Circle(group.id);
            return;
        }
        let session = Account::session(cx);
        let made = online(cx, async move { session.choose_people(None, carers).await });
        cx.spawn(async move |this, cx| {
            // Without an answer it stays private, which is never wrong.
            let Ok(circle) = made.await else { return };
            _ = this.update(cx, |this, cx| {
                let audience = Audience::Circle(circle.id);
                Circles::learn(circle, cx);
                if !this.has_chosen {
                    this.fact.audience = audience;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn written(&self, cx: &App) -> Fact {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        Fact {
            name: text(&self.name),
            value: self.value.read(cx).value().trim().to_owned(),
            category: text(&self.category),
            ..self.fact.clone()
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fact = self.written(cx);
        if self.busy || fact.name.is_empty() || fact.value.is_empty() {
            return;
        }
        if self.before.as_ref() == Some(&fact) {
            return close_dialog(window, cx);
        }
        (self.busy, self.trouble) = (true, None);
        let (session, before, id) = (Account::session(cx), self.before.clone(), fact.id);
        let answer = online(cx, async move { session.save_fact(&fact).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => {
                        let back = async move |session: Session| match before {
                            Some(before) => session.save_fact(&before).await.map(drop),
                            None => session.remove_fact(id).await,
                        };
                        can_undo(back, cx);
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fact) = self.before.clone() else { return };
        let (session, id) = (Account::session(cx), fact.id);
        let answer = online(cx, async move { session.remove_fact(id).await });
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(()) => gone(
                    format!("Deleted “{}”", fact.name),
                    async move |session: Session| session.save_fact(&fact).await.map(drop),
                    cx,
                ),
                Err(error) => did_not_work("Couldn't delete the detail.", &error, cx),
            });
        })
        .detach();
        close_dialog(window, cx);
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let written = self.written(cx);
        let this = cx.weak_entity();
        let audience = visible_to("audience", self.fact.audience, cx, move |audience, _, cx| {
            _ = this.update(cx, |this, cx| {
                (this.fact.audience, this.has_chosen) = (audience, true);
                cx.notify();
            });
        });
        let means = form_words(seen_by_means(self.fact.audience, cx), cx);
        let save = Button::new("save", if self.before.is_some() { "Save" } else { "Add" })
            .kind(Kind::Primary)
            .needs((written.name.is_empty() || written.value.is_empty()).then_some("Fill in both fields"))
            .busy(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let delete = self.before.is_some().then(|| {
            Button::new("delete", "Delete")
                .kind(Kind::Danger)
                .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx)))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                FormGroup::new()
                    .child(Field::new(&self.name, "Label"))
                    .child(LongField::new(&self.value, "Details").height(px(64.)))
                    .child(Field::new(&self.category, "Category (optional)")),
            )
            .child(FormGroup::new().child(div().w_full().child(audience).child(means)))
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(dialog_buttons(save, cancel, delete, cx))
    }
}

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{ClipboardItem, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, Section, failure, online, words::until};
use hub_client::protocol::{InviteCreated, PersonSummary, Role, clean_name};
use hub_ui::{ActiveStyle, Avatar, Button, Card, Field, Icon, Notice, PAGE_WIDTH, StyledText, Tone, page, row};
use uuid::Uuid;

pub const PEOPLE: Section =
    Section::new("people", "People", Icon::People, |window, cx| cx.new(|cx| People::new(window, cx)).into())
        .glance(|_, cx| cx.new(Faces::new).into());

/// On Home: who is there.
struct Faces(Loaded<Vec<PersonSummary>>);

impl Faces {
    fn new(cx: &mut Context<Self>) -> Self {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.0, async move { session.people().await });
        Self(Loaded::Loading)
    }
}

impl Render for Faces {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const ROOM: usize = 6;
        let style = cx.style();
        self.0.show(cx, |people| {
            let names: Vec<&str> =
                people.iter().filter_map(|person| person.person.name.split_whitespace().next()).collect();
            let words = match names.as_slice() {
                [_] => "Only you so far. Invite the others at home.".to_owned(),
                [others @ .., last] if names.len() <= ROOM => format!("{} and {last}", others.join(", ")),
                _ => format!("{} people", names.len()),
            };
            let faces = people.iter().take(ROOM).enumerate().map(|(i, person)| {
                // An edge in the colour of the card, so that they stand apart.
                div()
                    .when(i > 0, |this| this.ml(px(-9.)))
                    .rounded_full()
                    .border_2()
                    .border_color(style.colors.flyout)
                    .child(Avatar::new(person.person.name.clone()).size(px(36.)))
            });
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(div().flex().children(faces))
                .child(div().text_caption(&style).child(words))
                .into_any_element()
        })
    }
}

/// Everybody the hub knows. Some have an account, some are just remembered.
pub struct People {
    people: Loaded<Vec<PersonSummary>>,
    name: Entity<InputState>,
    adding: bool,
    /// For whom an invitation is being made, or was made just now.
    invite: Option<Invite>,
    trouble: Option<SharedString>,
}

struct Invite {
    person: Uuid,
    name: String,
    link: Option<InviteCreated>,
    copied: bool,
}

impl People {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::load(cx);
        let name = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.add(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        Self { people: Loaded::Loading, name, adding: false, invite: None, trouble: None }
    }

    fn load(cx: &mut Context<Self>) {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.people, async move { session.people().await });
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(name) = clean_name(&self.name.read(cx).value()) else { return };
        if self.adding {
            return;
        }
        self.adding = true;
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.add_person(&name).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.adding = false;
                match answer {
                    Ok(_) => {
                        this.name.update(cx, |name, cx| name.set_value("", window, cx));
                        Self::load(cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn invite(&mut self, person: Uuid, name: String, cx: &mut Context<Self>) {
        self.invite = Some(Invite { person, name, link: None, copied: false });
        self.trouble = None;
        let session = Account::session(cx);
        let call = online(cx, async move { session.invite(person).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(link) => {
                        if let Some(invite) = this.invite.as_mut().filter(|invite| invite.person == person) {
                            invite.link = Some(link);
                        }
                    }
                    Err(error) => {
                        this.invite = None;
                        this.trouble = Some(failure(&error, cx));
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(invite) = &mut self.invite else { return };
        let Some(link) = &invite.link else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(link.link.clone()));
        invite.copied = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            this.update(cx, |this, cx| {
                if let Some(invite) = &mut this.invite {
                    invite.copied = false;
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn person(&self, person: &PersonSummary, first: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let me = &cx.global::<Account>().me;
        let owner = me.role == Role::Owner;
        let id = person.person.id;
        let name = person.person.name.clone();
        let text = match &person.account {
            Some(_) if id == me.person.id => "You".to_owned(),
            Some(account) if account.role == Role::Owner => format!("{}, runs the hub", account.username),
            Some(account) => account.username.clone(),
            None => "No account yet".to_owned(),
        };
        let mut actions = Vec::new();
        if owner && person.account.is_none() {
            let making = self.invite.as_ref().is_some_and(|invite| invite.person == id && invite.link.is_none());
            let invite = {
                let name = name.clone();
                cx.listener(move |this, _, _, cx| this.invite(id, name.clone(), cx))
            };
            let button = Button::new(SharedString::from(id.to_string()), "Invite").icon(Icon::Link).busy(making);
            actions.push(button.on_click(invite).into_any_element());
        }
        row(Avatar::new(name.clone()).size(px(40.)), name, text, actions, first, cx)
    }

    fn invitation(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let invite = self.invite.as_ref()?;
        let link = invite.link.as_ref()?;
        let style = cx.style();
        let words =
            format!("Send it to {} and nobody else. It works once, until {}.", invite.name, until(link.expires_at));
        Some(
            Notice::new(Tone::Success, format!("The invitation for {} is ready", invite.name)).text(words).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .pt(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_caption(&style)
                            .font_family(style.mono_font.clone())
                            .child(link.link.clone()),
                    )
                    .child(
                        Button::new("copy", if invite.copied { "Copied" } else { "Copy link" })
                            .primary()
                            .icon(if invite.copied { Icon::Check } else { Icon::Copy })
                            .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                    ),
            ),
        )
    }
}

impl Render for People {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.global::<Account>().me.role == Role::Owner;
        let list = match &self.people {
            Loaded::Ready(people) => {
                let mut card = Card::new().flush();
                for (i, person) in people.iter().enumerate() {
                    card = card.child(self.person(person, i == 0, cx));
                }
                card.into_any_element()
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let text = "Family, friends and everybody else your home should remember.";
        page("people", "People", text, cx).child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .max_w(PAGE_WIDTH)
                .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
                .children(self.invitation(cx))
                .child(list)
                .child(
                    Card::new().child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(12.))
                            .child(
                                div().flex_1().max_w(px(360.)).child(
                                    Field::new(&self.name, "Add somebody").icon(Icon::Person).disabled(self.adding),
                                ),
                            )
                            .child(
                                Button::new("add", "Add")
                                    .icon(Icon::Add)
                                    .large()
                                    .busy(self.adding)
                                    .disabled(self.name.read(cx).value().trim().is_empty())
                                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                            ),
                    ).child(div().text_caption(&cx.style()).child(if owner {
                        "Children and grandparents can be here without an account. Invite whoever should use the apps."
                    } else {
                        "The person who runs the hub can invite them to use the apps."
                    })),
                ),
        )
    }
}

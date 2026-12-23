//! One person, in a window of their own: what is on with them, photos of them, and what can be done for them.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, ClickEvent, ClipboardItem, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, HomePeople, Loaded, Sign, Thing, failure, now_showing, online, words::until};
use hub_calendar_ui::{Birthday, With, birthdays, next_with, set_birthday};
use hub_client::protocol::{InviteCreated, PersonSummary, Role};
use hub_files_ui::{Shown, choose_picture, photos_of};
use hub_messages_ui::{ShareWith, WhereIs, can_write_to, write_to};
use hub_ui::{ActiveStyle, Avatar, Button, Changeable, Field, Icon, Notice, StyledText, Tone, Toolbar, flyout, smooth};
use uuid::Uuid;

use super::{PEOPLE, TOPICS};

/// The key, the title and the sign of a window about somebody.
fn known(person: Uuid, cx: &App) -> (String, SharedString, Sign) {
    let name: SharedString = HomePeople::name(person, cx).unwrap_or(PEOPLE.name).to_owned().into();
    (format!("{}:{person}", PEOPLE.id), name.clone(), Sign::Face { name, person: Some(person) })
}

pub fn thing(person: Uuid, cx: &mut App) -> Thing {
    let (key, name, sign) = known(person, cx);
    Thing::new(key, name, sign, (620., 780.), move |window, cx| cx.new(|cx| Person::new(person, window, cx)))
}

pub fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

struct Person {
    id: Uuid,
    people: Loaded<Vec<PersonSummary>>,
    birthdays: Loaded<Vec<Birthday>>,
    next: Entity<With>,
    photos: Entity<Shown>,
    where_is: Entity<WhereIs>,
    share: Entity<ShareWith>,
    /// The day they were born, while somebody writes it.
    born: Entity<InputState>,
    asks: bool,
    invite: Option<InviteCreated>,
    copied: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Person {
    fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        Loaded::follow(cx, &["people", "calendars"], |this: &mut Self| &mut this.birthdays, birthdays);
        // Windows come back before the hub has said who is at home, and names change.
        let say = move |window: &mut Window, cx: &mut App| {
            let (key, name, sign) = known(id, cx);
            now_showing(key, name, sign, window, cx);
        };
        window.defer(cx, say);
        cx.observe_global_in::<HomePeople>(window, move |_, window, cx| say(window, cx)).detach();
        let born = cx.new(|cx| InputState::new(window, cx).placeholder("3 May 2014"));
        cx.subscribe_in(&born, window, |this, _, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_birthday(cx);
            }
        })
        .detach();
        Self {
            id,
            people: Loaded::Loading,
            birthdays: Loaded::Loading,
            next: next_with(id, cx),
            photos: photos_of(id, cx),
            where_is: cx.new(|cx| WhereIs::new(id, cx)),
            share: cx.new(|cx| ShareWith::new(id, cx)),
            born,
            asks: false,
            invite: None,
            copied: false,
            busy: false,
            trouble: None,
        }
    }

    fn save_birthday(&mut self, cx: &mut Context<Self>) {
        let text = self.born.read(cx).value().trim().to_owned();
        if text.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        self.trouble = None;
        let call = online(cx, set_birthday(Account::session(cx), self.id, text));
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(Some(_)) => this.asks = false,
                    Ok(None) => {
                        this.trouble = Some("Write the whole date, with the year, such as 3 May 2014.".into());
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn invite(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.trouble = None;
        let (session, id) = (Account::session(cx), self.id);
        let call = online(cx, async move { session.invite(id).await });
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(link) => this.invite = Some(link),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &self.invite else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(link.link.clone()));
        self.copied = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Their face and name, and what can be done.
    fn top(&self, person: &PersonSummary, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let me = &cx.global::<Account>().me;
        let (is_me, is_owner) = (me.person.id == self.id, me.role == Role::Owner);
        let has_account = person.account.is_some();
        let name = person.person.name.clone();
        let avatar = Avatar::new(name.clone()).of(self.id).size(px(112.));
        // Everybody chooses their own, and the owner chooses for those who cannot.
        let avatar = if is_me || (is_owner && !has_account) {
            let label = if is_me { "Choose your picture".to_owned() } else { format!("Choose a picture of {name}") };
            let person = person.person.clone();
            let choose = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                choose_picture(person.clone(), None, window, cx);
            };
            Changeable::new("face", label, avatar, choose).into_any_element()
        } else {
            avatar.into_any_element()
        };
        let birthday = self.birthdays.ready().and_then(|all| all.iter().find(|birthday| birthday.person == self.id));
        let words =
            birthday.map(|birthday| format!("{} on {}", capital(&birthday.words), birthday.day.strftime("%A %-d %B")));
        let role = match &person.account {
            Some(_) if is_me => Some("This is you"),
            Some(account) if account.role == Role::Owner => Some("Runs the hub"),
            Some(_) => None,
            None => Some("Has no account"),
        };
        let words = words.into_iter().chain(role.map(Into::into)).collect::<Vec<_>>().join(" · ");
        let id = self.id;
        let write = (!is_me && can_write_to(id, cx)).then(|| {
            Button::new("write", "Write").primary().icon(Icon::Comment).on_click(move |_, _, cx| write_to(id, cx))
        });
        let ask = (self.birthdays.ready().is_some() && birthday.is_none()).then(|| self.ask_birthday(is_me, cx));
        let invite = (is_owner && !has_account).then(|| self.ask_invite(&person.person.name, cx));
        div().flex().items_center().gap(px(24.)).child(avatar).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().heading(&style, px(34.)).truncate().child(name))
                .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .pt(px(14.))
                        .children(
                            write.map(|write| {
                                div().flex().flex_wrap().gap(px(8.)).child(write).child(self.share.clone())
                            }),
                        )
                        .children(invite)
                        .children(ask),
                ),
        )
    }

    /// The button for a birthday. It asks in a small sheet next to it, so that the page stays as it is.
    fn ask_birthday(&self, is_me: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        let trigger = Button::new("birthday", if is_me { "Add your birthday" } else { "Add their birthday" })
            .icon(Icon::Named("birthday"));
        let content = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                let save = this.clone();
                let Self { born, busy, trouble, .. } = this.read(cx);
                let field = div().flex_1().child(Field::new(born, "Born on").disabled(*busy));
                let button = Button::new("save", "Save")
                    .primary()
                    .large()
                    .busy(*busy)
                    .on_click(move |_, _, cx| save.update(cx, |this, cx| this.save_birthday(cx)));
                let trouble = trouble.clone().map(|words| Notice::new(Tone::Critical, words));
                div()
                    .w(px(320.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().flex().items_end().gap(px(8.)).child(field).child(button))
                    .child(smooth("trouble").in_gap(px(12.)).children(trouble))
            }
        };
        flyout("ask-birthday", trigger, Anchor::TopLeft, content, cx).open(self.asks).on_open_change(
            move |open, window, cx| {
                this.update(cx, |this, cx| {
                    (this.asks, this.trouble) = (*open, None);
                    if *open {
                        this.born.update(cx, |born, cx| born.focus(window, cx));
                    }
                    cx.notify();
                });
            },
        )
    }

    /// The button that makes a link for somebody to come in with, and shows it next to it.
    fn ask_invite(&self, name: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (this, name) = (cx.entity(), name.to_owned());
        let trigger = Button::new("invite", "Invite").icon(Icon::Link);
        let content = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                let style = cx.style();
                let Self { invite, copied, trouble, .. } = this.read(cx);
                let words = match (invite, trouble) {
                    (Some(link), _) => {
                        let until = until(link.expires_at);
                        format!("Send this link to {name} and nobody else. It works once, until {until}.")
                    }
                    (None, Some(trouble)) => trouble.to_string(),
                    (None, None) => format!("Making a link for {name}…"),
                };
                let link = invite.as_ref().map(|link| link.link.clone()).unwrap_or_default();
                let copy = this.clone();
                let copy = Button::new("copy", if *copied { "Copied" } else { "Copy link" })
                    .primary()
                    .disabled(invite.is_none())
                    .icon(if *copied { Icon::Check } else { Icon::Copy })
                    .on_click(move |_, _, cx| copy.update(cx, |this, cx| this.copy(cx)));
                // As high from the start as with the link in it.
                div()
                    .w(px(360.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().min_h(px(40.)).text_body(&style).child(words))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_caption(&style)
                                    .font_family(style.mono_font.clone())
                                    .child(link),
                            )
                            .child(copy),
                    )
            }
        };
        flyout("ask-invite", trigger, Anchor::TopLeft, content, cx).on_open_change(move |open, _, cx| {
            this.update(cx, |this, cx| {
                this.trouble = None;
                if *open && this.invite.is_none() && !this.busy {
                    this.invite(cx);
                }
            });
        })
    }
}

impl Render for Person {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let person =
            self.people.ready().map(|people| people.iter().find(|person| person.person.id == self.id).cloned());
        let part = |words: &'static str, body: gpui_kit::AnyElement| {
            div().flex().flex_col().gap(px(10.)).child(div().text_strong(&style).child(words)).child(body)
        };
        let body = match person {
            None => self.people.show(cx, |_| div().into_any_element()),
            Some(None) => Notice::new(Tone::Info, "This person is not here any more").into_any_element(),
            Some(Some(person)) => div()
                .flex()
                .flex_col()
                .gap(px(28.))
                .child(self.top(&person, cx))
                .child(smooth("where").in_gap(px(28.)).child(self.where_is.clone()))
                .child(part(
                    "Coming up",
                    smooth("next").child(div().mx(px(-12.)).child(self.next.clone())).into_any_element(),
                ))
                .child(part("Photos", smooth("photos").child(self.photos.clone()).into_any_element()))
                .into_any_element(),
        };
        div().size_full().flex().flex_col().bg(style.colors.pane).child(Toolbar::new("").bare()).child(
            div()
                .id("person")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(32.))
                .pt(px(8.))
                .pb(px(32.))
                .child(div().max_w(px(760.)).mx_auto().child(body)),
        )
    }
}

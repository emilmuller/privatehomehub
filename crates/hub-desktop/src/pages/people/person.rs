//! One person, beside the list of everybody or in a window of their own: what is on with them, photos of them, and what can be done for them.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, ClickEvent, ClipboardItem, Context, Entity, SharedString, Window, div, px};
use hub_app::{
    Account, HomePeople, Loaded, Sign, Thing, failure, now_showing, online,
    words::{capital, until},
};
use hub_calendar_ui::{Birthday, With, birthdays, next_with};
use hub_client::protocol::{InviteCreated, PersonSummary, Role};
use hub_elements_ui::{Additions, additions};
use hub_files_ui::{Shown, choose_picture, photos_of};
use hub_messages_ui::{ShareWith, WhereIs, can_write_to, write_to};
use hub_ui::{ActiveStyle, Avatar, Button, Changeable, Icon, Notice, StyledText, Tone, Toolbar, flyout, smooth};
use uuid::Uuid;

use super::{
    PEOPLE, TOPICS,
    care::{self, Care, decides_for, is_offered, looked_after_by},
    first_name,
    one_line::{OneLine, Saved},
};

/// The key, the title and the sign of a window about somebody.
fn known(person: Uuid, cx: &App) -> (String, SharedString, Sign) {
    let name: SharedString = HomePeople::name(person, cx).unwrap_or(PEOPLE.name).to_owned().into();
    (format!("{}:{person}", PEOPLE.id), name.clone(), Sign::Face { name, person: Some(person) })
}

pub fn thing(person: Uuid, cx: &mut App) -> Thing {
    let (key, name, sign) = known(person, cx);
    Thing::new(key, name, sign, (620., 780.), move |window, cx| cx.new(|cx| Person::new(person, false, window, cx)))
}

pub struct Person {
    id: Uuid,
    /// It stands beside the list of everybody.
    is_inner: bool,
    people: Loaded<Vec<PersonSummary>>,
    birthdays: Loaded<Vec<Birthday>>,
    next: Entity<With>,
    photos: Entity<Shown>,
    where_is: Entity<WhereIs>,
    /// What programs of this home add to every person.
    additions: Entity<Additions>,
    share: Entity<ShareWith>,
    care: Entity<Care>,
    /// The day they were born, as long as nobody has said it.
    birthday: Entity<OneLine>,
    asks_birthday: bool,
    invite: Option<InviteCreated>,
    copied: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Person {
    pub fn new(id: Uuid, is_inner: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        Loaded::follow(cx, &["people", "calendars"], |this: &mut Self| &mut this.birthdays, birthdays);
        if !is_inner {
            // Windows come back before the hub has said who is at home, and names change.
            let say = move |window: &mut Window, cx: &mut App| {
                let (key, name, sign) = known(id, cx);
                now_showing(key, name, sign, window, cx);
            };
            window.defer(cx, say);
            cx.observe_global_in::<HomePeople>(window, move |_, window, cx| say(window, cx)).detach();
        }
        let care = cx.new(|cx| Care::new(id, window, cx));
        cx.observe(&care, |_, _, cx| cx.notify()).detach();
        let birthday = cx.new(|cx| care::birthday(id, window, cx));
        cx.subscribe(&birthday, |this, _, _: &Saved, cx| {
            this.asks_birthday = false;
            cx.notify();
        })
        .detach();
        let additions = additions("people.person", Some(id), None, cx);
        cx.observe(&additions, |_, _, cx| cx.notify()).detach();
        Self {
            id,
            is_inner,
            people: Loaded::Loading,
            birthdays: Loaded::Loading,
            next: next_with(id, cx),
            photos: photos_of(id, cx),
            where_is: cx.new(|cx| WhereIs::new(id, cx)),
            additions,
            share: cx.new(|cx| ShareWith::new(id, cx)),
            care,
            birthday,
            asks_birthday: false,
            invite: None,
            copied: false,
            busy: false,
            trouble: None,
        }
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
        let home = &cx.global::<Account>().me.hub.name;
        let invitation = invitation(home, &link.link, hub_release::app_for_others().as_deref());
        cx.write_to_clipboard(ClipboardItem::new_string(invitation));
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
    fn top(
        &self,
        person: &PersonSummary,
        people: &[PersonSummary],
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let style = cx.style();
        let me = &cx.global::<Account>().me;
        let (is_me, is_in_charge) = (me.person.id == self.id, me.role.is_in_charge());
        let has_account = person.account.is_some();
        let decides = decides_for(person, cx);
        let name = person.person.name.clone();
        let avatar = Avatar::new(name.clone()).of(self.id).size(px(112.));
        let avatar = if decides {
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
            Some(account) => role_in_words(account.role).map(str::to_owned),
            None if person.removed.is_some() => Some("Account removed".to_owned()),
            None => looked_after_by(person, people, cx).or_else(|| Some("No account".to_owned())),
        };
        let words =
            words.into_iter().chain(is_me.then(|| "You".to_owned())).chain(role).collect::<Vec<_>>().join(" · ");
        let id = self.id;
        let write = (!is_me && can_write_to(id, cx)).then(|| {
            Button::new("write", "Message").primary().icon(Icon::Comment).on_click(move |_, _, cx| write_to(id, cx))
        });
        let ask = (self.birthdays.ready().is_some() && birthday.is_none()).then(|| self.ask_birthday(is_me, cx));
        let invite = (is_in_charge && !has_account && person.removed.is_none())
            .then(|| self.ask_invite(&person.person.name, cx));
        let restore = (is_in_charge && person.removed.is_some()).then(|| {
            let care = self.care.clone();
            Button::new("restore", "Restore account")
                .icon(Icon::Undo)
                .on_click(move |_, _, cx| care.update(cx, |care, cx| care.ask_to_restore(cx)))
        });
        let care = is_offered(person, cx)
            .then(|| Care::button(&self.care, person.clone(), people.to_vec(), birthday.is_some(), cx));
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
                        .children(ask)
                        .children(invite)
                        .children(restore)
                        .children(care),
                ),
        )
    }

    /// The button for a birthday. It asks in a small sheet next to it, so that the page stays as it is.
    fn ask_birthday(&self, is_me: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        let trigger = Button::new("birthday", if is_me { "Add your birthday" } else { "Add birthday" })
            .icon(Icon::Named("birthday"));
        let sheet = self.birthday.clone();
        let content = move |_: &mut Window, _: &mut App| div().w(px(320.)).child(sheet.clone());
        flyout("ask-birthday", trigger, Anchor::TopLeft, content, cx).open(self.asks_birthday).on_open_change(
            move |open, window, cx| {
                this.update(cx, |this, cx| {
                    this.asks_birthday = *open;
                    if *open {
                        this.birthday.update(cx, |birthday, cx| birthday.start("", window, cx));
                    }
                    cx.notify();
                });
            },
        )
    }

    /// The button that makes a link for somebody to come in with, and shows it next to it. The account is for the same
    /// person, so everything that is about them stays.
    fn ask_invite(&self, name: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (this, name) = (cx.entity(), first_name(name).to_owned());
        let trigger = Button::new("invite", format!("Create an account for {name}")).icon(Icon::Link);
        let content = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                let style = cx.style();
                let Self { invite, copied, trouble, .. } = this.read(cx);
                let words = match (invite, trouble) {
                    (Some(link), _) => {
                        let until = until(link.expires_at);
                        format!("Send this invitation only to {name}. It works once and expires {until}.")
                    }
                    (None, Some(trouble)) => trouble.to_string(),
                    (None, None) => format!("Creating an invitation for {name}…"),
                };
                let how = match hub_release::app_for_others() {
                    Some(_) => "It includes a link to download the app.".to_owned(),
                    None => format!("{name} can paste it into the app."),
                };
                let copy = this.clone();
                let copy = Button::new("copy", if *copied { "Copied" } else { "Copy invitation" })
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
                    .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(format!(
                        "{name} chooses a password and keeps everything that's here. After that, only {name} can edit \
                         their profile, and nobody else can see their private data, including {name}'s previous \
                         manager."
                    )))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(div().flex_1().min_w_0().text_caption(&style).child(how))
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

/// What somebody is on the hub, if they do more than live there.
pub fn role_in_words(role: Role) -> Option<&'static str> {
    match role {
        Role::Owner => Some("Owner"),
        Role::Administrator => Some("Administrator"),
        Role::Member => None,
    }
}

/// What somebody gets who has never heard of all this. The app finds the link in it.
fn invitation(home: &str, link: &str, app: Option<&str>) -> String {
    let get = app.map(|app| format!("1. Get the app for Windows and open it: {app}\n2. ")).unwrap_or_default();
    format!(
        "You're invited to join {home} on Private Home Hub.\n\n{get}Copy this whole message and paste it into the app.\n\n{link}"
    )
}

impl Render for Person {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let people = self.people.ready().cloned();
        let person = people.as_ref().map(|people| people.iter().find(|person| person.person.id == self.id).cloned());
        let part = |words: &'static str, body: gpui_kit::AnyElement| {
            div().flex().flex_col().gap(px(10.)).child(div().text_strong(&style).child(words)).child(body)
        };
        let additions = Some(self.additions.clone()).filter(|additions| !additions.read(cx).is_empty(cx));
        let body = match person {
            None => self.people.show(cx, |_| div().into_any_element()),
            Some(None) => Notice::new(Tone::Info, "This person no longer exists").into_any_element(),
            Some(Some(person)) => div()
                .flex()
                .flex_col()
                .gap(px(28.))
                .child(self.top(&person, people.as_deref().unwrap_or_default(), cx))
                .child(smooth("where").in_gap(px(28.)).child(self.where_is.clone()))
                .child(smooth("additions").in_gap(px(28.)).children(additions))
                .child(part(
                    "Upcoming",
                    smooth("next").child(div().mx(px(-12.)).child(self.next.clone())).into_any_element(),
                ))
                .child(part("Photos", smooth("photos").child(self.photos.clone()).into_any_element()))
                .into_any_element(),
        };
        let toolbar = Toolbar::new("").bare();
        let toolbar = match self.is_inner {
            true => toolbar.inner().places(HomePeople::name(self.id, cx).unwrap_or(PEOPLE.name).to_owned()),
            false => toolbar,
        };
        div().size_full().flex().flex_col().bg(style.colors.pane).child(toolbar).child(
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

#[cfg(test)]
mod tests {
    use hub_client::protocol::{HubKey, HubLink};

    use super::*;

    #[test]
    fn the_app_understands_the_whole_invitation() {
        let link = HubLink {
            addresses: vec!["192.168.1.20:7443".into()],
            hub_key: HubKey([7; 32]),
            secret: "s3cret".into(),
            place: None,
        };
        let app = "https://example.com/PrivateHomeHubSetup.exe";
        for app in [None, Some(app)] {
            assert_eq!(invitation("Our home", &link.to_string(), app).parse(), Ok(link.clone()));
        }
    }
}

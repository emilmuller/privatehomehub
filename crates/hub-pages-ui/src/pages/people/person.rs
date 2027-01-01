//! One person, beside the list of everybody or in a window of their own: what is on with them, photos of them, and what can be done for them.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, ClipboardItem, Context, Div, Entity, SharedString, Window, div, px,
};
use hub_app::{
    AccessChip, Account, AskHub, Circles, Fact as AccessFact, HomePeople, InTab, Loaded, Sign, Thing, failure,
    words::{capital, until},
};
use hub_attachments_ui::AttachmentList;
use hub_calendar_ui::{With, next_with};
use hub_client::Birthday;
use hub_client::protocol::{
    Audience, InviteCreated, PersonSummary, Role,
    contacts::{Contacts, Is},
    search::Named,
    wiki::WikiCard,
};
use hub_elements_ui::{Additions, additions};
use hub_fields_ui::Details;
use hub_files_ui::{Shown, choose_picture, photos_of};
use hub_messages_ui::{ShareWith, WhereIs, can_write_to, write_to};
use hub_ui::{
    ActiveStyle, Avatar, Button, CARD_EDGE, Changeable, Faces, FormGroup, Icon, Link, Notice, PAGE_EDGE, Scrolls,
    StyledText, Tone, Toolbar, flyout, page_width, pt, screen_about, smooth, switch, wide,
};
use hub_views::people::{NO_ACCOUNT, Rights, is_young, looked_after_by, relation, role_in_words};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use uuid::Uuid;

use super::{
    PEOPLE, TOPICS,
    belonging::Belonging,
    care::{self, Care, Change, Replaced},
    child::{self, Child},
    first_name, firsts,
    new_account::new_account,
    one_line::{OneLine, Saved},
    permissions,
    ways::{self, Whose},
    wiki,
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
    contacts: Loaded<Contacts>,
    /// The pages of the wiki, of which some are about them.
    wiki: Loaded<Vec<WikiCard>>,
    next: Entity<With>,
    photos: Entity<Shown>,
    attachments: Entity<AttachmentList>,
    where_is: Entity<WhereIs>,
    /// What whoever looks may know about them.
    details: Entity<Details>,
    /// What programs of this home add to every person.
    additions: Entity<Additions>,
    share: Entity<ShareWith>,
    belonging: Entity<Belonging>,
    care: Entity<Care>,
    /// Only for the account of a child that whoever looks manages.
    child: Option<Entity<Child>>,
    /// The same, and the child sees it too.
    permissions: Option<permissions::Parts>,
    /// The day they were born, as long as nobody has said it.
    birthday: Entity<OneLine>,
    asks_birthday: bool,
    /// Whether the invitation is for the account of a child. `None` until somebody has said so.
    is_child: Option<bool>,
    asks_invite: bool,
    invite: Option<InviteCreated>,
    copied: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Person {
    pub fn new(id: Uuid, is_inner: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.people, |session| async move { session.people().await });
        Loaded::follow(
            cx,
            &["people", "calendars"],
            |this: &mut Self| &mut this.birthdays,
            async |session| session.birthdays().await,
        );
        ways::follow(cx, |this: &mut Self| &mut this.contacts);
        Loaded::follow(cx, &["wiki"], |this: &mut Self| &mut this.wiki, |session| async move { session.wiki().await });
        if !is_inner {
            // Windows come back before the hub has said who is at home, and names change.
            let tab = InTab::here(window, cx);
            let say = move |window: &mut Window, cx: &mut App| {
                let (key, name, sign) = known(id, cx);
                tab.shows(key, name, sign, window, cx);
            };
            window.defer(cx, say);
            cx.observe_global_in::<HomePeople>(window, move |_, window, cx| say(window, cx)).detach();
        }
        let care = cx.new(|cx| Care::new(id, is_inner, window, cx));
        cx.observe(&care, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&care, |this, _, _: &Replaced, cx| this.open_invitation(false, cx)).detach();
        let birthday = cx.new(|cx| care::birthday(id, window, cx));
        cx.subscribe(&birthday, |this, _, _: &Saved, cx| {
            this.asks_birthday = false;
            cx.notify();
        })
        .detach();
        cx.observe_global::<Circles>(|_, cx| cx.notify()).detach();
        let additions = additions("people.person", Some(id), None, cx);
        cx.observe(&additions, |_, _, cx| cx.notify()).detach();
        let (photos, details) = (photos_of(id, cx), cx.new(|cx| Details::new(id, "", cx)));
        cx.observe(&photos, |_, _, cx| cx.notify()).detach();
        cx.observe(&details, |_, _, cx| cx.notify()).detach();
        let attachments = AttachmentList::for_group(Named::thing(id), Audience::Home, cx);
        cx.observe(&attachments, |_, _, cx| cx.notify()).detach();
        Self {
            id,
            is_inner,
            people: Loaded::Loading,
            birthdays: Loaded::Loading,
            contacts: Loaded::Loading,
            wiki: Loaded::Loading,
            next: next_with(id, cx),
            photos,
            attachments,
            where_is: cx.new(|cx| WhereIs::new(id, cx)),
            details,
            additions,
            share: cx.new(|cx| ShareWith::new(id, cx)),
            belonging: cx.new(|cx| Belonging::new(id, Is::Person, window, cx)),
            care,
            child: None,
            permissions: None,
            birthday,
            asks_birthday: false,
            is_child: None,
            asks_invite: false,
            invite: None,
            copied: false,
            busy: false,
            trouble: None,
        }
    }

    fn invite(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.trouble = None;
        let (session, id, is_child) = (Account::session(cx), self.id, self.is_child.unwrap_or(false));
        cx.ask(async move { session.invite(id, is_child).await }, |this, answer, cx| {
            this.busy = false;
            match answer {
                Ok(link) => this.invite = Some(link),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    /// Makes an invitation right away and shows it, for somebody who was only just added.
    pub fn open_invitation(&mut self, is_child: bool, cx: &mut Context<Self>) {
        (self.asks_invite, self.is_child) = (true, Some(is_child));
        self.invite(cx);
    }

    /// Only one invitation works at a time, so this one takes the place of the last.
    fn invite_child(&mut self, is_child: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.is_child = Some(is_child);
        self.invite = None;
        self.invite(cx);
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
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let me = &cx.global::<Account>().me.clone();
        let rights = Rights { me, person };
        let (is_me, is_in_charge) = (me.person.id == self.id, me.role.is_in_charge());
        let has_account = person.account.is_some();
        let decides = rights.decides();
        let name = person.person.name.clone();
        let size = px(112.);
        let avatar = Avatar::new(name.clone()).of(self.id).size(size);
        let avatar = if decides {
            let label = if Faces::knows(self.id, cx) { ways::CHANGE_PICTURE } else { ways::ADD_PICTURE };
            let person = person.person.clone();
            let choose = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                choose_picture(person.clone(), None, window, cx);
            };
            Changeable::around("face", label, avatar, size, choose).into_any_element()
        } else {
            avatar.into_any_element()
        };
        let birthday = self.birthdays.ready().and_then(|all| all.iter().find(|birthday| birthday.person == self.id));
        let words =
            birthday.map(|birthday| format!("{} on {}", capital(&birthday.words), birthday.day.strftime("%A %-d %B")));
        let role = match &person.account {
            Some(account) if account.role == Role::Child => {
                Some(looked_after_by(person, people, me.person.id).unwrap_or_else(|| "Child account".into()))
            }
            Some(account) => role_in_words(account.role).map(str::to_owned),
            None if let Some(removed) = &person.removed => {
                let day = TimeZone::system().to_datetime(removed.at).strftime("%-d %B %Y");
                Some(format!("Account removed on {day}"))
            }
            None => looked_after_by(person, people, me.person.id).or_else(|| Some(NO_ACCOUNT.to_owned())),
        };
        let relation = self.contacts.ready().and_then(|contacts| relation(self.id, contacts));
        let relation = if is_me { Some("You".to_owned()) } else { relation };
        let words = relation.into_iter().chain(words).chain(role).collect::<Vec<_>>().join(" · ");
        let id = self.id;
        let write = (!is_me && can_write_to(id, cx)).then(|| {
            Button::new("write", "Message").primary().icon(Icon::Comment).on_click(move |_, _, cx| write_to(id, cx))
        });
        let ask = (self.birthdays.ready().is_some() && birthday.is_none()).then(|| self.ask_birthday(is_me, cx));
        let invite = (is_in_charge && !has_account).then(|| {
            let is_young = person.birthday.is_some_and(|born| is_young(born, ZonedDateTime::now().date()));
            let managed_by = looked_after_by(person, people, me.person.id).unwrap_or_else(|| "Managed by you".into());
            self.ask_invite(&person.person.name, is_young, managed_by, person.removed.is_some(), cx)
        });
        let restore = (rights.restores_account() && !has_account).then(|| {
            let (care, person) = (self.care.clone(), person.clone());
            Button::new("restore", "Restore account").icon(Icon::Undo).on_click(move |_, window, cx| {
                care.update(cx, |care, cx| care.ask(Change::RestoreAccount, &person, window, cx));
            })
        });
        let care = rights
            .any(Timestamp::now())
            .then(|| Care::button(&self.care, person.clone(), people.to_vec(), birthday.is_some(), cx));
        let write = write.map(|write| div().flex().flex_wrap().gap(px(8.)).child(write).child(self.share.clone()));
        let buttons = write.map(IntoElement::into_any_element).into_iter();
        let buttons = buttons.chain(ask.map(IntoElement::into_any_element));
        let buttons = buttons.chain(invite.map(IntoElement::into_any_element));
        let buttons = buttons.chain(restore.map(IntoElement::into_any_element));
        let buttons = buttons.chain(care.map(IntoElement::into_any_element));
        headed(avatar, name, words, buttons.collect(), window, cx)
    }

    /// How to reach them, for whoever lives here. Those who decide for them can change it. As long as there is nothing, only
    /// the links are left, see [`firsts`].
    fn ways(&self, person: &PersonSummary, cx: &App) -> (Option<AnyElement>, Vec<Link>) {
        let Some(contacts) = self.contacts.ready() else { return (None, Vec::new()) };
        let ways = ways::of_person(contacts, self.id);
        let me = &cx.global::<Account>().me;
        let decides = Rights { me, person }.decides();
        let is_me = me.person.id == self.id;
        let (id, name) = (self.id, SharedString::from(person.person.name.clone()));
        let rows = ways::lines(&name, &ways, cx).into_iter().chain(ways::own_lines(id, &name, contacts, cx));
        let rows: Vec<_> = rows.collect();
        let is_grown_up = person.account.as_ref().is_some_and(|account| account.role != Role::Child);
        let who = match (is_me, is_grown_up) {
            (true, true) => "Only you can edit them.".to_owned(),
            (false, true) => format!("Only {name} can edit them."),
            (_, false) => format!("Only people who manage {name} can edit them."),
        };
        let words = if ways.is_empty() { "Add contact details" } else { "Edit" };
        let relation = (!is_me).then(|| ways::relation_link(id, name.clone(), contacts));
        let change = decides.then(|| {
            Link::new("edit-ways", words, move |_, window, cx| {
                ways::edit(Whose::Person { id, name: name.clone(), ways: ways.clone() }, window, cx);
            })
        });
        let links = relation.into_iter().chain(change);
        if rows.is_empty() {
            return (None, links.collect());
        }
        let facts = [AccessFact::new(Icon::Edit, who), AccessFact::in_the_database()];
        let sign = AccessChip::for_all_of("ways-seen", Audience::Home, facts, cx);
        let group = FormGroup::new().title("Contact details").sign(sign).children(rows);
        (Some(links.fold(group, FormGroup::aside).into_any_element()), Vec::new())
    }

    /// The button for a birthday. It asks in a small sheet next to it, so that the page stays as it is.
    fn ask_birthday(&self, is_me: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity();
        let trigger = Button::new("birthday", if is_me { "Add your birthday" } else { "Add birthday" })
            .icon(Icon::Named("birthday"));
        let sheet = self.birthday.clone();
        let content = move |_: &mut Window, _: &mut App| div().w(px(320.)).child(sheet.clone());
        flyout("ask-birthday", trigger, Anchor::TopCenter, content).open(self.asks_birthday).on_open_change(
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
    /// person, so everything that is about them stays. `is_young` is what it suggests, and `managed_by` says who goes on
    /// looking after a child.
    fn ask_invite(
        &self,
        name: &str,
        is_young: bool,
        managed_by: String,
        has_old_one: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (this, name) = (cx.entity(), first_name(name).to_owned());
        let label = if has_old_one { "Create new account" } else { "Create account" };
        let trigger = Button::new("invite", label).icon(Icon::Link);
        let content = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                let style = cx.style();
                let Self { is_child, invite, copied, trouble, .. } = this.read(cx);
                let is_child = is_child.unwrap_or(is_young);
                let turn = this.clone();
                let turn = switch("is-child", "Child account", is_child, cx, move |on, _, cx| {
                    turn.update(cx, |this, cx| this.invite_child(on, cx));
                });
                let after = match is_child {
                    true => format!(
                        "{managed_by}, also after {name} signs in: profile, permissions, devices and a lost password. \
                         {name} needs permission to chat with people outside your home, for example. {name}'s messages, \
                         email and files stay private, but whoever resets the password can sign in."
                    ),
                    false if has_old_one => format!(
                        "{name} chooses a new password and sees what's shared with everyone at home. What's private in \
                         the old account stays there, and nobody else can see it."
                    ),
                    false => format!(
                        "{name} chooses a password and keeps everything that's here. After that, only {name} can edit \
                         their profile, and nobody else can see their private data, including {name}'s previous \
                         manager."
                    ),
                };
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
                    .child(turn)
                    .child(
                        div().min_h(px(64.)).text_caption(&style).text_color(style.colors.text_secondary).child(after),
                    )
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
        flyout("ask-invite", trigger, Anchor::TopCenter, content).open(self.asks_invite).on_open_change(
            move |open, _, cx| {
                this.update(cx, |this, cx| {
                    (this.asks_invite, this.trouble) = (*open, None);
                    if *open && this.invite.is_none() && !this.busy {
                        this.is_child.get_or_insert(is_young);
                        this.invite(cx);
                    }
                    cx.notify();
                });
            },
        )
    }
}

/// The top of a page about somebody or a group: their face, their name with a line about them, and what can be done. In a
/// narrow window all of it stands in the middle, below the face.
pub fn headed(
    face: impl IntoElement,
    name: impl Into<SharedString>,
    words: impl Into<SharedString>,
    buttons: Vec<AnyElement>,
    window: &Window,
    cx: &App,
) -> Div {
    let style = cx.style();
    let is_narrow = page_width(window, cx) < wide(520.);
    let around = div().flex().items_center();
    let around = if is_narrow { around.flex_col().gap(px(14.)) } else { around.gap(px(24.)) };
    let buttons = (!buttons.is_empty()).then(|| div().flex().flex_wrap().gap(px(8.)).pt(px(14.)).children(buttons));
    around.child(face).child(
        div()
            .map(|this| if is_narrow { this.w_full().items_center().text_center() } else { this.flex_1() })
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().heading(&style, pt(28.)).max_w_full().truncate().child(name.into()))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words.into()))
            .children(buttons.map(|buttons| if is_narrow { buttons.justify_center() } else { buttons })),
    )
}

/// What somebody gets who has never heard of all this. The app finds the link in it.
fn invitation(home: &str, link: &str, app: Option<&str>) -> String {
    let get = app.map(|app| format!("1. Get the app for Windows and open it: {app}\n2. ")).unwrap_or_default();
    format!(
        "You're invited to join {home} on Private Home Hub.\n\n{get}Copy this whole message and paste it into the app.\n\n{link}"
    )
}

impl Render for Person {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let people = self.people.ready().cloned();
        let person = people.as_ref().map(|people| people.iter().find(|person| person.person.id == self.id).cloned());
        // What has a ground of its own stands under words that begin where the ones in a group do.
        let part = |words: &'static str, body: AnyElement| {
            div().flex().flex_col().gap(px(8.)).child(div().px(CARD_EDGE).text_strong(&style).child(words)).child(body)
        };
        let additions = Some(self.additions.clone()).filter(|additions| !additions.read(cx).is_empty(cx));
        let child = match &person {
            Some(Some(person)) => child::part(&mut self.child, person, people.as_deref().unwrap_or_default(), cx),
            _ => None,
        };
        let permissions = match &person {
            Some(Some(person)) => {
                permissions::parts(&mut self.permissions, person, people.as_deref().unwrap_or_default(), cx)
            }
            _ => None,
        };
        let (waiting, permissions) = permissions.map(|parts| (parts.waiting, parts.all)).unzip();
        let child = child.map(|child| part("Child account", child.into_any_element()));
        let there = person.as_ref().and_then(Option::as_ref);
        let (ways, links) = there.map(|person| self.ways(person, cx)).unwrap_or_default();
        let contacts = self.contacts.ready().filter(|_| there.is_some()).cloned();
        let belonging = contacts.as_ref().and_then(|contacts| Belonging::draw(&self.belonging, contacts, cx));
        if let Some(PersonSummary { person, carers, .. }) = there {
            // Nobody looks after themselves.
            let carers = if person.id == cx.global::<Account>().me.person.id { &[][..] } else { carers };
            self.details.update(cx, |details, _| details.tell(first_name(&person.name).to_owned(), carers));
        }
        let wiki = there.and_then(|person| wiki::pages(&person.person.name, self.wiki.ready(), cx));
        let firsts = firsts(links, contacts.as_ref(), &self.belonging, &self.details, &self.attachments, cx);
        let details = Some(self.details.clone()).filter(|details| !details.read(cx).is_empty());
        let attachments =
            (!self.attachments.read(cx).is_empty(cx)).then(|| AttachmentList::group(&self.attachments, cx));
        let photos = (!self.photos.read(cx).has_nothing())
            .then(|| part("Photos", smooth("photos").child(self.photos.clone()).into_any_element()));
        let body = match person {
            None => self.people.show(cx, |_| div().into_any_element()),
            Some(None) => Notice::new(Tone::Info, "This person no longer exists").into_any_element(),
            Some(Some(person)) => div()
                .flex()
                .flex_col()
                .gap(px(28.))
                .child(self.top(&person, people.as_deref().unwrap_or_default(), window, cx))
                .child(smooth("new-account").in_gap(px(28.)).children(new_account(
                    self.id,
                    first_name(&person.person.name),
                    cx,
                )))
                .child(smooth("waiting").in_gap(px(28.)).children(waiting))
                .child(smooth("where").in_gap(px(28.)).child(self.where_is.clone()))
                .child(smooth("ways").in_gap(px(28.)).children(ways))
                .child(smooth("belonging").in_gap(px(28.)).children(belonging))
                .child(smooth("details").in_gap(px(28.)).children(details))
                .child(smooth("wiki").in_gap(px(28.)).children(wiki))
                .child(smooth("its-attachments").in_gap(px(28.)).children(attachments))
                .child(smooth("additions").in_gap(px(28.)).children(additions))
                .child(smooth("firsts").in_gap(px(28.)).children(firsts))
                .child(smooth("next").child(self.next.clone()))
                .child(smooth("its-photos").in_gap(px(28.)).children(photos))
                // What somebody sets for them comes after what there is to know.
                .child(smooth("permissions").in_gap(px(28.)).children(permissions))
                .child(smooth("child").in_gap(px(28.)).children(child))
                .into_any_element(),
        };
        let toolbar = Toolbar::new("");
        let toolbar = match self.is_inner {
            true => toolbar.inner().places(HomePeople::name(self.id, cx).unwrap_or(PEOPLE.name).to_owned()),
            false => toolbar,
        };
        let name = HomePeople::name(self.id, cx).unwrap_or_default().to_owned();
        let body = div().max_w(px(760.)).mx_auto().child(body);
        let body = div().id("person").size_full().scrolls().px(PAGE_EDGE).pt(px(8.)).pb(px(32.)).child(body);
        let page = div().id("person-page").relative().size_full().child(body);
        let page = AttachmentList::takes_drops(&self.attachments, page, cx);
        screen_about(Some(self.id), &name, toolbar, page, cx)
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
            recovery_code: None,
        };
        let app = "https://example.com/PrivateHomeHubSetup.exe";
        for app in [None, Some(app)] {
            assert_eq!(invitation("Our home", &link.to_string(), app).parse(), Ok(link.clone()));
        }
    }
}

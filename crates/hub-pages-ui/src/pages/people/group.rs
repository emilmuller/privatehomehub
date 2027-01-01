//! One group, beside the list of everybody or in a window of its own: who is in it, its chat, and everything that is
//! shared with it, wherever in the app that is.

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, Context, ElementId, Entity, SharedString, Subscription, Window, div, px,
};
use hub_app::{
    Account, Circles, GroupPicture, GroupPictures, HomePeople, InTab, Loaded, Sign, Thing, edit_group, faces,
    group_deeds, group_face, group_sign, seen_by, seen_by_members, show, who_can_see,
};
use hub_calendar_ui::{With, new_event_for, next_in};
use hub_client::protocol::{Audience, Circle, wiki::WikiCard};
use hub_files_ui::{Shown, ask_and_upload_for, drop_for, files_in, photos_in, show_files};
use hub_messages_ui::{GroupTalk, message_group};
use hub_ui::{
    ActiveStyle, Avatar, Button, CARD_EDGE, Card, Changeable, FormGroup, FormOption, GROUP, Icon, LEAST_FACE, Link,
    Notice, PAGE_EDGE, Scrolls, StyledText, Tone, Toolbar, form_block, high, menu, screen_about, smooth,
};
use uuid::Uuid;

use super::{
    PEOPLE, first_name,
    new_account::new_account,
    person::{self, headed},
    wiki,
};

/// Before the id in the key of a window.
const KEY: &str = "group-";

/// The id of a group from the key of its window, see [`thing`].
pub fn from_key(key: &str) -> Option<Uuid> {
    key.strip_prefix(KEY)?.parse().ok()
}

fn known(id: Uuid, cx: &App) -> (String, SharedString, Sign) {
    let name = if Circles::get(id, cx).is_some() { seen_by(Audience::Circle(id), cx) } else { "Group".into() };
    let sign = group_sign(id, cx);
    (format!("{}:{KEY}{id}", PEOPLE.id), name, sign)
}

/// The photo that stands for it, among the faces of people.
fn photo_of(id: Uuid, cx: &App) -> Option<Uuid> {
    match GroupPictures::of(id, cx)? {
        GroupPicture::Photo(photo) => Some(*photo),
        GroupPicture::Emoji(_) => None,
    }
}

pub fn thing(id: Uuid, cx: &mut App) -> Thing {
    let (key, name, sign) = known(id, cx);
    Thing::new(key, name, sign, (680., 820.), move |window, cx| cx.new(|cx| Group::new(id, false, window, cx)))
}

pub struct Group {
    id: Uuid,
    /// It stands beside the list of everybody.
    is_inner: bool,
    talk: Entity<GroupTalk>,
    files: Entity<Shown>,
    photos: Entity<Shown>,
    next: Entity<With>,
    wiki: Loaded<Vec<WikiCard>>,
    _changes: Vec<Subscription>,
}

impl Group {
    pub fn new(id: Uuid, is_inner: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, &["wiki"], |this: &mut Self| &mut this.wiki, |session| async move { session.wiki().await });
        let tab = (!is_inner).then(|| InTab::here(window, cx));
        let named = cx.observe_global_in::<Circles>(window, move |_, window, cx| {
            if let Some(tab) = &tab {
                let (key, name, sign) = known(id, cx);
                tab.shows(key, name, sign, window, cx);
            }
            cx.notify();
        });
        let of = Audience::Circle(id);
        let (files, photos, next) = (files_in(of, cx), photos_in(of, cx), next_in(of, cx));
        let _changes = vec![
            named,
            cx.observe_global::<GroupPictures>(|_, cx| cx.notify()),
            cx.observe_global::<HomePeople>(|_, cx| cx.notify()),
            cx.observe(&files, |_, _, cx| cx.notify()),
            cx.observe(&photos, |_, _, cx| cx.notify()),
            cx.observe(&next, |_, _, cx| cx.notify()),
        ];
        let talk = cx.new(|cx| GroupTalk::new(id, cx));
        Self { id, is_inner, talk, files, photos, next, wiki: Loaded::Loading, _changes }
    }

    /// What stands for it, its name, and what can be done.
    fn top(&self, group: &Circle, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (of, size) = (Audience::Circle(self.id), px(112.));
        let name = seen_by(of, cx);
        let edit = {
            let group = group.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| edit_group(group.clone(), window, cx)
        };
        let face = group_face(group, size, cx);
        let face = Changeable::around("picture", "Edit group", face, size, edit.clone()).icon(Icon::Edit);
        let face = if GroupPictures::of(self.id, cx).is_some() { face.round(GROUP) } else { face };
        let message = Button::new("message", "Message").primary().icon(Icon::Comment).on_click({
            let group = group.clone();
            move |_, _, cx| message_group(&group, cx)
        });
        let upload = Button::new("share-files", "Share files")
            .icon(Icon::Upload)
            .on_click(move |_, window, cx| ask_and_upload_for(of, window, cx));
        let event = {
            let name = name.to_string();
            let add = Button::new("add-event", "Add event").icon(Icon::Calendar);
            add.on_click(move |_, _, cx| new_event_for(of, name.clone(), cx))
        };
        let (options, run) = group_deeds(group, true);
        let more = Button::icon_only("more", Icon::More, format!("Options for {name}"));
        let more = menu("group-menu", more, Anchor::TopRight, options, run);
        let seen = who_can_see(of, "this group and what's shared with it", cx);
        let buttons = [message, upload, event].map(IntoElement::into_any_element);
        let buttons = buttons.into_iter().chain([more.into_any_element()]);
        headed(face, name, seen, buttons.collect(), window, cx)
    }

    /// Everyone at home who is in it.
    fn members(&self, group: &Circle, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let me = cx.global::<Account>().me.person.id;
        let people = HomePeople::with_account(cx).iter().filter(|(id, _)| group.people.contains(id));
        let chip = |index: usize| {
            div()
                .id(("member", index))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(high(36.))
                .pl(px(4.))
                .pr(px(14.))
                .rounded_full()
                .border_1()
                .border_color(c.control_border)
                .hover(|this| this.bg(c.subtle_hover))
                .text_body(&style)
        };
        let chips = people.enumerate().map(|(index, (id, name))| {
            let id = *id;
            let words = if id == me { "You".to_owned() } else { first_name(name).to_owned() };
            chip(index)
                .role(gpui_kit::Role::Button)
                .aria_label(name.clone())
                .on_click(move |_, _, cx| show(person::thing(id, cx), cx))
                .child(Avatar::new(name.clone()).of(id).size(LEAST_FACE))
                .child(words)
        });
        let chips: Vec<_> = chips.collect();
        let edited = group.clone();
        let add = chip(chips.len())
            .role(gpui_kit::Role::Button)
            .aria_label("Add or remove people")
            .on_click(move |_, window, cx| edit_group(edited.clone(), window, cx))
            .child(Icon::PersonAdd.size(px(18.)).text_color(c.accent_text).ml(px(6.)))
            .child("Add or remove people");
        let all = div().flex().flex_wrap().gap(px(8.)).children(chips).child(add);
        FormGroup::new().title("Members").child(form_block().child(all))
    }
}

/// Those who were in it with another account than the one they have now.
fn new_accounts(group: &Circle, cx: &App) -> Option<impl IntoElement + use<>> {
    let ask = |person: &Uuid| new_account(*person, first_name(HomePeople::name(*person, cx)?), cx);
    let all: Vec<_> = group.waiting.iter().filter_map(ask).collect();
    (!all.is_empty()).then(|| div().flex().flex_col().gap(px(8.)).children(all))
}

/// What is shared with this group and with others at the same time. It is not among what the group has.
fn with_others(id: Uuid, cx: &App) -> Option<impl IntoElement + use<>> {
    let all: Vec<&Circle> = Circles::all(cx).iter().filter(|circle| circle.groups.contains(&id)).collect();
    let rows = all.iter().map(|circle| {
        let of = Audience::Circle(circle.id);
        FormOption::new(ElementId::Uuid(circle.id), seen_by(of, cx))
            .icon(Icon::Named("folder"), cx)
            .text(seen_by_members(of, cx).unwrap_or_default())
            .children(faces(of, LEAST_FACE, cx.style().colors.card, cx))
            .on_click(move |_, _, cx| show_files(of, cx))
    });
    let rows: Vec<_> = rows.collect();
    (!rows.is_empty()).then(|| FormGroup::new().title("Shared with this group and others").children(rows))
}

/// Explains how something gets here, for a group that has none of it yet.
fn how_to(words: &'static str, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    FormGroup::new().child(form_block().text_body(&style).text_color(style.colors.text_secondary).child(words))
}

impl Render for Group {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let of = Audience::Circle(self.id);
        let part = |words: &'static str, aside: Option<AnyElement>, body: AnyElement| {
            let heading = div().flex().items_center().px(CARD_EDGE);
            let heading = heading.child(div().flex_1().text_strong(&style).child(words)).children(aside);
            div().flex().flex_col().gap(px(8.)).child(heading).child(body)
        };
        let group = Circles::get(self.id, cx).cloned();
        let body = match &group {
            None => Notice::new(Tone::Info, "You're not in this group any more, or it was deleted").into_any_element(),
            Some(group) => {
                let files = match self.files.read(cx).has_nothing() {
                    true => how_to(
                        "No files yet. Drop files here, or right-click any file, folder or album, select Share and \
                         choose this group.",
                        cx,
                    )
                    .into_any_element(),
                    false => Card::new().flush().child(self.files.clone()).into_any_element(),
                };
                let all =
                    Link::new("all-files", "Open in Files", move |_, _, cx| show_files(of, cx)).into_any_element();
                let photos = match self.photos.read(cx).has_nothing() {
                    true => {
                        how_to("No photos yet. Photos you share with the group are shown here.", cx).into_any_element()
                    }
                    false => self.photos.clone().into_any_element(),
                };
                let pages = wiki::of_group(of, self.wiki.ready(), cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(28.))
                    .child(self.top(group, window, cx))
                    .child(self.members(group, cx))
                    .child(smooth("new-accounts").in_gap(px(28.)).children(new_accounts(group, cx)))
                    .child(part("Chat", None, smooth("talk").child(self.talk.clone()).into_any_element()))
                    .child(part("Files", Some(all), smooth("files").child(files).into_any_element()))
                    .child(part("Photos", None, smooth("photos").child(photos).into_any_element()))
                    .child(smooth("others").in_gap(px(28.)).children(with_others(self.id, cx)))
                    .child(smooth("next").child(self.next.clone()))
                    .child(smooth("wiki").in_gap(px(28.)).children(pages))
                    .into_any_element()
            }
        };
        let name = known(self.id, cx).1;
        let toolbar = Toolbar::new("");
        let toolbar = match self.is_inner {
            true => toolbar.inner().places(name.clone()),
            false => toolbar,
        };
        let body = div().max_w(px(760.)).mx_auto().child(body);
        let body = div().id("group").size_full().scrolls().px(PAGE_EDGE).pt(px(8.)).pb(px(32.)).child(body);
        let page = div().id("group-page").relative().size_full().child(body);
        let page = if group.is_some() { drop_for(page, of, cx) } else { page };
        screen_about(photo_of(self.id, cx), &name, toolbar, page, cx)
    }
}

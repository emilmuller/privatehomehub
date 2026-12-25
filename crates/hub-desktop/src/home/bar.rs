//! The top of Home: when the photo is from, the field for everything, and what goes on.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, SharedString, Window, div, px};
use hub_app::{Account, all_doing};
use hub_client::protocol::front::{HomeKind, HomeSize};
use hub_files_ui::{PhotoOfTheDay, choose_picture};
use hub_ui::{
    ActiveStyle, AssistantIcon, Busy, Button, Icon, Kind, Picked, Profile, StyledText, Toolbar, high, menu, shortcut,
};

use super::{Home, NARROW, ground};
use crate::{
    desktop::Going,
    remember::Person,
    search, share,
    updates::{self, NewVersion},
};

/// How high what stands in it is.
const HIGH: f32 = 34.;

impl Home {
    pub(super) fn bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let width = window.viewport_size().width;
        // Where the photo is from, for whoever wonders. One on the page says so itself.
        let is_behind = |home: &Self, cx: &App| {
            let things = home.front.read(cx).things();
            things.iter().any(|placed| placed.thing.kind == HomeKind::Photo && placed.size == HomeSize::Background)
        };
        let has_room = width >= px(380.);
        let caption =
            (has_room && is_behind(self, cx)).then(|| PhotoOfTheDay::menu(&self.photo, width > px(480.), cx)).flatten();
        let has_field = width >= NARROW;
        let field = has_field.then(|| ask_field(width.as_f32(), cx));
        let search = (!has_field).then(|| {
            Button::icon_only("ask-anything", Icon::Search, "Search or ask anything")
                .on_click(|_, _, cx| search::open(cx))
        });
        let tools = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(2.))
            .h(high(HIGH))
            .px(px(2.))
            .rounded_full()
            .child(ground(high(HIGH) / 2., false, cx))
            .children(search)
            .children(doing(cx))
            .children(update(cx))
            .child(self.at_hand.clone())
            .child(self.sharing.clone())
            .children(self.bell(cx))
            .child(self.profile(cx));
        let bar = Toolbar::new("").bare();
        let bar = caption.into_iter().fold(bar, Toolbar::left);
        let bar = field.into_iter().fold(bar, Toolbar::middle);
        bar.right(tools)
    }

    /// The way to what needs somebody and is not on the page.
    fn bell(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let all = self.today.read(cx).notices();
        let things = self.front.read(cx).things();
        let is_shown = |id: &str| things.iter().any(|placed| placed.thing.id == id);
        let count = all.iter().filter(|notice| !is_shown(&notice.id)).count();
        if count == 0 && !self.has_notices {
            return None;
        }
        let toggle = cx.listener(|this, _, window, cx| this.show_notices(!this.has_notices, window, cx));
        let bell = Button::new("notices", count.to_string()).icon(Icon::Named("bell")).kind(Kind::Subtle).small();
        let words = SharedString::from(if count == 1 { "1 more item".into() } else { format!("{count} more items") });
        let bell = div().id("notices-hint").child(bell.on_click(toggle));
        Some(bell.tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx)))
    }

    /// Who is here, and everybody else who uses this computer.
    fn profile(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Account { session, me } = cx.global::<Account>().clone();
        let others: Vec<Person> =
            self.known.iter().filter(|person| !person.is(session.hub(), &me.username)).cloned().collect();
        let mut options = vec![Picked::from("Change picture").icon(Icon::Smile)];
        for (index, person) in others.iter().enumerate() {
            let elsewhere = person.hub.key != session.hub().key();
            let option = Picked::from(person.name.clone()).person(person.id);
            let option = if elsewhere { option.note(person.hub.name.clone()) } else { option };
            options.push(if index == 0 { option.divided() } else { option });
        }
        let somebody = Picked::from("Switch user").icon(Icon::PersonAdd);
        options.push(if others.is_empty() { somebody.divided() } else { somebody });
        options.push(Picked::from("Sign out").icon(Icon::SignOut).divided());
        let home = cx.entity().downgrade();
        let myself = me.person.clone();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let Some(index) = index.checked_sub(1) else { return choose_picture(myself.clone(), None, window, cx) };
            let home = home.clone();
            let go = move |going, cx: &mut App| drop(home.update(cx, |_, cx| cx.emit(going)));
            if let Some(person) = others.get(index) {
                go(Going::To(person.clone()), cx);
            } else if index > others.len() {
                go(Going::Out, cx);
            } else if others.is_empty() {
                share::ask(move |cx| go(Going::ToSomebody, cx), window, cx);
            } else {
                go(Going::ToSomebody, cx);
            }
        };
        menu("profile", Profile::new("me", me.person.name, me.person.id), Anchor::TopRight, options, pick)
    }
}

/// Looks like a field, and opens the search over everything, which also asks the AI.
fn ask_field(window: f32, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let radius = high(HIGH) / 2.;
    let (over, pressed) = (c.subtle_hover, c.subtle_pressed);
    div()
        .id("ask-anything")
        .role(gpui_kit::Role::Button)
        .aria_label("Search or ask anything")
        .relative()
        .flex()
        .items_center()
        .gap(px(10.))
        .w(px((window * 0.32).clamp(240., 440.)))
        .min_w_0()
        .h(high(HIGH))
        .px(px(14.))
        .rounded(radius)
        .on_click(|_, _, cx| search::open(cx))
        .child(ground(radius, false, cx))
        .child(
            div()
                .id("ask-light")
                .absolute()
                .inset_0()
                .rounded(radius)
                .hover(move |this| this.bg(over))
                .active(move |this| this.bg(pressed)),
        )
        .child(AssistantIcon::new("ask-light-itself", px(15.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_body(&style)
                .text_color(c.text_secondary)
                .child("Search or ask anything"),
        )
        .when(window >= 900., |this| {
            this.child(div().flex_none().text_caption(&style).text_color(c.text_tertiary).child(shortcut("Ctrl+K")))
        })
}

/// A new version of the app is here.
fn update(cx: &App) -> Option<impl IntoElement + use<>> {
    let NewVersion::Here { news, .. } = cx.global::<NewVersion>() else { return None };
    let hint = news.first().cloned().unwrap_or_else(|| "Your open windows will be restored".into());
    let button = Button::new("new-version", "Update the app").small().icon(Icon::Refresh).folds().hint(hint);
    Some(button.on_click(|_, _, cx| updates::use_it(cx)))
}

/// What goes on while people do other things. There is nothing most of the time.
fn doing(cx: &App) -> Option<impl IntoElement + use<>> {
    let all = all_doing(cx);
    let first = all.first()?;
    let shares: Vec<f32> = all.iter().filter_map(|doing| doing.share).collect();
    let share = (!shares.is_empty()).then(|| shares.iter().sum::<f32>() / shares.len() as f32);
    let ring = Busy::new("busy", format!("{}, {}", first.name, first.words), share);
    let options = all.iter().map(|doing| Picked::from(doing.name.clone()).note(doing.words.clone())).collect();
    Some(menu("doing", ring, Anchor::TopRight, options, move |index, _, cx| {
        let open = all[index].open.clone();
        open(cx);
    }))
}

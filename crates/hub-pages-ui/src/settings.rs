//! The settings, in a window of their own: what there is to set on the left, and the one that is open next to it.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, AnyView, App, Context, Entity, KeyBinding, SharedString, Task, Window, actions, div, px,
};
use hub_app::{Account, InTab, Part, Section, all_names, meant, show};
use hub_ui::{
    ActiveStyle, AppIcon, Avatar, Button, Field, Icon, ListKey, ListKeys, Reachable, Scrolls, StyledText,
    left_of_window, main_row, scroll_to_place, side_heading, turns, wide, window_menu_button,
};
use hub_views::called::{Fit, Typed};

use crate::{
    account::account_menu,
    device::{Leaves, device},
    pages::person,
    sections::{SETTINGS, settings_for},
};

actions!(settings, [FindSetting]);

pub const LIST: f32 = 228.;
/// How many settings are offered that somebody only may have meant.
const MEANT: usize = 5;

pub struct Settings {
    section: &'static Section,
    page: AnyView,
    keys: ListKeys,
    search: Entity<InputState>,
    /// What else somebody can mean who says it in other words than the settings do.
    meant: Vec<Line>,
    /// Until the hub has answered.
    asking: Option<Task<()>>,
    /// The one that somebody searched for and went to.
    part: Option<&'static str>,
    /// How to sign out, and what else there is to do about who is here.
    leaves: Leaves,
}

/// A row on the left: a page, or one setting on it that was searched for.
#[derive(Clone, Copy)]
struct Line {
    section: &'static Section,
    part: Option<&'static Part>,
}

impl PartialEq for Line {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Line {
    fn key(&self) -> (&'static str, Option<&'static str>) {
        (self.section.id, self.part.map(|part| part.name))
    }

    fn name(&self) -> &'static str {
        self.part.map_or(self.section.name, |part| part.name)
    }

    fn names(&self) -> Vec<String> {
        match self.part {
            Some(part) => all_names(part.name, part.also),
            None => all_names(self.section.name, &format!("{}, {}", self.section.also, self.section.about)),
        }
    }
}

/// The pages that are for this person.
fn mine(cx: &App) -> Vec<&'static Section> {
    let all = settings_for().iter().flat_map(|(_, all)| all.iter().copied());
    all.filter(|section| section.is_for_me(cx)).collect()
}

/// The pages and settings that somebody means, the best first. A page comes before what is on it if both fit as well.
fn found(sections: &[&'static Section], words: &str, is_in_charge: bool) -> Vec<(Fit, Line)> {
    let typed = Typed::new(words);
    let lines = sections.iter().flat_map(|section| {
        let page = typed.fits(section.name, section.also).or_else(|| typed.fits(section.name, section.about));
        let page = page.map(|fit| (fit, Line { section, part: None }));
        let parts = section.parts_for(is_in_charge);
        let parts =
            parts.filter_map(|part| Some((typed.fits(part.name, part.also)?, Line { section, part: Some(part) })));
        page.into_iter().chain(parts)
    });
    let mut lines: Vec<_> = lines.collect();
    lines.sort_by_key(|(fit, _)| *fit);
    lines
}

impl Settings {
    pub fn new(section: Option<&'static Section>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let section = section.or_else(|| mine(cx).first().copied()).expect("everybody has something to set");
        let keys = ListKeys::new("Settings", cx);
        keys.focus(window, cx);
        keys.reveal();
        let find = if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" };
        cx.bind_keys([KeyBinding::new(find, FindSetting, Some("Settings"))]);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.ask_what_is_meant(cx);
                cx.notify();
            }
        })
        .detach();
        Self {
            section,
            page: (section.open)(window, cx),
            keys,
            search,
            meant: Vec::new(),
            asking: None,
            part: None,
            leaves: (device().leaves)(),
        }
    }

    /// Asks the hub, unless something is called like that.
    fn ask_what_is_meant(&mut self, cx: &mut Context<Self>) {
        (self.meant, self.asking) = (Vec::new(), None);
        let words = self.search.read(cx).value().to_string();
        let (mine, is_in_charge) = (mine(cx), cx.global::<Account>().me.role.is_in_charge());
        let known = found(&mine, &words, is_in_charge);
        if known.first().is_some_and(|(fit, _)| *fit <= Fit::Means) {
            return;
        }
        let lines = mine.into_iter().flat_map(|section| {
            let parts = section.parts_for(is_in_charge).map(move |part| Line { section, part: Some(part) });
            std::iter::once(Line { section, part: None }).chain(parts)
        });
        let lines: Vec<Line> = lines.filter(|line| known.iter().all(|(_, known)| known != line)).collect();
        let meant = meant(&words, lines.iter().map(Line::names).collect(), cx);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let meant = meant.await;
            let _ = this.update(cx, |this, cx| {
                this.asking = None;
                this.meant = meant.iter().take(MEANT).filter_map(|(index, _)| lines.get(*index).copied()).collect();
                cx.notify();
            });
        }));
    }

    /// Opens a page from somewhere else in the app.
    pub fn open(&mut self, section: &'static Section, window: &mut Window, cx: &mut Context<Self>) {
        // The list on the left shows where it is, and not what somebody looked for before.
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.part = None;
        self.show(section, window, cx);
    }

    fn show(&mut self, section: &'static Section, window: &mut Window, cx: &mut Context<Self>) {
        if section.id != self.section.id {
            (self.section, self.page) = (section, (section.open)(window, cx));
            self.keys.reveal();
            InTab::here(window, cx).shows(format!("{SETTINGS}:{}", section.id), "Settings", Icon::Settings, window, cx);
            cx.notify();
        }
    }

    fn go(&mut self, line: Line, window: &mut Window, cx: &mut Context<Self>) {
        self.show(line.section, window, cx);
        self.part = line.part.map(|part| part.name);
        if let Some(part) = line.part {
            scroll_to_place(part.title, cx);
            if let Some(enter) = part.enter {
                window.defer(cx, enter);
            }
        }
        cx.notify();
    }

    fn here(&self) -> (&'static str, Option<&'static str>) {
        (self.section.id, self.part)
    }

    fn line(&self, line: Line, cx: &mut Context<Self>) -> AnyElement {
        let is_here = line.key() == self.here();
        main_row(is_here, cx, |cx| self.draw_line(line, is_here, cx))
    }

    fn draw_line(&self, line: Line, is_here: bool, cx: &mut Context<Self>) -> AnyElement {
        let go = cx.listener(move |this, _, window, cx| this.go(line, window, cx));
        let Some(part) = line.part else {
            let icon = AppIcon::new(line.section.icon, wide(20.));
            let row = self.keys.item_with(line.section.id, icon, line.section.name, None, is_here, cx);
            return row.on_click(go).into_any_element();
        };
        let style = cx.style();
        let row = div()
            .id(SharedString::from(format!("{} {}", line.section.id, part.name)))
            .aria_label(part.name)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(9.))
            .py(px(5.))
            .px(px(10.))
            .child(AppIcon::new(part.icon, wide(20.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(part.name))
                    .child(div().text_caption(&style).truncate().child(line.section.name)),
            );
        self.keys.row(row, is_here, cx).on_click(go).into_any_element()
    }

    /// Whose settings these are. Leads to their name, picture and contact details.
    fn account(&self, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let me = &cx.global::<Account>().me.person;
        let id = me.id;
        let more = Button::icon_only("account-more", Icon::More, "Switch user or sign out").small();
        let profile = div()
            .id("account")
            .role(gpui_kit::Role::Button)
            .aria_label("Your profile")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(10.))
            .p(px(8.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .active(|this| this.bg(style.colors.subtle_pressed))
            .reachable(cx)
            .on_click(|_, _, cx| open_profile(cx))
            .child(Avatar::new(me.name.clone()).of(id).size(px(38.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).truncate().child(me.name.clone()))
                    .child(div().text_caption(&style).truncate().child("Your profile")),
            );
        let more = account_menu(&self.leaves, more, Anchor::TopRight, |_, _| {}, cx);
        div().flex().flex_none().items_center().gap(px(2.)).mt(px(4.)).child(profile).child(more)
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let mine = mine(cx);
        let words = self.search.read(cx).value().trim().to_owned();
        let lines: Vec<Line> = match words.is_empty() {
            true => mine.iter().map(|section| Line { section, part: None }).collect(),
            false => {
                let known = found(&mine, &words, cx.global::<Account>().me.role.is_in_charge());
                known.into_iter().map(|(_, line)| line).chain(self.meant.iter().copied()).collect()
            }
        };
        let on_key = || {
            let on_key = cx.listener(|this, key: &ListKey<Line>, window, cx| match key {
                ListKey::Select(line) => this.go(*line, window, cx),
                // On to what there is to set.
                ListKey::Open(_) => window.focus_next(cx),
                _ => {}
            });
            move |key: ListKey<Line>, window: &mut Window, cx: &mut App| on_key(&key, window, cx)
        };
        let rows: Vec<(Line, SharedString)> = lines.iter().map(|line| (*line, line.name().into())).collect();
        let here = lines.iter().find(|line| line.key() == self.here()).copied();
        let search = self.search.downgrade();
        let clear = move |window: &mut Window, cx: &mut App| {
            let _ = search.update(cx, |search, cx| search.set_value("", window, cx));
        };
        let field = Field::new(&self.search, "Search settings").bare().icon(Icon::Search);
        let field = self.keys.field_over(div(), rows.clone(), on_key(), clear).child(field);
        let on_key = on_key();
        let content: Vec<AnyElement> = if !words.is_empty() {
            let nothing = (lines.is_empty() && self.asking.is_none())
                .then(|| div().px(px(10.)).py(px(8.)).text_caption(&style).child("No results").into_any_element());
            lines.into_iter().map(|line| self.line(line, cx)).chain(nothing).collect()
        } else {
            let groups = settings_for().iter().filter_map(|(name, all)| {
                let known: Vec<_> = all.iter().copied().filter(|section| section.is_for_me(cx)).collect();
                let lines: Vec<_> =
                    known.into_iter().map(|section| self.line(Line { section, part: None }, cx)).collect();
                let heading = (!lines.is_empty()).then(|| side_heading(*name, cx))?;
                Some(div().flex().flex_col().gap(px(1.)).child(heading).children(lines).into_any_element())
            });
            let groups: Vec<_> = groups.collect();
            std::iter::once(self.account(cx).into_any_element()).chain(groups).collect()
        };
        let menu = window_menu_button(window, cx);
        div()
            .key_context("Settings")
            .on_action(cx.listener(|this, _: &FindSetting, window, cx| {
                this.search.update(cx, |search, cx| search.focus(window, cx));
            }))
            .flex()
            .size_full()
            .child(
                div().flex_none().w(wide(LIST)).h_full().child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .relative()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(6.))
                                .h(style.metrics.title_bar_height)
                                .pl(left_of_window(cx).max(px(17.)) - px(4.))
                                .child(hub_ui::drag_area())
                                .children(menu)
                                // Windows has the name of a program there, and a Mac has the buttons of the window.
                                .when(left_of_window(cx) <= px(0.), |this| {
                                    this.child(div().text_strong(&style).child("Settings"))
                                }),
                        )
                        .child(div().flex_none().px(px(8.)).pb(px(6.)).child(field))
                        .child(
                            self.keys
                                .over(div(), rows, here.as_ref(), on_key, cx)
                                .id("settings-list")
                                .track_scroll(self.keys.scroll())
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .scrolls()
                                .px(px(8.))
                                .pb(px(12.))
                                .children(content),
                        ),
                ),
            )
            .child(div().flex_1().min_w_0().h_full().child(self.section.signed(turns(
                "setting",
                self.page.clone(),
                window,
                cx,
            ))))
    }
}

/// Shows the own name, picture and contact details, where they can be changed.
pub fn open_profile(cx: &mut App) {
    let id = cx.global::<Account>().me.person.id;
    show(person::thing(id, cx), cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_found_by_its_name() {
        let all: Vec<_> = settings_for().iter().flat_map(|(_, all)| all.iter().copied()).collect();
        let names = |words: &str| found(&all, words, true).iter().map(|(_, line)| line.name()).collect::<Vec<_>>();
        assert!(names("dark").contains(&"Dark mode"));
        assert!(names("text SIZE").contains(&"Text size"));
        assert_eq!(names("appearance")[0], "Appearance", "the page comes before what is on it");
        assert!(names("no such thing").is_empty());
        assert_eq!(names("font size")[0], "Text size", "people do not know what the app calls it");
        assert_eq!(names("i lost my phone")[0], "Your devices");
    }
}

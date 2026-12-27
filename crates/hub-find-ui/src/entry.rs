//! Shows what the hub knows about something that has no page of its own in the app, such as a row of a table that the
//! assistant made.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{AccessChip, Account, Go, Loaded, Reference, go_to_screen, online, window_used_last};
use hub_client::protocol::search::{Entry, EntryPart, Find, Found, Named};
use hub_elements_ui::{Screens, go_to_screen_at};
use hub_fields_ui::Details;
use hub_ui::{
    ActiveStyle, Button, Icon, Reachable, Region, StyledText, close_dialog, dialog_buttons, dialog_content,
    open_one_beside, region,
};
use hub_views::{
    kinds::{kind_in_words, places_in_words},
    search::when,
};
use jiff::{
    ZonedDateTime,
    civil::{Date, DateTime},
};
use serde_json::{Map, json};
use uuid::Uuid;

/// Values up to this long stand beside their name, and longer ones below it.
const SHORT: usize = 60;
/// The pages of the wiki that are shown.
const MOST_PAGES: u32 = 6;

/// Opens it beside the window that is in front.
pub fn show_entry(thing: Reference) -> Go {
    Rc::new(move |window, cx| {
        let (key, thing) = (format!("entry:{}:{}", thing.source, thing.id), thing.clone());
        let title = kind_in_words(&thing.kind);
        let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| Shown::new(thing, cx));
        open_one_beside(key, title, px(520.), make, window, cx);
    })
}

/// Opens a list or a task on the page with everything like it, such as To-do. If there is none, it shows what the hub
/// knows about it. Nothing for other things.
pub fn show_on_page(thing: &Reference) -> Option<Go> {
    let looks_for = match (&*thing.source, &*thing.kind) {
        ("home", "list") => "list",
        ("home", "to_dos") => "task",
        _ => return None,
    };
    let thing = thing.clone();
    Some(Rc::new(move |_, cx| {
        let thing = thing.clone();
        let (session, id) = (Account::session(cx), thing.id);
        let screen = online(cx, async move { session.screen_showing(id).await });
        // The window that asked, such as the search, may have closed by then.
        cx.spawn(async move |cx| {
            let screen = screen.await.ok().flatten();
            let state = Map::from_iter([(looks_for.to_owned(), json!(id))]);
            cx.update(|cx| match (screen, window_used_last(cx)) {
                (Some(screen), _) => go_to_screen_at(screen, state, cx),
                (None, Some(window)) => _ = window.update(cx, |_, window, cx| show_entry(thing)(window, cx)),
                (None, None) => {}
            });
        })
        .detach();
    }))
}

struct Shown {
    entry: Loaded<Entry>,
    /// The page that shows it with everything like it, if there is one.
    screen: Option<Uuid>,
    screens: Entity<Screens>,
    /// What somebody can change right here, for anything that the databases of the home have a row for.
    details: Option<Entity<Details>>,
    /// Pages of the wiki that rest on it.
    pages: Vec<Found>,
}

impl Shown {
    fn new(Reference { source, id, .. }: Reference, cx: &mut Context<Self>) -> Self {
        let details = (source == "home").then(|| cx.new(|cx| Details::new(id, "", cx)));
        if let Some(details) = &details {
            cx.observe(details, |_, _, cx| cx.notify()).detach();
        }
        // It can be in any table, so any change may be one of it.
        Loaded::follow_closely(
            cx,
            &[],
            |this: &mut Self| &mut this.entry,
            move |session| {
                let source = source.clone();
                async move { session.entry(&source, id).await }
            },
            |_| true,
        );
        let session = Account::session(cx);
        let screen = online(cx, async move { session.screen_showing(id).await });
        let session = Account::session(cx);
        let find = Find { kinds: vec!["wiki".into()], with: vec![id], most: MOST_PAGES, ..Find::default() };
        let pages = online(cx, async move { session.find(&find).await });
        cx.spawn(async move |this, cx| {
            // Without an answer, there is simply no button and no page.
            let (screen, pages) = (screen.await.ok().flatten(), pages.await.unwrap_or_default());
            let _ = this.update(cx, |this, cx| {
                (this.screen, this.pages) = (screen, pages.finds);
                cx.notify();
            });
        })
        .detach();
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        Self { entry: Loaded::Loading, screen: None, screens, details, pages: Vec::new() }
    }

    fn head(Entry { about, parts }: &Entry, cx: &App) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let icon = Reference::from(about).icon();
        // What it has to do with others is below.
        let is_new = |one: &&str| !parts.iter().any(|part| part.text == *one);
        let within = places_in_words(&about.kind, &about.within).filter(is_new);
        let place = within
            .map(str::to_owned)
            .chain(when(about, &ZonedDateTime::now(), region()))
            .collect::<Vec<_>>()
            .join(" · ");
        let seen =
            AccessChip::new("entry-access", Named { source: about.source.clone(), id: about.id }, about.audience);
        div()
            .flex()
            .gap(px(14.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(40.))
                    .rounded(px(10.))
                    .bg(c.selected)
                    .child(icon.size(px(20.)).text_color(c.accent_text)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_subtitle(&style).child(about.title.clone()))
                    .when(!place.is_empty(), |this| this.child(div().text_caption(&style).child(place)))
                    .child(div().flex().pt(px(3.)).child(seen)),
            )
            .into_any_element()
    }

    fn part(EntryPart { name, text }: &EntryPart, is_first: bool, cx: &App) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let text = SharedString::from(for_people(text, region()));
        let name = name.as_deref().map(|name| SharedString::from(kind_in_words(name)));
        let line = div().py(px(9.)).when(!is_first, |this| this.border_t_1().border_color(c.divider));
        let is_short = text.chars().count() <= SHORT && !text.contains('\n');
        match name {
            Some(name) if is_short => line
                .flex()
                .gap(px(16.))
                .child(div().flex_none().w(px(150.)).text_body(&style).text_color(c.text_secondary).child(name))
                .child(div().flex_1().min_w_0().text_body(&style).child(text)),
            Some(name) => line
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_body(&style).text_color(c.text_secondary).child(name))
                .child(div().text_reading(&style).child(text)),
            None => line.child(div().text_reading(&style).child(text)),
        }
        .into_any_element()
    }

    /// The pages of the wiki that name it as a source.
    fn pages(&self, cx: &App) -> Option<AnyElement> {
        if self.pages.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let pages = self.pages.iter().enumerate().map(|(at, page)| {
            let way = Reference::from(page).way(cx);
            div()
                .id(("page", at))
                .flex()
                .items_center()
                .gap(px(7.))
                .h(px(30.))
                .px(px(11.))
                .rounded(px(9.))
                .bg(c.subtle_hover)
                .hover(|this| this.bg(c.subtle_pressed))
                .cursor_pointer()
                .text_body(&style)
                .child(Icon::Book.size(px(14.)).text_color(c.accent_text))
                .child(page.title.clone())
                .as_button(page.title.clone(), cx)
                .on_click(move |_, window, cx| {
                    if let Some(way) = &way {
                        way(window, cx);
                    }
                })
        });
        let pages: Vec<_> = pages.collect();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(div().text_label(&style).child("Used in the wiki"))
                .child(div().flex().flex_wrap().gap(px(8.)).children(pages))
                .into_any_element(),
        )
    }
}

impl Render for Shown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = self.screen.and_then(|id| self.screens.read(cx).get(id));
        let open = screen.map(|screen| {
            let id = screen.id;
            Button::new("open-page", format!("Open {}", screen.name)).on_click(move |_, window, cx| {
                close_dialog(window, cx);
                go_to_screen(id, cx);
            })
        });
        if let (Some(details), Some(entry)) = (&self.details, self.entry.ready()) {
            let title = entry.about.title.clone();
            details.update(cx, |details, _| details.tell(title, &[]));
        }
        let entry = self.entry.show(cx, |entry| {
            // What is a field stands there only once.
            let is_field = |part: &EntryPart| {
                let title = part.name.as_deref().map(kind_in_words);
                title.is_some_and(|title| self.details.as_ref().is_some_and(|details| details.read(cx).has(&title)))
            };
            let parts = entry.parts.iter().filter(|part| !is_field(part)).enumerate();
            let parts: Vec<AnyElement> = parts.map(|(at, part)| Self::part(part, at == 0, cx)).collect();
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(Self::head(entry, cx))
                .when(!parts.is_empty(), |this| this.child(div().flex().flex_col().children(parts)))
                .children(self.details.clone())
                .children(self.pages(cx))
                .into_any_element()
        });
        let close = Button::new("close-entry", "Close").on_click(|_, window, cx| close_dialog(window, cx));
        div().flex().flex_col().gap(px(16.)).child(dialog_content(entry, window, cx)).child(dialog_buttons(
            close,
            div(),
            open.map(IntoElement::into_any_element),
            cx,
        ))
    }
}

/// The database writes days and times the way computers read them.
fn for_people(value: &str, region: &Region) -> String {
    if let Ok(day) = Date::strptime("%Y-%m-%d", value) {
        return day.strftime("%-d %B %Y").to_string();
    }
    match DateTime::strptime("%Y-%m-%d %H:%M", value) {
        Ok(time) => region.exactly(time),
        Err(_) if matches!(value, "yes" | "no") => kind_in_words(value),
        Err(_) => value.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_written_for_people() {
        for (value, words) in [
            ("2026-12-25", "25 December 2026"),
            ("2026-12-25 18:30", "25 December 2026, 18:30"),
            ("yes", "Yes"),
            ("12", "12"),
            ("2026-12-25 and later", "2026-12-25 and later"),
        ] {
            assert_eq!(for_people(value, &Region::from_locale("nb-NO")), words);
        }
    }
}

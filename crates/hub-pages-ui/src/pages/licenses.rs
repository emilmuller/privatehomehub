//! Whose work the app and the hub are made of. The licenses ask for it to be here, and it is only fair.

use std::ops::Range;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, Pixels, ScrollHandle, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use hub_licenses::{Licenses, Work, licenses};
use hub_ui::{
    ActiveStyle, Asked, Field, Icon, Link, ListKey, ListKeys, Scrolls, StyledText, high, main_row, open_one_beside,
    wide, with_bar,
};

/// The lines of most licenses are up to 80 letters long and fit beside the list.
const WIDTH: Pixels = px(960.);
const HIGH: Pixels = px(520.);
const LIST: f32 = 280.;
const ROW: f32 = 48.;

struct OpenSource {
    all: &'static Licenses,
    search: Entity<InputState>,
    /// Those that fit the search.
    shown: Vec<&'static Work>,
    /// Which of them is selected.
    at: usize,
    keys: ListKeys,
    scroll: UniformListScrollHandle,
    /// How far down the text of the selected one is.
    reading: ScrollHandle,
}

pub fn show_licenses(window: &mut Window, cx: &mut App) {
    let make = |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| OpenSource::new(window, cx));
        let focus = view.read(cx).search.focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_one_beside("licenses", "Open source licenses", WIDTH, make, window, cx);
}

impl OpenSource {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let all = licenses();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.look(cx);
            }
        })
        .detach();
        let scroll = UniformListScrollHandle::new();
        let keys = ListKeys::long("Licenses", &scroll, cx);
        Self { all, search, shown: all.works.iter().collect(), at: 0, keys, scroll, reading: ScrollHandle::new() }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_lowercase();
        let fits = |work: &&Work| {
            let said = [Some(&work.name), Some(&work.license), work.by.as_ref()];
            said.into_iter().flatten().any(|said| said.to_lowercase().contains(&words))
        };
        self.shown = self.all.works.iter().filter(fits).collect();
        self.select(0, cx);
    }

    fn select(&mut self, at: usize, cx: &mut Context<Self>) {
        self.at = at;
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        self.reading.set_offset(Default::default());
        cx.notify();
    }

    fn row(&self, at: usize, work: &Work, is_selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        // Two programs can need two versions of the same work.
        let caption = match &work.version {
            Some(version) => format!("{version} · {}", work.license),
            None => work.license.clone(),
        };
        let select = cx.listener(move |this, _, window, cx| {
            this.keys.focus(window, cx);
            this.select(at, cx);
        });
        let row = div()
            .id(at)
            .aria_label(work.title())
            .flex()
            .flex_col()
            .justify_center()
            .w_full()
            .h(high(ROW))
            .px(px(10.))
            .on_click(select)
            .child(div().text_strong(&style).truncate().child(work.name.clone()))
            .child(div().text_caption(&style).truncate().child(caption));
        div().w_full().child(self.keys.row(row, is_selected, cx)).into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        if self.shown.is_empty() {
            return div().px(px(10.)).pt(px(8.)).text_note(&style).child("No matches").into_any_element();
        }
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>| {
            let rows = range.filter_map(|at| Some((at, *this.shown.get(at)?)));
            let rows = rows.map(|(at, work)| {
                let is_selected = at == this.at;
                main_row(is_selected, cx, |cx| this.row(at, work, is_selected, cx))
            });
            rows.collect::<Vec<_>>()
        });
        let list = uniform_list("works", self.shown.len(), rows).track_scroll(&self.scroll);
        with_bar(list.size_full(), &self.scroll).into_any_element()
    }

    /// Everything about the selected one.
    fn about(&self, work: &'static Work, cx: &App) -> AnyElement {
        let style = cx.style();
        let details = [Some(&work.license), work.by.as_ref()].into_iter().flatten();
        let details = details.map(|words| div().text_note(&style).child(words.clone()));
        let source = work.source.as_ref().map(|source| {
            let open = move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| cx.open_url(source);
            div().flex().child(Link::new("source", source.trim_start_matches("https://").to_owned(), open))
        });
        let texts = self.all.of(work).map(|text| {
            div()
                .pt(px(16.))
                .border_t_1()
                .border_color(style.colors.divider)
                .text_body(&style)
                .child(SharedString::from(text))
        });
        div()
            .id("about")
            .size_full()
            .px(px(16.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_subtitle(&style).child(work.title()))
                    .children(details)
                    .children(source),
            )
            .children(texts)
            .scrolls()
            .track_scroll(&self.reading)
            .into_any_element()
    }
}

impl Render for OpenSource {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let on_key = move |key: ListKey<usize>, _: &mut Window, cx: &mut App| {
            if let ListKey::Select(at) = key {
                let _ = this.update(cx, |this, cx| this.select(at, cx));
            }
        };
        let clear = cx.listener(|this, (): &(), window, cx| {
            this.search.update(cx, |search, cx| search.set_value("", window, cx));
        });
        let clear = move |window: &mut Window, cx: &mut App| clear(&(), window, cx);
        let rows: Vec<(usize, SharedString)> =
            self.shown.iter().enumerate().map(|(at, work)| (at, work.name.as_str().into())).collect();
        let search = Field::new(&self.search, "Search open source licenses").bare().icon(Icon::Search);
        let search = self.keys.field_over(div().child(search), rows.clone(), on_key.clone(), clear);
        let list = div()
            .flex_none()
            .w(wide(LIST))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(search)
            .child(div().flex_1().min_h_0().child(self.list(cx)));
        let about = self.shown.get(self.at).map(|work| self.about(work, cx));
        div()
            .flex()
            .h(HIGH)
            .gap(px(8.))
            .child(self.keys.over(list, rows, Some(&self.at), on_key, cx))
            .child(div().flex_1().min_w_0().h_full().children(about))
    }
}

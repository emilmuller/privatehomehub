//! Who searches the web when the models can't do it themselves.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Subscription, Window, div, px};
use hub_client::protocol::ai::{AiSettings, SearchEngine, WebSearch};
use hub_ui::{ActiveStyle, Button, Card, Choice, Field, Icon, Link, Picked, motion::Rise, row, smooth};

use super::{Setup, heading};

const ENGINES: [(SearchEngine, &str, &str); 3] = [
    (SearchEngine::Parallel, "Parallel", "Free, no account needed"),
    (SearchEngine::Brave, "Brave Search", "Needs an API key"),
    (SearchEngine::Searxng, "SearXNG", "Runs on your own computer"),
];

const BRAVE_KEYS: &str = "https://api-dashboard.search.brave.com/app/keys";

/// A service that needs a key or an address before it can be used.
pub(super) struct Choosing {
    engine: SearchEngine,
    /// The key of Brave Search, or the address of SearXNG.
    field: Entity<InputState>,
    _typed: Subscription,
}

impl Choosing {
    fn chosen(&self, cx: &App) -> Option<WebSearch> {
        let typed = Some(self.field.read(cx).value().trim().to_owned()).filter(|typed| !typed.is_empty())?;
        let search = WebSearch { engine: self.engine, ..WebSearch::default() };
        Some(match self.engine {
            SearchEngine::Searxng => WebSearch { address: Some(typed), ..search },
            _ => WebSearch { key: Some(typed), has_key: true, ..search },
        })
    }
}

impl Setup {
    pub(super) fn web(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let engine = self.choosing.as_ref().map_or(settings.web_search.engine, |choosing| choosing.engine);
        let selected = ENGINES.iter().position(|(one, ..)| *one == engine);
        let this = cx.weak_entity();
        let options = ENGINES.map(|(_, name, note)| Picked::from(name).note(note));
        let choice =
            Choice::new("web-search", options.into(), selected).width(px(270.)).on_pick(move |index, window, cx| {
                let _ = this.update(cx, |this, cx| this.choose_search(ENGINES[index].0, window, cx));
            });
        let search = &settings.web_search;
        let after = "Parallel is used if it isn't available.";
        let about = match (&self.choosing, search.engine, &search.address) {
            (Some(_), ..) => "Not saved yet".into(),
            (None, SearchEngine::Searxng, Some(address)) => format!("{address}. {after}"),
            (None, SearchEngine::Parallel, _) => "Free, no account needed".into(),
            _ => format!("Uses your API key. {after}"),
        };
        let icon = Icon::Search.size(px(20.)).text_color(cx.style().colors.accent_text);
        let line = row(icon, "Search service", about, vec![choice.into_any_element()], true, cx);
        let form = self.choosing.as_ref().map(|choosing| self.search_form(choosing, cx));
        let words = "Claude and OpenAI search the web themselves. This service is used when they can't.";
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(heading("Web search", words, cx))
            .child(Card::new().flush().child(line).child(smooth("web-search-form").children(form)))
    }

    fn choose_search(&mut self, engine: SearchEngine, window: &mut Window, cx: &mut Context<Self>) {
        self.choosing = None;
        if engine == SearchEngine::Parallel {
            return self.change(|settings| settings.web_search = WebSearch::default(), cx);
        }
        let known = self.settings.ready().and_then(|settings| settings.web_search.address.clone()).unwrap_or_default();
        let field = cx.new(|cx| match engine {
            SearchEngine::Searxng => {
                InputState::new(window, cx).placeholder("http://192.168.1.20:8080").default_value(known)
            }
            _ => InputState::new(window, cx).masked(true).placeholder("Paste your key"),
        });
        let typed = cx.subscribe(&field, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => this.use_search(cx),
            _ => cx.notify(),
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        self.choosing = Some(Choosing { engine, field, _typed: typed });
        cx.notify();
    }

    fn use_search(&mut self, cx: &mut Context<Self>) {
        if let Some(chosen) = self.choosing.as_ref().filter(|_| !self.is_saving).and_then(|one| one.chosen(cx)) {
            self.change(|settings| settings.web_search = chosen, cx);
        }
    }

    fn search_form(&self, choosing: &Choosing, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_at_home = choosing.engine == SearchEngine::Searxng;
        let field = match is_at_home {
            true => Field::new(&choosing.field, "Base URL").hint("JSON has to be turned on in its settings.yml."),
            false => Field::new(&choosing.field, "API key").password(),
        };
        let keys = (!is_at_home).then(|| Link::new("search-keys", "Get a key", |_, _, cx| cx.open_url(BRAVE_KEYS)));
        let cancel = cx.listener(|this, _, _, cx| {
            this.choosing = None;
            cx.notify();
        });
        let save = Button::new("use-search", "Save").primary().busy(self.is_saving);
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(field)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(keys)
                    .child(div().flex_1())
                    .child(Button::new("cancel-search", "Cancel").disabled(self.is_saving).on_click(cancel))
                    .child(
                        save.disabled(choosing.chosen(cx).is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.use_search(cx))),
                    ),
            )
            .px(px(16.))
            .pb(px(16.))
            .rise("search-form", 0)
    }
}

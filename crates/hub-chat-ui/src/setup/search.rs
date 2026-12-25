//! The models of the search: which one knows what texts mean, and which one puts the results in order. Only
//! administrators choose them, and nobody has to.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Pixels, SharedString, Subscription, Window, div, px};
use hub_app::{Account, Loaded, Part, Section, failure, online, words::count};
use hub_client::protocol::search::{EmbeddingModel, ModelServer, SearchModels, SearchStage, SearchStatus};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Field, Icon, Notice, Picked, StyledText, Tone, motion::Rise, page,
    progress_ring, smooth,
};

use crate::offers::{is_for_meaning, is_reranker};

/// In the window with the settings.
pub const SEARCH: Section =
    Section::new("search-models", "Search", Icon::Search, |window, cx| cx.new(|cx| Search::new(window, cx)).into())
        .for_administrators()
        .setting()
        .parts(&[Part::of("Embedding model", Icon::Search), Part::of("Reranker", Icon::Search)]);

/// How often to look how far it is, while it is on its way and otherwise.
const SOON: Duration = Duration::from_secs(2);
const LATER: Duration = Duration::from_secs(20);

/// In the order of the menus.
const EMBEDDINGS: [(&str, &str); 4] = [
    ("Small", "Runs on your hub. 234 MB."),
    ("Large", "Runs on your hub and finds more. 586 MB, needs 1 GB of memory."),
    ("Local server", "Ollama, LM Studio, llama.cpp or vLLM"),
    ("Off", "Finds words only"),
];
const RERANKERS: [(&str, &str); 2] =
    [("Off", "Recommended without a graphics card"), ("Local server", "llama.cpp or vLLM")];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    Embedding,
    Reranking,
}

/// A server that somebody is setting up.
struct Connecting {
    job: Job,
    address: Entity<InputState>,
    key: Entity<InputState>,
    /// The one in use, whose key stays if the address does.
    known: Option<ModelServer>,
    is_busy: bool,
    problem: Option<SharedString>,
    /// What it offers, once it has answered.
    models: Vec<String>,
    chosen: usize,
    _typed: Vec<Subscription>,
}

impl Connecting {
    fn server(&self, cx: &App) -> Option<ModelServer> {
        let typed = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let address = Some(typed(&self.address)).filter(|address| !address.is_empty())?;
        let key = Some(typed(&self.key)).filter(|key| !key.is_empty());
        let has_key = self.known.as_ref().is_some_and(|known| known.has_key && known.address == address);
        Some(ModelServer { address, model: self.models.get(self.chosen).cloned().unwrap_or_default(), key, has_key })
    }
}

pub struct Search {
    status: Loaded<SearchStatus>,
    /// Where a program at home that runs models was found.
    at_home: Option<String>,
    connecting: Option<Connecting>,
    is_saving: bool,
    problem: Option<SharedString>,
}

impl Search {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = Account::session(cx).clone();
        let found = online(cx, async move { session.ai().at_home().await });
        cx.spawn(async move |this, cx| {
            if let Ok(found) = found.await {
                let _ = this.update(cx, |this, _| this.at_home = found.into_iter().find_map(|found| found.address));
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(answer) = this.update(cx, |_, cx| {
                    let session = Account::session(cx).clone();
                    online(cx, async move { session.search_models().await })
                }) else {
                    return;
                };
                let answer = answer.await;
                let Ok(pause) = this.update(cx, |this, cx| {
                    match answer {
                        Ok(status) => this.status = Loaded::Ready(status),
                        Err(error) if this.status.ready().is_none() => {
                            this.status = Loaded::Failed(failure(&error, cx));
                        }
                        // It was here a moment ago, so it probably comes back.
                        Err(_) => {}
                    }
                    cx.notify();
                    match this.status.ready().map(|status| status.stage) {
                        Some(SearchStage::Off | SearchStage::Ready) => LATER,
                        _ => SOON,
                    }
                }) else {
                    return;
                };
                cx.background_executor().timer(pause).await;
            }
        })
        .detach();
        Self { status: Loaded::Loading, at_home: None, connecting: None, is_saving: false, problem: None }
    }

    fn save(&mut self, change: impl FnOnce(&mut SearchModels), cx: &mut Context<Self>) {
        let Some(mut models) = self.status.ready().map(|status| status.models.clone()) else { return };
        change(&mut models);
        (self.is_saving, self.problem) = (true, None);
        let session = Account::session(cx).clone();
        let answer = online(cx, async move { session.change_search_models(&models).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_saving = false;
                match answer {
                    Ok(status) => {
                        this.status = Loaded::Ready(status);
                        this.connecting = None;
                    }
                    Err(error) => {
                        let problem = Some(failure(&error, cx));
                        match &mut this.connecting {
                            Some(connecting) => connecting.problem = problem,
                            None => this.problem = problem,
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn begin(&mut self, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        let models = self.status.ready().map(|status| status.models.clone()).unwrap_or_default();
        let known = match (job, models.embedding) {
            (Job::Embedding, EmbeddingModel::Server(server)) => Some(server),
            (Job::Embedding, _) => None,
            (Job::Reranking, _) => models.reranker,
        };
        let address = known.as_ref().map(|known| known.address.clone()).or(self.at_home.clone()).unwrap_or_default();
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://192.168.1.20:11434/v1").default_value(address));
        let key = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Paste your key"));
        let typed = [&address, &key].map(|field| {
            cx.subscribe(field, |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.connect(cx),
                InputEvent::Change => {
                    if let Some(connecting) = &mut this.connecting {
                        connecting.problem = None;
                        connecting.models.clear();
                    }
                    cx.notify();
                }
                _ => {}
            })
        });
        address.update(cx, |address, cx| address.focus(window, cx));
        self.problem = None;
        self.connecting = Some(Connecting {
            job,
            address,
            key,
            known,
            is_busy: false,
            problem: None,
            models: Vec::new(),
            chosen: 0,
            _typed: typed.into(),
        });
        cx.notify();
    }

    /// Asks the server for its models.
    fn connect(&mut self, cx: &mut Context<Self>) {
        let Some(connecting) = self.connecting.as_ref().filter(|connecting| !connecting.is_busy) else { return };
        let Some(server) = connecting.server(cx) else { return };
        let session = Account::session(cx).clone();
        let answer = online(cx, async move { session.search_model_offers(&server).await });
        if let Some(connecting) = &mut self.connecting {
            (connecting.is_busy, connecting.problem) = (true, None);
        }
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let problem = answer.as_ref().err().map(|error| failure(error, cx));
                let Some(connecting) = &mut this.connecting else { return };
                (connecting.is_busy, connecting.problem) = (false, problem);
                let Ok(all) = answer else { return cx.notify() };
                let fits = |name: &&String| match connecting.job {
                    Job::Embedding => is_for_meaning(name) && !is_reranker(name),
                    Job::Reranking => is_reranker(name),
                };
                // The name does not always say what a model is for.
                let some: Vec<String> = all.iter().filter(fits).cloned().collect();
                connecting.models = if some.is_empty() { all } else { some };
                let known = connecting.known.as_ref().map(|known| known.model.as_str());
                connecting.chosen =
                    connecting.models.iter().position(|model| Some(model.as_str()) == known).unwrap_or_default();
                if connecting.models.is_empty() {
                    connecting.problem = Some("Connected, but no models are available.".into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let Some(connecting) = &mut self.connecting else { return };
        connecting.problem = None;
        let job = connecting.job;
        let Some(server) = connecting.server(cx) else { return };
        self.save(
            |models| match job {
                Job::Embedding => models.embedding = EmbeddingModel::Server(server),
                Job::Reranking => models.reranker = Some(server),
            },
            cx,
        );
    }

    fn embedding(&self, status: &SearchStatus, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_connecting = self.connecting.as_ref().is_some_and(|connecting| connecting.job == Job::Embedding);
        let (selected, server) = match &status.models.embedding {
            _ if is_connecting => (2, None),
            EmbeddingModel::Small => (0, None),
            EmbeddingModel::Large => (1, None),
            EmbeddingModel::Server(server) => (2, Some(server)),
            EmbeddingModel::Off => (3, None),
        };
        let this = cx.weak_entity();
        let options = EMBEDDINGS.map(|(name, note)| Picked::from(name).note(note));
        let choice = Choice::new("embedding", options.into(), Some(selected)).width(px(190.)).on_pick(
            move |index, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let model = match index {
                        0 => EmbeddingModel::Small,
                        1 => EmbeddingModel::Large,
                        2 => return this.begin(Job::Embedding, window, cx),
                        _ => EmbeddingModel::Off,
                    };
                    this.connecting = None;
                    this.save(|models| models.embedding = model, cx);
                });
            },
        );
        let stage = (!is_connecting).then(|| stage(status.stage, cx)).flatten();
        let problem = status.problem.clone().filter(|_| !is_connecting);
        self.card(
            "Embedding model",
            "Finds results by meaning, in other words and other languages too.",
            choice,
            server.map(|server| self.server(Job::Embedding, server, cx).into_any_element()),
            [stage, problem.map(|problem| warning(problem, "Only words are found until it works again."))],
            is_connecting,
            cx,
        )
    }

    fn reranker(&self, status: &SearchStatus, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_connecting = self.connecting.as_ref().is_some_and(|connecting| connecting.job == Job::Reranking);
        let server = status.models.reranker.as_ref();
        let this = cx.weak_entity();
        let options = RERANKERS.map(|(name, note)| Picked::from(name).note(note));
        let selected = usize::from(is_connecting || server.is_some());
        let choice = Choice::new("reranker", options.into(), Some(selected)).width(px(190.)).on_pick(
            move |index, window, cx| {
                let _ = this.update(cx, |this, cx| match index {
                    0 => {
                        this.connecting = None;
                        this.save(|models| models.reranker = None, cx);
                    }
                    _ => this.begin(Job::Reranking, window, cx),
                });
            },
        );
        let problem = status.reranker_problem.clone().filter(|_| !is_connecting);
        self.card(
            "Reranker",
            "Puts the top 20 results in a better order. Needs a graphics card to be fast enough.",
            choice,
            server.filter(|_| !is_connecting).map(|server| self.server(Job::Reranking, server, cx).into_any_element()),
            [problem.map(|problem| warning(problem, "Results keep their order until it works again.")), None],
            is_connecting,
            cx,
        )
    }

    #[expect(clippy::too_many_arguments, reason = "two cards that look the same")]
    fn card(
        &self,
        title: &'static str,
        text: &'static str,
        choice: Choice,
        server: Option<AnyElement>,
        below: [Option<AnyElement>; 2],
        is_connecting: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        const GAP: Pixels = px(14.);
        let style = cx.style();
        let form = self.connecting.as_ref().filter(|_| is_connecting).map(|connecting| self.form(connecting, cx));
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(230.))
            .gap(px(2.))
            .child(div().text_strong(&style).child(title))
            .child(div().text_caption(&style).child(text));
        Card::new().child(
            div()
                .flex()
                .flex_col()
                .gap(GAP)
                .child(div().flex().flex_wrap().items_center().gap(px(16.)).child(words).child(choice))
                .child(smooth(SharedString::from(format!("{title} server"))).in_gap(GAP).children(server))
                .child(smooth(SharedString::from(format!("{title} form"))).in_gap(GAP).children(form))
                .children(below.into_iter().flatten()),
        )
    }

    /// The server that is in use.
    fn server(&self, job: Job, server: &ModelServer, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(Icon::Home.size(px(18.)).text_color(style.colors.accent_text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(server.model.clone()))
                    .child(div().text_caption(&style).truncate().child(server.address.clone())),
            )
            .child(
                Button::new("edit", "Edit")
                    .on_click(cx.listener(move |this, _, window, cx| this.begin(job, window, cx))),
            )
    }

    fn form(&self, connecting: &Connecting, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_connected = !connecting.models.is_empty();
        let model = is_connected.then(|| {
            let names = connecting.models.iter().map(|name| Picked::from(name.clone())).collect();
            let this = cx.weak_entity();
            Choice::new("model", names, Some(connecting.chosen)).label("Model").on_pick(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(connecting) = &mut this.connecting {
                        (connecting.chosen, connecting.problem) = (index, None);
                    }
                    cx.notify();
                });
            })
        });
        let go = match is_connected {
            true => Button::new("use", if self.is_saving { "Testing the model" } else { "Use this model" })
                .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
            false => Button::new("connect", "Connect").on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
        };
        let cancel = cx.listener(|this, _, _, cx| {
            this.connecting = None;
            cx.notify();
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                Field::new(&connecting.address, "Base URL")
                    .hint("A computer on your home network. The search reads private mail and messages."),
            )
            .child(
                Field::new(&connecting.key, "API key")
                    .password()
                    .hint("Only if the program requires one.")
                    .error(connecting.problem.clone()),
            )
            .children(model)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::new("cancel", "Cancel").disabled(self.is_saving).on_click(cancel))
                    .child(
                        go.primary()
                            .busy(connecting.is_busy || self.is_saving)
                            .disabled(connecting.server(cx).is_none()),
                    ),
            )
            .rise("form", 0)
    }
}

/// How far the embedding model is, as long as it is not done.
fn stage(stage: SearchStage, cx: &App) -> Option<AnyElement> {
    let words = match stage {
        SearchStage::Off | SearchStage::Ready => return None,
        SearchStage::Downloading(part) => format!("Downloading the model: {:.0}%", (part * 100.).floor()),
        SearchStage::Indexing { done, total } => {
            format!("Indexing: {} of {}", count(done), count(total))
        }
    };
    let style = cx.style();
    let line = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .text_caption(&style)
        .child(progress_ring("stage", px(14.), cx))
        .child(words);
    Some(line.into_any_element())
}

fn warning(problem: String, text: &'static str) -> AnyElement {
    Notice::new(Tone::Caution, problem).text(text).into_any_element()
}

impl Render for Search {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = self.problem.clone().map(|problem| Notice::new(Tone::Critical, problem));
        let body = div().flex().flex_col().gap(px(16.)).children(problem);
        let body = match &self.status {
            Loaded::Ready(status) => body.child(self.embedding(status, cx)).child(self.reranker(status, cx)),
            Loaded::Failed(problem) => body.child(Notice::new(Tone::Critical, problem.clone())),
            Loaded::Loading => body.child(progress_ring("waiting", px(22.), cx)),
        };
        page("search-models", "Search", "Choose the models that find things in your hub.", body, cx)
    }
}

//! Choosing the AI of the home, which only administrators can do, and the models that people bring for themselves.
//!
//! - `source` is where an AI can come from, and `adding` connects it.
//! - `models` is which ones there are, what each is for, and who steps in when one does not answer.
//! - `services` is where they run, with their keys, and `limits` what they may cost and do.
//! - `own` is what somebody brought for themselves. It uses the same parts, and `plan` for a subscription.
//! - `web` is who searches the web when the models can't.
//! - `search` is about the models that the search uses, and has nothing to do with the others.

mod adding;
mod limits;
mod models;
mod own;
mod plan;
mod search;
mod services;
mod web;

use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, Context, Entity, EventEmitter, SharedString, Window, div, px};
use hub_app::{Account, Loaded, Part, Section, could_not_load, failure, keep_in, online, words};
use hub_client::{
    Error, Session,
    protocol::{
        PersonSummary, ProblemCode,
        accounts::{Part as Uses, Service},
        ai::{AiProvider, AiSettings, AiSpending, AiTrouble, AiUses, ChosenBy, MyAiSpending},
    },
};
use hub_ui::{
    ActiveStyle, AssistantIcon, Card, Icon, Notice, Scrolls, StyledText, Tile, Tone, fold_arrow, motion::Appears, page,
    place, progress_ring, row, smooth, wide,
};
use hub_views::models::{sources::Source, uses::Pays};

use adding::Adding;
use models::Details;
pub use own::OWN_MODELS;
use search::Search;
use web::Choosing;

use crate::uses::{Shown, list};

/// Everything about the models, in the window with the settings.
pub const MODELS: Section =
    Section::new("ai-models", "AI models", Icon::Chip, Setup::open).for_administrators().setting().parts(&[
        Part::of("Providers", Icon::Chip),
        Part::of("Models by task", Icon::Chip),
        Part::of("Fallback models", Icon::Chip),
        Part::of("Web search", Icon::Search),
        Part::of("Usage and limits", Icon::Chip),
        Part::of("Embedding model", Icon::Search).entered(Setup::enter_advanced),
        Part::of("Reranker", Icon::Search).entered(Setup::enter_advanced),
    ]);

/// What stands for a place that an AI can come from.
fn icon_of(source: Source) -> Icon {
    match source {
        Source::Claude => Icon::Named("chip"),
        Source::OpenAi => Icon::Globe,
        Source::Home => Icon::Home,
        Source::Other => Icon::Cloud,
    }
}

/// Where it stands, and for whom.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A page of the settings, for the home.
    Page,
    /// Where the first AI of the home is still missing.
    Welcome,
    /// In the settings, for whoever looks at it.
    Own,
}

pub struct Setup {
    place: Place,
    settings: Loaded<AiSettings>,
    spending: Loaded<AiSpending>,
    /// What this person has cost. Only where it is about them.
    mine: Loaded<MyAiSpending>,
    /// Where this person can use a subscription. Only where it is about them.
    plans: Loaded<Vec<Service>>,
    /// Everyone at home, for the limits.
    people: Loaded<Vec<PersonSummary>>,
    uses: Loaded<AiUses>,
    troubles: Vec<AiTrouble>,
    /// Programs on the hub that run a model.
    at_home: Vec<AiProvider>,
    adding: Option<Adding>,
    details: Option<Details>,
    /// Another service for the web search that still needs something.
    choosing: Option<Choosing>,
    /// The models that find things, as soon as somebody wants to see what is advanced.
    search: Option<Entity<Search>>,
    is_advanced: bool,
    is_saving: bool,
    problem: Option<SharedString>,
}

/// The hub now uses something else.
pub struct Changed;

impl EventEmitter<Changed> for Setup {}

fn explain(error: &Error, cx: &mut App) -> SharedString {
    match error {
        // The hub passes on what the provider said, and nobody can say it better.
        Error::Refused(problem) if problem.code == ProblemCode::BadRequest => words::capital(&problem.title).into(),
        error => failure(error, cx),
    }
}

const WHAT_A_PROVIDER_GETS: &str = "A provider gets each question, together with what the assistant looks up to answer \
                                    it, such as events or emails. With local AI, everything stays at home.";

fn heading(title: &'static str, text: &'static str, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    div()
        .relative()
        .pt(px(12.))
        .child(place(title.into()))
        .child(div().text_subtitle(&style).child(title))
        .child(div().text_body(&style).text_color(style.colors.text_secondary).child(text))
}

impl Setup {
    /// As the hub has it now, whenever somebody comes to the page.
    fn open(window: &mut Window, cx: &mut App) -> AnyView {
        let page = Self::of(window, cx);
        page.update(cx, |this, cx| this.load(cx));
        page.into()
    }

    fn load(&self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        if self.place == Place::Own {
            let (costs, session) = (ai.clone(), Account::session(cx));
            let plans = async move { session.account_services_for(&[Uses::Models]).await };
            Loaded::fetch(cx, |this: &mut Self| &mut this.plans, plans);
            Loaded::fetch(cx, |this: &mut Self| &mut this.mine, async move { costs.my_spending().await });
            return Loaded::fetch(cx, |this: &mut Self| &mut this.settings, async move { ai.own_settings().await });
        }
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.people, async move { session.people().await });
        let (costs, uses) = (ai.clone(), ai.clone());
        Loaded::fetch(cx, |this: &mut Self| &mut this.uses, async move { uses.uses().await });
        Loaded::fetch(cx, |this: &mut Self| &mut this.spending, async move { costs.spending().await });
        Loaded::fetch(cx, |this: &mut Self| &mut this.settings, async move { ai.settings().await });
    }

    /// The page of the settings.
    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |_, cx| Self::new(Place::Page, cx))
    }

    fn enter_advanced(window: &mut Window, cx: &mut App) {
        Self::of(window, cx).update(cx, |this, cx| this.show_advanced(true, cx));
    }

    fn show_advanced(&mut self, is_advanced: bool, cx: &mut Context<Self>) {
        self.is_advanced = is_advanced;
        cx.notify();
    }

    /// What nobody has to understand, behind a line that opens it.
    fn advanced(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let is_open = self.is_advanced;
        let trouble = self.search.as_ref().and_then(|search| search.read(cx).trouble()).filter(|_| !is_open);
        let (icon, color) = match &trouble {
            Some(_) => (Icon::Warning, style.colors.waiting_text),
            None => (Icon::Settings, style.colors.accent_text),
        };
        let line = row(
            icon.size(px(20.)).text_color(color),
            "Advanced",
            trouble.unwrap_or_else(|| "Search models".into()),
            vec![fold_arrow(is_open, px(16.), cx)],
            true,
            cx,
        );
        let line = div()
            .id("advanced")
            .rounded(style.metrics.card_radius)
            .hover(|this| this.bg(style.colors.subtle_hover))
            .on_click(cx.listener(|this, _, _, cx| this.show_advanced(!this.is_advanced, cx)))
            .child(line);
        div().pt(px(12.)).flex().flex_col().child(Card::new().flush().child(line)).child(
            smooth("search")
                .folded(!is_open)
                .children(self.search.clone().map(|search| div().pt(px(16.)).child(search))),
        )
    }

    pub fn new(place: Place, cx: &mut Context<Self>) -> Self {
        let is_page = place == Place::Page;
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        if is_page || place == Place::Own {
            cx.spawn(async move |this, cx| {
                while this.update(cx, Self::look_after).is_ok() {
                    cx.background_executor().timer(Duration::from_secs(15)).await;
                }
            })
            .detach();
        }
        if is_in_charge && place != Place::Own {
            let ai = Account::session(cx).ai();
            let spending = |session: Session| async move { session.ai().spending().await };
            Loaded::follow(cx, &[], |this: &mut Self| &mut this.spending, spending);
            let settings = |session: Session| async move { session.ai().settings().await };
            Loaded::follow(cx, &[], |this: &mut Self| &mut this.settings, settings);
            let found = online(cx, async move { ai.at_home().await });
            cx.spawn(async move |this, cx| {
                if let Ok(found) = found.await {
                    let _ = this.update(cx, |this, cx| {
                        this.at_home = found;
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        let search = (is_page && is_in_charge).then(|| {
            let search = cx.new(Search::new);
            cx.observe(&search, |_, _, cx| cx.notify()).detach();
            search
        });
        let this = Self {
            place,
            settings: Loaded::Loading,
            spending: Loaded::Loading,
            mine: Loaded::Loading,
            plans: Loaded::Loading,
            people: Loaded::Loading,
            uses: Loaded::Loading,
            troubles: Vec::new(),
            at_home: Vec::new(),
            adding: None,
            details: None,
            choosing: None,
            search,
            is_advanced: false,
            is_saving: false,
            problem: None,
        };
        if is_in_charge || place == Place::Own {
            this.load(cx);
        }
        this
    }

    /// Asks the hub whether a model does not answer.
    fn look_after(&mut self, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let is_own = self.place == Place::Own;
        let answer = online(cx, async move { if is_own { ai.own_troubles().await } else { ai.troubles().await } });
        cx.spawn(async move |this, cx| {
            if let Ok(troubles) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    if this.troubles != troubles {
                        this.troubles = troubles;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn save(&mut self, settings: AiSettings, cx: &mut Context<Self>) {
        self.save_and_use(settings, None, cx);
    }

    /// `first` is a model that this person wants to use from now on, by the provider and its name there.
    fn save_and_use(&mut self, settings: AiSettings, first: Option<(String, String)>, cx: &mut Context<Self>) {
        self.is_saving = true;
        self.problem = None;
        let ai = Account::session(cx).ai();
        let is_own = self.place == Place::Own;
        let answer = online(cx, async move {
            if !is_own {
                return ai.change_settings(&settings).await;
            }
            let settings = ai.change_own_settings(&settings).await?;
            let is_first = |provider: &String, model: &String| {
                first.as_ref().is_some_and(|(at, name)| at == provider && name == model)
            };
            // The hub may have given it another name.
            if let Some(model) = settings.models.iter().find(|model| is_first(&model.provider, &model.model)) {
                ai.choose_model(Some(model.name.clone())).await?;
            }
            Ok(settings)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_saving = false;
                match answer {
                    Ok(settings) => {
                        this.settings = Loaded::Ready(settings);
                        this.adding = None;
                        if this.place != Place::Own {
                            let ai = Account::session(cx).ai();
                            Loaded::fetch(cx, |this: &mut Self| &mut this.uses, async move { ai.uses().await });
                        }
                        this.choosing = None;
                        // Everybody gets a new chance.
                        this.troubles.clear();
                        cx.emit(Changed);
                    }
                    Err(error) => this.problem = Some(explain(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn change(&mut self, change: impl FnOnce(&mut AiSettings), cx: &mut Context<Self>) {
        if let Some(mut settings) = self.settings.ready().cloned() {
            change(&mut settings);
            self.save(settings, cx);
        }
    }

    /// Which of them does what, unless somebody chooses another one for themselves.
    fn tasks(&self, settings: &AiSettings, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let uses = self.uses.ready().filter(|_| settings.models.len() > 1)?;
        let this = cx.weak_entity();
        let on_pick = move |what, model: Option<String>, cx: &mut App| {
            let change = |settings: &mut AiSettings| {
                settings.uses.remove(&what);
                settings.uses.extend(model.map(|model| (what, model)));
            };
            let _ = this.update(cx, |this, cx| this.change(change, cx));
        };
        let shown = Shown {
            uses,
            now: &uses.home,
            by: ChosenBy::Home,
            models: settings.models.iter().map(|model| (model.name.clone(), Pays::Home)).collect(),
            spent: self.spending.ready().map(|spending| &spending.uses),
            on_pick: Rc::new(on_pick),
        };
        let words = "Anyone at home can choose a different model for themselves.";
        Some(div().flex().flex_col().gap(px(10.)).child(heading("Models by task", words, cx)).child(list(shown, cx)))
    }

    /// The places an AI can come from.
    fn sources(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        const GAP: f32 = 16.;
        const WIDTH: f32 = 200.;
        // As wide as it likes if there is room, and otherwise under the others.
        let part = |width: f32| div().flex().flex_grow_1().flex_shrink_1().flex_basis(wide(width)).min_w_0();
        let tiles = Source::ALL.into_iter().enumerate().map(|(index, source)| {
            let found = match (source, self.at_home.as_slice()) {
                (Source::Home, [first, ..]) => Some(format!("{} is running on your hub's computer", first.name)),
                _ => None,
            };
            let open = cx.listener(move |this, _, window, cx| this.add(source, window, cx));
            part(WIDTH)
                .child(
                    Tile::new(source.name(), format!("Use {}", source.name()), open)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(40.))
                                .mb(px(16.))
                                .rounded(px(13.))
                                .bg(c.selected)
                                .border_1()
                                .border_color(c.selected_border)
                                .child(icon_of(source).size(px(20.)).text_color(c.accent_text)),
                        )
                        .child(div().pb(px(6.)).text_subtitle(&style).child(source.name()))
                        .child(div().text_body(&style).text_color(c.text_secondary).child(source.about()))
                        .children(found.map(|found| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .pt(px(12.))
                                .text_caption(&style)
                                .text_color(c.text_secondary)
                                .child(Icon::Success.size(px(14.)))
                                .child(found)
                        })),
                )
                .appears(("source", index))
        });
        // Two and two, so that no one is left alone in a row.
        let mut tiles = tiles.peekable();
        let mut pairs = Vec::new();
        while tiles.peek().is_some() {
            let pair: Vec<_> = tiles.by_ref().take(2).collect();
            pairs.push(part(2. * WIDTH + GAP).flex_wrap().gap(px(GAP)).children(pair));
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().flex_wrap().gap(px(GAP)).children(pairs))
            .child(div().text_caption(&style).text_color(c.text_secondary).child(WHAT_A_PROVIDER_GETS))
    }

    fn trouble(&self) -> impl IntoElement + use<> {
        let problem = self.problem.clone().map(|problem| Notice::new(Tone::Critical, problem));
        smooth("problem").in_gap(px(16.)).children(problem)
    }

    fn waiting(&self, cx: &Context<Self>) -> AnyElement {
        match &self.settings {
            Loaded::Failed(why) => could_not_load("Couldn't load AI settings", why.clone()),
            _ => progress_ring("waiting", px(22.), cx).into_any_element(),
        }
    }

    fn as_a_page(&self, cx: &Context<Self>) -> AnyElement {
        let body = div().flex().flex_col().gap(px(16.)).child(self.trouble());
        let body = match self.settings.ready() {
            None => body.child(self.waiting(cx)),
            Some(settings) if settings.models.is_empty() => body.child(self.sources(cx)).child(self.advanced(cx)),
            Some(settings) => body
                .child(self.models(settings, cx))
                .children(self.tasks(settings, cx))
                .child(self.standins(settings, cx))
                .child(self.services(settings, cx))
                .child(self.web(settings, cx))
                .child(heading("Add a model", "From a provider or your own computer.", cx))
                .child(self.sources(cx))
                .child(heading("Usage and limits", "Costs this month, and limits for everyone at home.", cx))
                .children(self.limit(settings, cx))
                .children(self.people_limits(settings, cx))
                .child(self.allowance(settings, cx))
                .child(self.advanced(cx)),
        };
        page("ai-models", "AI models", "Choose the models everyone at home uses, and the fallbacks.", body, cx)
            .into_any_element()
    }

    /// Where the first one is still missing.
    fn as_a_welcome(&self, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let (title, words) = match is_in_charge {
            true => ("Choose your AI", "It runs on your hub and works for everyone at home."),
            false => ("No AI set up", "An administrator can set it up here."),
        };
        let below = match &self.adding {
            _ if !is_in_charge => None,
            Some(adding) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .w(px(460.))
                    .max_w_full()
                    .child(self.adding(adding, cx))
                    .child(self.trouble())
                    .appears("adding")
                    .into_any_element(),
            ),
            None if self.settings.ready().is_none() => Some(self.waiting(cx)),
            None => Some(div().w_full().max_w(px(920.)).child(self.sources(cx)).into_any_element()),
        };
        let is_asking = self.adding.as_ref().is_some_and(Adding::is_asking) || self.is_saving;
        div()
            .id("setup")
            .size_full()
            .scrolls()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .min_h_full()
                    .gap(px(28.))
                    .p(px(32.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(6.))
                            .child(div().pb(px(16.)).child(AssistantIcon::new("setup", px(60.)).working(is_asking)))
                            .child(div().text_title(&style).child(title))
                            .child(div().text_note(&style).text_center().child(words))
                            .appears("title"),
                    )
                    .children(below),
            )
            .into_any_element()
    }
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.place {
            Place::Page => self.as_a_page(cx),
            Place::Welcome => self.as_a_welcome(cx),
            Place::Own => self.as_own(cx),
        }
    }
}

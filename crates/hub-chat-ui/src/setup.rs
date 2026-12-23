//! Choosing the AI of the home. Only the person who runs the hub can do that.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, px};
use hub_app::{Account, Loaded, failure, online, words};
use hub_client::{
    Error,
    protocol::{
        ProblemCode, Role,
        ai::{AiOffer, AiProtocol, AiProvider, AiSettings, AiSpending},
    },
};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Field, Icon, Light, Link, Notice, StyledText, Tile, Tone, glow, menu,
    motion::Rise, progress_ring, row, shine,
};

use crate::offers;

/// Where an AI can come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Claude,
    OpenAi,
    Home,
}

impl Source {
    const ALL: [Self; 3] = [Self::Claude, Self::OpenAi, Self::Home];

    fn icon(self) -> Icon {
        match self {
            Self::Claude => Icon::Sparkle,
            Self::OpenAi => Icon::Globe,
            Self::Home => Icon::Home,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::OpenAi => "OpenAI",
            Self::Home => "One at home",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Claude => "From Anthropic. Very good at getting things done. You pay for what you use.",
            Self::OpenAi => "The makers of ChatGPT. You pay for what you use.",
            Self::Home => "Runs on a computer of your own. It's free, and nothing you say leaves your home.",
        }
    }

    fn protocol(self) -> AiProtocol {
        match self {
            Self::Claude => AiProtocol::Claude,
            Self::OpenAi => AiProtocol::OpenAi,
            Self::Home => AiProtocol::OpenAiChat,
        }
    }

    /// Where a key comes from.
    fn keys(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("https://platform.claude.com/settings/keys"),
            Self::OpenAi => Some("https://platform.openai.com/api-keys"),
            Self::Home => None,
        }
    }
}

/// How much a model at home can read at once, when the program that runs it does not say.
const ROOMS: [u32; 5] = [16_000, 32_000, 64_000, 128_000, 256_000];

/// How many tokens the AI may use for each person and day when nobody asked it to do something.
const ALLOWANCES: [(u64, &str); 4] =
    [(0, "Nothing"), (500_000, "A little"), (2_000_000, "A fair amount"), (10_000_000, "A lot")];

/// How many dollars the AI may cost in a month.
const LIMITS: [Option<u32>; 7] = [Some(5), Some(10), Some(20), Some(50), Some(100), Some(200), None];

pub struct Setup {
    settings: Loaded<AiSettings>,
    spending: Loaded<AiSpending>,
    /// Programs on the hub that run a model.
    at_home: Vec<AiProvider>,
    adding: Option<Adding>,
    is_saving: bool,
    problem: Option<SharedString>,
}

/// An AI that is being connected.
struct Adding {
    source: Source,
    key: Entity<InputState>,
    address: Entity<InputState>,
    is_asking: bool,
    problem: Option<SharedString>,
    /// Set once the provider answered.
    connected: Option<Connected>,
    _enter: [Subscription; 2],
}

struct Connected {
    provider: AiProvider,
    offers: Vec<AiOffer>,
    models: Vec<AiOffer>,
    chosen: usize,
    room: usize,
}

pub enum Chosen {
    /// The hub now uses something else.
    Changed,
    /// The person is done here.
    Done,
}

impl EventEmitter<Chosen> for Setup {}

fn explain(error: &Error, cx: &mut gpui_kit::App) -> SharedString {
    match error {
        // The hub passes on what the provider said, and nobody can say it better.
        Error::Refused(problem) if problem.code == ProblemCode::BadRequest => words::capital(&problem.title).into(),
        error => failure(error, cx),
    }
}

impl Setup {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        if cx.global::<Account>().me.role == Role::Owner {
            let ai = Account::session(cx).ai();
            let (look, costs) = (ai.clone(), ai.clone());
            Loaded::fetch(cx, |this: &mut Self| &mut this.spending, async move { costs.spending().await });
            Loaded::fetch(cx, |this: &mut Self| &mut this.settings, async move { ai.settings().await });
            let found = online(cx, async move { look.at_home().await });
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
        Self {
            settings: Loaded::Loading,
            spending: Loaded::Loading,
            at_home: Vec::new(),
            adding: None,
            is_saving: false,
            problem: None,
        }
    }

    fn add(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        let key = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Paste it here"));
        let found = self.at_home.first().and_then(|provider| provider.address.clone());
        let address = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://192.168.1.20:11434/v1")
                .default_value(found.unwrap_or_default())
        });
        let first = if source == Source::Home { &address } else { &key };
        first.update(cx, |first, cx| first.focus(window, cx));
        let enter = [&key, &address].map(|field| {
            cx.subscribe(field, |this, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => this.connect(cx),
                InputEvent::Change => {
                    if let Some(adding) = &mut this.adding {
                        adding.problem = None;
                        adding.connected = None;
                    }
                    cx.notify();
                }
                _ => {}
            })
        });
        self.adding =
            Some(Adding { source, key, address, is_asking: false, problem: None, connected: None, _enter: enter });
        if source == Source::Home && !self.at_home.is_empty() {
            // Nothing to type, so nothing to press either.
            self.connect(cx);
        }
        cx.notify();
    }

    /// Asks the provider for its models, which shows whether everything is right.
    fn connect(&mut self, cx: &mut Context<Self>) {
        let known = self.at_home.clone();
        let Some(adding) = &mut self.adding else { return };
        if adding.is_asking {
            return;
        }
        let source = adding.source;
        let key = adding.key.read(cx).value().trim().to_owned();
        let address = adding.address.read(cx).value().trim().to_owned();
        let is_missing = if source == Source::Home { address.is_empty() } else { key.is_empty() };
        if is_missing {
            return;
        }
        let provider = match source {
            Source::Home => {
                let address = complete(&address);
                let name = known.iter().find(|known| known.address.as_ref() == Some(&address));
                let name = name.map_or_else(|| "Your own computer".to_owned(), |known| known.name.clone());
                AiProvider {
                    name,
                    protocol: source.protocol(),
                    address: Some(address),
                    has_key: !key.is_empty(),
                    key: (!key.is_empty()).then_some(key),
                }
            }
            _ => AiProvider {
                name: source.name().into(),
                protocol: source.protocol(),
                address: None,
                key: Some(key),
                has_key: true,
            },
        };
        adding.is_asking = true;
        adding.problem = None;
        let ai = Account::session(cx).ai();
        let asked = provider.clone();
        let answer = online(cx, async move { ai.models(&asked).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let problem = answer.as_ref().err().map(|error| explain(error, cx));
                let Some(adding) = &mut this.adding else { return };
                adding.is_asking = false;
                adding.problem = problem;
                if let Ok(offers) = answer {
                    let models = offers::to_talk(source.protocol(), &offers);
                    if models.is_empty() {
                        adding.problem = Some("It answered, but it has no model to talk to.".into());
                    } else {
                        let chosen = offers::best(source.protocol(), &models);
                        adding.connected = Some(Connected { provider, offers, models, chosen, room: 1 });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let Some(connected) = self.adding.as_ref().and_then(|adding| adding.connected.as_ref()) else { return };
        let Connected { provider, offers, models, chosen, room } = connected;
        let Some(mut settings) = self.settings.ready().cloned() else { return };
        let Some(chosen) = models.get(*chosen) else { return };
        offers::add(&mut settings, provider, offers, chosen, unknown_room(connected).then(|| ROOMS[*room]));
        self.save(settings, cx);
    }

    fn save(&mut self, settings: AiSettings, cx: &mut Context<Self>) {
        self.is_saving = true;
        self.problem = None;
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.change_settings(&settings).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_saving = false;
                match answer {
                    Ok(settings) => {
                        this.settings = Loaded::Ready(settings);
                        this.adding = None;
                        cx.emit(Chosen::Changed);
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

    /// The three places an AI can come from.
    fn sources(&self, turn: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        div().flex().flex_wrap().w_full().gap(px(16.)).children(Source::ALL.into_iter().enumerate().map(
            |(index, source)| {
                let found = match (source, self.at_home.as_slice()) {
                    (Source::Home, [first, ..]) => Some(format!("{} is running on your hub", first.name)),
                    _ => None,
                };
                let open = cx.listener(move |this, _, window, cx| this.add(source, window, cx));
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(200.))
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
                                    .bg(c.glow)
                                    .border_1()
                                    .border_color(c.glow_border)
                                    .child(source.icon().size(px(19.)).text_color(c.accent_text)),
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
                                    .text_color(c.success)
                                    .child(Icon::Success.size(px(14.)))
                                    .child(found)
                            })),
                    )
                    .rise(("source", index), turn + index)
            },
        ))
    }

    fn adding(&self, adding: &Adding, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let source = adding.source;
        let mut card = Card::new().child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(Button::icon_only("back", Icon::Back, "Back").on_click(cx.listener(|this, _, _, cx| {
                    // One step at a time: from the models to what was typed, and from there to the choice.
                    if let Some(adding) = &mut this.adding
                        && adding.connected.take().is_none()
                    {
                        this.adding = None;
                    }
                    this.problem = None;
                    cx.notify();
                })))
                .child(div().flex_1().text_subtitle(&style).child(match source {
                    Source::Home => "An AI at home",
                    _ => source.name(),
                }))
                .child(source.icon().size(px(19.)).text_color(c.accent_text)),
        );
        // What was typed has done its job once there is an answer.
        card = match source.keys() {
            _ if adding.connected.is_some() => card,
            Some(page) => card.child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        Field::new(&adding.key, "Your key")
                            .password()
                            .hint("It stays on your hub. Nobody at home can see it, and neither can the AI.")
                            .error(adding.problem.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().text_body(&style).text_color(c.text_secondary).child("No key yet?"))
                            .child(Link::new("keys", "Make one here", move |_, _, cx| {
                                cx.open_url(page);
                            })),
                    ),
            ),
            None => card
                .child(
                    Field::new(&adding.address, "Address")
                        .hint(match self.at_home.first() {
                            Some(found) => format!("{} answers here, on the computer your hub runs on.", found.name),
                            None => "Of a program that runs models, such as Ollama, LM Studio or llama.cpp.".into(),
                        })
                        .error(adding.problem.clone()),
                )
                .child(Field::new(&adding.key, "Key").password().hint("Only if the program asks for one.")),
        };
        match &adding.connected {
            None => {
                let field = if source == Source::Home { &adding.address } else { &adding.key };
                let is_empty = field.read(cx).value().trim().is_empty();
                card.child(
                    Button::new("connect", "Connect")
                        .primary()
                        .large()
                        .wide()
                        .busy(adding.is_asking)
                        .disabled(is_empty)
                        .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                )
                .into_any_element()
            }
            Some(connected) => {
                let names = connected.models.iter().map(|offer| offers::title(offer).into()).collect();
                let this = cx.weak_entity();
                let pick = move |change: fn(&mut Connected, usize)| {
                    let this = this.clone();
                    move |index: usize, _: &mut Window, cx: &mut gpui_kit::App| {
                        let _ = this.update(cx, |this, cx| {
                            if let Some(connected) = this.adding.as_mut().and_then(|adding| adding.connected.as_mut()) {
                                change(connected, index);
                            }
                            cx.notify();
                        });
                    }
                };
                let rooms = ROOMS.map(|room| format!("{} pages", room / 500).into());
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_strong(&style)
                                .text_color(c.success)
                                .child(Icon::Success.size(px(17.)))
                                .child(match &connected.provider.address {
                                    Some(address) => format!("{} answers at {address}", connected.provider.name),
                                    None => format!("{} knows your key", connected.provider.name),
                                }),
                        )
                        .child(
                            Choice::new("model", names, Some(connected.chosen))
                                .label("Which one")
                                .on_pick(pick(|connected, index| connected.chosen = index)),
                        )
                        .when(unknown_room(connected), |this| {
                            this.child(
                                Choice::new("room", rooms.into(), Some(connected.room))
                                    .label("How much it can read at once")
                                    .on_pick(pick(|connected, index| connected.room = index)),
                            )
                            .child(div().text_caption(&style).child(format!(
                                "The program has to be set to a context of at least {} tokens.",
                                ROOMS[connected.room]
                            )))
                        })
                        .child(
                            Button::new("use", "Use it")
                                .primary()
                                .large()
                                .wide()
                                .busy(self.is_saving)
                                .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
                        )
                        .rise("connected", 0),
                )
                .into_any_element()
            }
        }
    }

    /// The models of the home, when there are some.
    fn models(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let small = settings.small_model.as_deref();
        let is_only = settings.models.len() == 1;
        let rows = settings.models.iter().enumerate().map(|(index, model)| {
            let mut jobs = Vec::new();
            if index == 0 {
                jobs.push("Used unless somebody picks another.");
            }
            if small == Some(&model.name) || (small.is_none() && index == 0) {
                jobs.push("Does small jobs such as titles.");
            }
            let from = format!("From {}. {}", model.provider, jobs.join(" "));
            let actions = [
                (index > 0).then_some((Icon::Sparkle, "Use this one first", 0)),
                (small != Some(&model.name) && !is_only).then_some((Icon::Clock, "Use for small jobs", 1)),
                Some((Icon::Delete, "Remove", 2)),
            ];
            let actions: Vec<_> = actions.into_iter().flatten().collect();
            let options = actions.iter().map(|(icon, words, _)| hub_ui::Picked::from(*words).icon(*icon)).collect();
            let this = cx.weak_entity();
            let name = model.name.clone();
            let more = menu(
                ("more", index),
                Button::icon_only(("more", index), Icon::More, format!("What to do with {name}")),
                Anchor::TopRight,
                options,
                move |picked, _, cx| {
                    let (action, name) = (actions.get(picked).map(|action| action.2), name.clone());
                    let _ = this.update(cx, |this, cx| {
                        let change = |settings: &mut AiSettings| match action {
                            Some(0) => settings.models.sort_by_key(|model| model.name != name),
                            Some(1) => settings.small_model = Some(name),
                            _ => offers::remove(settings, &name),
                        };
                        this.change(change, cx);
                    });
                },
            );
            let front = Light::new(("model", index), px(26.));
            row(front, model.name.clone(), from, vec![more.into_any_element()], index == 0, cx)
        });
        Card::new().flush().children(rows)
    }

    /// What it has cost, and how much it may. Nothing to see when all models run at home.
    fn limit(&self, settings: &AiSettings, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let costs = |provider: &AiProvider| provider.address.is_none() || provider.has_key;
        if !settings.providers.iter().any(costs) {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let spent = self.spending.ready().map_or(0., |spending| spending.dollars);
        let limit = settings.monthly_dollars;
        let part = limit.filter(|limit| *limit > 0).map(|limit| (spent / f64::from(limit)).clamp(0., 1.) as f32);
        let is_low = part.is_some_and(|part| part > 0.8);
        let words = match limit {
            _ if spent >= limit.map_or(f64::MAX, f64::from) => {
                "The limit is reached. The AI rests until next month, or until you raise it."
            }
            Some(_) => "For everybody at home together. When the limit is reached, the AI rests until next month.",
            None => "For everybody at home together. Without a limit, only your account with the provider stops it.",
        };
        // A limit from elsewhere, such as a file, that is not one of the usual ones.
        let mut limits = LIMITS.to_vec();
        if !limits.contains(&limit) {
            limits.insert(0, limit);
        }
        let selected = limits.iter().position(|other| *other == limit);
        let names = limits.iter().map(|limit| match limit {
            Some(dollars) => format!("${dollars} a month").into(),
            None => "No limit".into(),
        });
        let this = cx.weak_entity();
        let choice = Choice::new("limit", names.collect(), selected).width(px(190.)).on_pick(move |index, _, cx| {
            let limit = limits[index];
            let _ = this.update(cx, |this, cx| this.change(|settings| settings.monthly_dollars = limit, cx));
        });
        let bar = part.map(|part| {
            div().h(px(6.)).w_full().rounded_full().bg(c.control).child(
                div().h_full().w(gpui_kit::relative(part.max(0.02))).rounded_full().bg(if is_low {
                    c.caution
                } else {
                    c.accent
                }),
            )
        });
        let card = Card::new().child(
            div()
                .flex()
                .items_center()
                .gap(px(24.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.))
                        .child(div().text_strong(&style).child(format!("About ${spent:.2} this month")))
                        .children(bar)
                        .child(div().text_caption(&style).child(words)),
                )
                .child(choice),
        );
        Some(card)
    }

    fn allowance(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let now = settings.daily_tokens.unwrap_or_default();
        let selected = ALLOWANCES.iter().rposition(|(tokens, _)| *tokens <= now);
        let this = cx.weak_entity();
        Card::new().child(
            div()
                .flex()
                .items_center()
                .gap(px(24.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(div().text_strong(&style).child("How much it may do on its own"))
                        .child(div().text_caption(&style).child(
                            "For each person and day, such as watching something for you. Talking to it does not \
                             count.",
                        )),
                )
                .child(
                    Choice::new("allowance", ALLOWANCES.map(|(_, name)| name.into()).into(), selected)
                        .width(px(190.))
                        .on_pick(move |index, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.change(|settings| settings.daily_tokens = Some(ALLOWANCES[index].0), cx);
                            });
                        }),
                ),
        )
    }
}

/// People leave out the parts of an address that are always the same.
fn complete(address: &str) -> String {
    let address = address.trim_end_matches('/');
    let address = if address.contains("://") { address.to_owned() } else { format!("http://{address}") };
    let has_path = address.split_once("://").is_some_and(|(_, rest)| rest.contains('/'));
    if has_path { address } else { format!("{address}/v1") }
}

fn unknown_room(connected: &Connected) -> bool {
    let chosen = connected.models.get(connected.chosen);
    connected.provider.protocol == AiProtocol::OpenAiChat && chosen.is_some_and(|offer| offer.context_window.is_none())
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let page = div().id("setup").size_full().overflow_y_scroll();
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        let settings = self.settings.ready();
        let models = settings.filter(|settings| !settings.models.is_empty());

        // Somewhere to change things, once there is an AI.
        if let (Some(settings), None) = (models, &self.adding) {
            return page.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .max_w(px(820.))
                    .mx_auto()
                    .px(px(32.))
                    .pt(px(20.))
                    .pb(px(48.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(16.))
                            .pb(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .gap(px(8.))
                                    .child(div().text_title(&style).child("The AI of your home"))
                                    .child(
                                        div()
                                            .text_body(&style)
                                            .text_color(c.text_secondary)
                                            .child("Everybody at home talks to the same ones."),
                                    ),
                            )
                            .child(
                                Button::new("done", "Done")
                                    .primary()
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Chosen::Done))),
                            ),
                    )
                    .children(self.problem.clone().map(|problem| Notice::new(Tone::Critical, problem)))
                    .child(self.models(settings, cx))
                    .children(self.limit(settings, cx))
                    .child(self.allowance(settings, cx))
                    .child(div().pt(px(16.)).text_subtitle(&style).child("Add another one"))
                    .child(self.sources(0, cx)),
            );
        }

        let (title, words) = match is_owner {
            true => ("Choose your AI", "It works on your hub for everybody at home. You can change this at any time."),
            false => ("No AI yet", "Whoever runs the hub can choose one here."),
        };
        let below = match &self.adding {
            _ if !is_owner => None,
            Some(adding) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .w(px(460.))
                    .max_w_full()
                    .child(self.adding(adding, cx))
                    .children(self.problem.clone().map(|problem| Notice::new(Tone::Critical, problem)))
                    .rise("adding", 0)
                    .into_any_element(),
            ),
            None if settings.is_none() => Some(match &self.settings {
                Loaded::Failed(problem) => Notice::new(Tone::Critical, problem.clone()).into_any_element(),
                _ => progress_ring("waiting", px(22.), cx).into_any_element(),
            }),
            None => Some(div().w_full().max_w(px(820.)).child(self.sources(3, cx)).into_any_element()),
        };
        let is_asking = self.adding.as_ref().is_some_and(|adding| adding.is_asking) || self.is_saving;
        page.child(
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
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .child(shine(glow::amber(), px(520.), 0.10))
                        .child(shine(glow::violet(), px(460.), 0.12)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .child(div().pb(px(16.)).child(Light::new("setup", px(60.)).working(is_asking)))
                        .child(div().text_title(&style).child(title))
                        .child(
                            div()
                                .text_body(&style)
                                .text_size(px(15.))
                                .text_center()
                                .text_color(c.text_secondary)
                                .child(words),
                        )
                        .rise("title", 0),
                )
                .children(below),
        )
    }
}

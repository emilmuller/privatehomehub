//! Connecting an AI: what has to be typed for it, whether it answers, and which of its models to use for what.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, SharedString, Subscription, Window, div, px};
use hub_app::{Account, Loaded, online};
use hub_client::protocol::ai::{AiOffer, AiPrice, AiProtocol, AiProvider};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Choice, Field, Icon, Link, Notice, Picked, Scrolls, StyledText, Tone,
    close_dialog, dialog_buttons, dialog_content, motion::Appears, open_dialog, progress_ring,
};
use hub_views::models::{self, Purpose};

use super::{
    OWN_COMPUTER, Place, Setup, explain,
    source::{LANGUAGES, SERVICES, Source},
};

/// How much a model can read at once, when nobody else says so.
const ROOMS: [u32; 5] = [16_000, 32_000, 64_000, 128_000, 256_000];

/// More models than this are searched and not listed in a menu.
const MANY: usize = 12;

const PURPOSES: [(Purpose, &str, &str); 3] = [
    (Purpose::Standin, "Fallback", "Used when the default model isn't available"),
    (Purpose::First, "Default", "The current default becomes a fallback"),
    (Purpose::Choice, "Optional", "Anyone can choose it above the chat"),
];

/// The same for a model that somebody brings for themselves.
const OWN_PURPOSES: [(Purpose, &str, &str); 2] = [
    (Purpose::First, "Default", "Answers you unless you choose another model"),
    (Purpose::Choice, "Optional", "You can choose it above the chat"),
];

/// What somebody is doing.
#[derive(Debug, Clone)]
enum Task {
    /// A service that the home does not use yet.
    Connect,
    /// Another model of one that it uses.
    AnotherModel(AiProvider),
    /// A new key or address for one that it uses.
    Renew(AiProvider),
}

pub(super) struct Adding {
    source: Source,
    task: Task,
    /// One of [`SERVICES`]. Something else comes after the last one.
    service: usize,
    language: usize,
    name: Entity<InputState>,
    address: Entity<InputState>,
    key: Entity<InputState>,
    model: Entity<InputState>,
    find: Entity<InputState>,
    is_asking: bool,
    problem: Option<SharedString>,
    /// Set once the provider answered.
    connected: Option<Connected>,
    _typed: Vec<Subscription>,
}

struct Connected {
    provider: AiProvider,
    offers: Vec<AiOffer>,
    models: Vec<AiOffer>,
    chosen: usize,
    room: usize,
    /// Whether somebody has to say how much the model can read.
    asks_room: bool,
    purpose: usize,
}

impl Adding {
    pub fn is_asking(&self) -> bool {
        self.is_asking
    }

    /// The service that somebody picked from the list of known ones.
    fn known_service(&self) -> Option<&'static super::source::Service> {
        SERVICES.get(self.service).filter(|_| self.source == Source::Other)
    }

    /// Where typing starts.
    fn first(&self) -> &Entity<InputState> {
        if self.needs_address() { &self.address } else { &self.key }
    }

    fn needs_address(&self) -> bool {
        match &self.task {
            Task::Connect => self.source == Source::Home || self.is_something_else(),
            Task::Renew(provider) => provider.address.is_some(),
            Task::AnotherModel(_) => false,
        }
    }

    fn is_something_else(&self) -> bool {
        self.source == Source::Other && self.known_service().is_none()
    }

    /// What was typed so far. None as long as something is missing.
    fn provider(&self, at_home: &[AiProvider], cx: &App) -> Option<AiProvider> {
        let typed =
            |field: &Entity<InputState>| Some(field.read(cx).value().trim().to_owned()).filter(|it| !it.is_empty());
        let key = typed(&self.key);
        let has_key = key.is_some();
        match &self.task {
            Task::AnotherModel(provider) => Some(provider.clone()),
            Task::Renew(provider) => {
                let address = match &provider.address {
                    Some(_) => Some(complete(&typed(&self.address)?)),
                    None => None,
                };
                // A key only ever goes to the address it was entered for.
                let keeps_key = provider.has_key && address == provider.address;
                let is_same = address == provider.address && !has_key;
                let provider = AiProvider { address, key, has_key: has_key || keeps_key, ..provider.clone() };
                Some(provider).filter(|_| !is_same)
            }
            Task::Connect => {
                let (name, protocol, address) = match (self.source, self.known_service()) {
                    (Source::Home, _) => {
                        let address = complete(&typed(&self.address)?);
                        let known = at_home.iter().find(|known| known.address.as_ref() == Some(&address));
                        let name = known.map_or_else(|| OWN_COMPUTER.to_owned(), |known| known.name.clone());
                        (name, self.source.protocol(), Some(address))
                    }
                    (Source::Other, Some(service)) => {
                        (service.name.to_owned(), self.source.protocol(), Some(service.address.to_owned()))
                    }
                    (Source::Other, None) => {
                        let address = complete(&typed(&self.address)?);
                        let host = address.split("://").nth(1).and_then(|rest| rest.split(['/', ':']).next());
                        let name = typed(&self.name).or(host.map(str::to_owned))?;
                        (name, LANGUAGES[self.language].0, Some(address))
                    }
                    _ => (self.source.name().to_owned(), self.source.protocol(), None),
                };
                let may_lack_key = self.source == Source::Home || self.is_something_else();
                Some(AiProvider { name, protocol, address, key, has_key, account: None })
                    .filter(|_| has_key || may_lack_key)
            }
        }
    }
}

impl Setup {
    pub(super) fn add(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        self.take_on(source, Task::Connect, window, cx);
    }

    pub(super) fn add_model(&mut self, provider: AiProvider, window: &mut Window, cx: &mut Context<Self>) {
        self.take_on(source_of(&provider), Task::AnotherModel(provider), window, cx);
    }

    pub(super) fn renew(&mut self, provider: AiProvider, window: &mut Window, cx: &mut Context<Self>) {
        self.take_on(source_of(&provider), Task::Renew(provider), window, cx);
    }

    /// The hub got into an account with a subscription. `is_new` says that somebody still has to choose a model of it.
    pub(super) fn signed_in(
        &mut self,
        provider: AiProvider,
        is_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.troubles.clear();
        if let Loaded::Ready(settings) = &mut self.settings
            && !settings.providers.iter().any(|known| known.name == provider.name)
        {
            settings.providers.push(provider.clone());
        }
        if is_new {
            self.begin(source_of(&provider), Task::AnotherModel(provider), window, cx);
        }
        cx.notify();
    }

    /// In a dialog over the settings, or as the next step where the first AI is still missing.
    fn take_on(&mut self, source: Source, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        if self.place == Place::Welcome {
            return self.begin(source, task, window, cx);
        }
        let title: SharedString = match (&task, source) {
            (Task::Connect, Source::Home) => "Connect local AI".into(),
            (Task::Connect, Source::Other) => "Connect a provider".into(),
            (Task::Connect, _) => format!("Connect {}", source.name()).into(),
            (Task::AnotherModel(_), _) => "Add another model".into(),
            (Task::Renew(provider), _) => provider.name.clone().into(),
        };
        let setup = cx.entity();
        let make = move |window: &mut Window, cx: &mut App| {
            let first = setup.update(cx, |setup, cx| {
                setup.begin(source, task, window, cx);
                setup.adding.as_ref().map(|adding| adding.first().focus_handle(cx))
            });
            let view = cx.new(|cx| AddingDialog::new(setup, window, cx));
            match first {
                Some(first) => Asked::focused(view, first),
                None => view.into(),
            }
        };
        // This is still busy with the click.
        window.defer(cx, move |window, cx| open_dialog(title, px(480.), make, window, cx));
    }

    fn begin(&mut self, source: Source, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        let at_home = self.at_home.first().filter(|_| source == Source::Home);
        let address = match &task {
            Task::Connect => at_home.and_then(|provider| provider.address.clone()),
            Task::Renew(provider) => provider.address.clone(),
            Task::AnotherModel(_) => None,
        };
        // Nothing to type, so nothing to press either.
        let is_known = match &task {
            Task::Connect => at_home.is_some(),
            Task::AnotherModel(_) => true,
            Task::Renew(_) => false,
        };
        let mut field = |placeholder: &'static str, value: String, is_secret: bool| {
            cx.new(|cx| InputState::new(window, cx).masked(is_secret).placeholder(placeholder).default_value(value))
        };
        let example =
            if source == Source::Home { "http://192.168.1.20:11434/v1" } else { "https://api.example.com/v1" };
        let name = field("Display name", String::new(), false);
        let address = field(example, address.unwrap_or_default(), false);
        let key = field("Paste your key", String::new(), true);
        let model = field("Model ID", String::new(), false);
        let find = field("Search models", String::new(), false);
        let typed = [&name, &address, &key, &model].map(|field| {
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
        let searched = cx.subscribe(&find, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let adding = Adding {
            source,
            task,
            service: 0,
            language: 0,
            name,
            address,
            key,
            model,
            find,
            is_asking: false,
            problem: None,
            connected: None,
            _typed: typed.into_iter().chain([searched]).collect(),
        };
        adding.first().update(cx, |first, cx| first.focus(window, cx));
        self.adding = Some(adding);
        if is_known {
            self.connect(cx);
        }
        cx.notify();
    }

    /// Asks the provider for its models, which shows whether everything is right.
    fn connect(&mut self, cx: &mut Context<Self>) {
        let Some(adding) = &self.adding else { return };
        let Some(provider) = adding.provider(&self.at_home, cx).filter(|_| !adding.is_asking) else { return };
        let named = adding.model.read(cx).value().trim().to_owned();
        let named = Some(named).filter(|name| !name.is_empty() && adding.is_something_else());
        let service_room = adding.known_service().and_then(|service| service.room);
        let ai = Account::session(cx).ai();
        let (asked, is_own) = (provider.clone(), self.place == Place::Own);
        let answer = online(cx, async move {
            match named {
                // Some services do not say what they have.
                Some(model) => {
                    Ok(vec![AiOffer { model, title: None, context_window: None, max_output: None, price: None }])
                }
                None if is_own => ai.own_models(&asked).await,
                None => ai.models(&asked).await,
            }
        });
        if let Some(adding) = &mut self.adding {
            adding.is_asking = true;
            adding.problem = None;
        }
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let problem = answer.as_ref().err().map(|error| explain(error, cx));
                let Some(adding) = &mut this.adding else { return };
                adding.is_asking = false;
                adding.problem = problem;
                match (answer, &adding.task) {
                    (Err(_), _) => {}
                    (Ok(_), Task::Renew(_)) => {
                        let change = |settings: &mut hub_client::protocol::ai::AiSettings| {
                            if let Some(known) = settings.providers.iter_mut().find(|known| known.name == provider.name)
                            {
                                *known = provider;
                            }
                        };
                        return this.change(change, cx);
                    }
                    (Ok(offers), _) => {
                        let models = models::to_talk(&provider, &offers);
                        if models.is_empty() {
                            adding.problem = Some("Connected, but no chat models are available.".into());
                        } else {
                            let chosen = models::best(provider.protocol, &models);
                            let says_nothing =
                                provider.protocol == AiProtocol::OpenAiChat || provider.address.is_some();
                            adding.connected = Some(Connected {
                                provider,
                                chosen,
                                room: service_room.map_or(1, |_| ROOMS.len() - 1),
                                asks_room: says_nothing && service_room.is_none(),
                                offers,
                                models,
                                purpose: 0,
                            });
                        }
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
        let Connected { provider, offers, models, chosen, room, purpose, .. } = connected;
        let Some(mut settings) = self.settings.ready().cloned() else { return };
        let Some(chosen) = models.get(*chosen) else { return };
        let is_said = chosen.context_window.is_some() || provider.protocol != AiProtocol::OpenAiChat;
        let room = (!is_said || connected.asks_room).then(|| ROOMS[*room]);
        let is_own = self.place == Place::Own;
        let purpose = if is_own { OWN_PURPOSES[*purpose].0 } else { PURPOSES[*purpose].0 };
        models::add(&mut settings, provider, offers, chosen, room, purpose);
        // Two programs can have the same name, and then the new one gets another.
        let added = settings.providers.last().map(|provider| (provider.name.clone(), chosen.model.clone()));
        self.save_and_use(settings, added.filter(|_| is_own && purpose == Purpose::First), cx);
    }

    /// One step back: from the models to what was typed, and from there to where the AI can come from.
    fn step_back(&mut self, cx: &mut Context<Self>) {
        self.problem = None;
        if let Some(adding) = &mut self.adding
            && (adding.connected.take().is_none() || !matches!(adding.task, Task::Connect))
        {
            self.adding = None;
        }
        cx.notify();
    }

    pub(super) fn adding(&self, adding: &Adding, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let title = match (&adding.task, adding.source) {
            (Task::Renew(provider) | Task::AnotherModel(provider), _) => provider.name.clone(),
            (_, Source::Home) => "Local AI".into(),
            (_, source) => source.name().into(),
        };
        let card = Card::new().child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    Button::icon_only("back", Icon::Back, "Back")
                        .on_click(cx.listener(|this, _, _, cx| this.step_back(cx))),
                )
                .child(div().flex_1().text_subtitle(&style).child(title))
                .child(adding.source.icon().size(px(20.)).text_color(c.accent_text)),
        );
        let (content, next) = self.step(adding, cx);
        card.child(content).child(next.large().wide()).into_any_element()
    }

    /// What has to be typed or chosen now, and the button that goes on. What was typed has done its job once there is an
    /// answer.
    fn step(&self, adding: &Adding, cx: &Context<Self>) -> (AnyElement, Button) {
        match &adding.connected {
            Some(connected) => {
                let add = Button::new("use", "Add model").primary().busy(self.is_saving);
                let add = add.on_click(cx.listener(|this, _, _, cx| this.finish(cx)));
                (self.connected(adding, connected, cx).into_any_element(), add)
            }
            // There is nothing to type, only an answer to wait for.
            None if matches!(adding.task, Task::AnotherModel(_)) => {
                let retry = cx.listener(|this, _, _, cx| this.connect(cx));
                let next = match &adding.problem {
                    Some(_) => Button::new("connect", "Try again").primary().on_click(retry),
                    None => Button::new("use", "Add model").primary().busy(true),
                };
                let problem = adding.problem.clone().map(|problem| Notice::new(Tone::Critical, problem));
                let ring = problem.is_none().then(|| progress_ring("models", px(22.), cx));
                // About as high as what comes instead.
                let waiting = div().min_h(px(150.)).flex().flex_col().justify_center().children(problem).children(ring);
                (waiting.into_any_element(), next)
            }
            None => {
                let is_new = matches!(adding.task, Task::Connect);
                let connect = Button::new("connect", if is_new { "Connect" } else { "Save" })
                    .primary()
                    .busy(adding.is_asking || self.is_saving)
                    .disabled(adding.provider(&self.at_home, cx).is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.connect(cx)));
                (self.typing(adding, cx).into_any_element(), connect)
            }
        }
    }

    /// Everything the hub needs to know before it can ask.
    fn typing(&self, adding: &Adding, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let set = |change: fn(&mut Adding, usize)| {
            let this = cx.weak_entity();
            move |index: usize, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(adding) = &mut this.adding {
                        change(adding, index);
                        adding.problem = None;
                    }
                    cx.notify();
                });
            }
        };
        let is_new = matches!(adding.task, Task::Connect);
        let service = (is_new && adding.source == Source::Other).then(|| {
            let names = SERVICES.iter().map(|service| service.name).chain(["Other"]);
            Choice::new("service", names.map(Picked::from).collect(), Some(adding.service))
                .label("Provider")
                .on_pick(set(|adding, index| adding.service = index))
        });
        let is_free = is_new && adding.is_something_else();
        let name = is_free.then(|| Field::new(&adding.name, "Name").hint("Shown in your list of providers."));
        let address = adding.needs_address().then(|| {
            let hint = match (adding.source, self.at_home.first()) {
                (Source::Home, Some(found)) if is_new => {
                    format!("{} was found on your hub's computer.", found.name)
                }
                (Source::Home, _) => "The address of Ollama, LM Studio, llama.cpp or a similar program.".into(),
                _ => "Usually ends in /v1.".into(),
            };
            Field::new(&adding.address, "Base URL").hint(hint)
        });
        let language = is_free.then(|| {
            let options = LANGUAGES.iter().map(|(_, name, about)| Picked::from(*name).note(*about)).collect();
            Choice::new("language", options, Some(adding.language))
                .label("API format")
                .on_pick(set(|adding, index| adding.language = index))
        });
        let model = is_free.then(|| {
            Field::new(&adding.model, "Model ID").hint("Only needed if the provider doesn't list its models.")
        });
        let had_key = matches!(&adding.task, Task::Renew(provider) if provider.has_key);
        let key_hint = match (&adding.task, adding.source) {
            _ if had_key && adding.needs_address() => "Enter the key again if you change the address.",
            (_, Source::Home) => "Only if the program requires one.",
            _ if is_free => "Most providers need one. It's stored on your hub.",
            _ => "Stored on your hub. No one else can see it, including the assistant.",
        };
        let key_name = if had_key { "New API key" } else { "API key" };
        let key = Field::new(&adding.key, key_name).password().hint(key_hint).error(adding.problem.clone());
        let page = adding.source.keys().or(adding.known_service().map(|service| service.keys));
        let link = page.map(|page| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().text_body(&style).text_color(c.text_secondary).child("Don't have a key?"))
                .child(Link::new("keys", "Get one", move |_, _, cx| cx.open_url(page)))
        });
        // Anthropic does not allow it, and many people who have one would look for it here.
        let plans = (adding.source == Source::Claude).then(|| {
            let words = "Claude subscriptions, such as Pro and Max, can't be used in other apps.";
            div().text_caption(&style).child(words)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(service)
            .children(name)
            .children(address)
            .children(language)
            .child(div().flex().flex_col().items_start().gap(px(8.)).child(key).children(link).children(plans))
            .children(model)
    }

    /// It answered: which model, and what for.
    fn connected(&self, adding: &Adding, connected: &Connected, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let pick = |change: fn(&mut Connected, usize)| {
            let this = cx.weak_entity();
            move |index: usize, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(connected) = this.adding.as_mut().and_then(|adding| adding.connected.as_mut()) {
                        change(connected, index);
                    }
                    cx.notify();
                });
            }
        };
        let models = match connected.models.len() > MANY {
            true => self.finder(adding, connected, cx).into_any_element(),
            false => {
                let names = connected.models.iter().map(|offer| models::title(offer).into()).collect();
                Choice::new("model", names, Some(connected.chosen))
                    .label("Model")
                    .on_pick(pick(|connected, index| connected.chosen = index))
                    .into_any_element()
            }
        };
        let is_unknown = connected.models.get(connected.chosen).is_some_and(|offer| offer.context_window.is_none());
        let room = (is_unknown && connected.asks_room).then(|| {
            let rooms = ROOMS.map(|room| format!("{} pages", room / 500).into());
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    Choice::new("room", rooms.into(), Some(connected.room))
                        .label("Context window")
                        .on_pick(pick(|connected, index| connected.room = index)),
                )
                .child(div().text_caption(&style).child(match adding.source {
                    Source::Home => {
                        format!("Set the context length in the program to at least {} tokens.", ROOMS[connected.room])
                    }
                    _ => format!("{} tokens", ROOMS[connected.room]),
                }))
        });
        let is_own = self.place == Place::Own;
        let has_others = is_own || self.settings.ready().is_some_and(|settings| !settings.models.is_empty());
        let purpose = has_others.then(|| {
            let purposes = if is_own { OWN_PURPOSES.as_slice() } else { PURPOSES.as_slice() };
            let options = purposes.iter().map(|(_, name, about)| Picked::from(*name).note(*about)).collect();
            Choice::new("purpose", options, Some(connected.purpose))
                .label("Use as")
                .on_pick(pick(|connected, index| connected.purpose = index))
        });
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
                    .text_color(c.text_secondary)
                    .child(Icon::Success.size(px(16.)))
                    .child(div().flex_1().min_w_0().child(match (&connected.provider.address, adding.source) {
                        (Some(address), Source::Home) => {
                            format!("Connected to {} at {address}", connected.provider.name)
                        }
                        (Some(_), _) if connected.provider.key.is_none() => {
                            format!("Connected to {}", connected.provider.name)
                        }
                        _ => format!("Connected to {}", connected.provider.name),
                    })),
            )
            .child(models)
            .children(room)
            .children(purpose)
            .appears("connected")
    }

    /// For services with hundreds of models.
    fn finder(&self, adding: &Adding, connected: &Connected, cx: &Context<Self>) -> impl IntoElement + use<> {
        const MOST: usize = 60;
        let style = cx.style();
        let c = &style.colors;
        let wanted = adding.find.read(cx).value().to_lowercase();
        let words: Vec<_> = wanted.split_whitespace().collect();
        let fits = |offer: &AiOffer| {
            let name = format!("{} {}", models::title(offer), offer.model).to_lowercase();
            words.iter().all(|word| name.contains(word))
        };
        let found = connected.models.iter().enumerate().filter(|(_, offer)| fits(offer)).take(MOST);
        let rows: Vec<_> = found
            .map(|(index, offer)| {
                let is_chosen = index == connected.chosen;
                let about = [offer.context_window.map(|room| format!("{} pages", room / 500)), offer.price.map(price)];
                let about = about.into_iter().flatten().collect::<Vec<_>>().join(" · ");
                div()
                    .id(("offer", index))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(style.metrics.control_radius)
                    .cursor_pointer()
                    .when(is_chosen, |this| this.bg(c.selected))
                    .when(!is_chosen, |this| this.hover(|this| this.bg(c.subtle_hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(connected) = this.adding.as_mut().and_then(|adding| adding.connected.as_mut()) {
                            connected.chosen = index;
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).truncate().child(models::title(offer)))
                            .children((!about.is_empty()).then(|| div().text_caption(&style).truncate().child(about))),
                    )
                    .children(is_chosen.then(|| Icon::Check.size(px(16.)).text_color(c.accent_text)))
            })
            .collect();
        let nothing = rows.is_empty().then(|| {
            div().p(px(10.)).text_body(&style).text_color(c.text_secondary).child("No model matches your search.")
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                Field::new(&adding.find, format!("Choose from {} models", connected.models.len())).icon(Icon::Search),
            )
            // As high as before when there is less to show, so that nothing below moves while somebody types.
            .child(div().id("offers").h(px(264.)).scrolls().flex().flex_col().children(rows).children(nothing))
    }
}

/// The same over the settings, which stay as they are behind it.
pub(super) struct AddingDialog(Entity<Setup>);

impl AddingDialog {
    pub fn new(setup: Entity<Setup>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&setup, window, |_, setup, window, cx| {
            // It is done.
            if setup.read(cx).adding.is_none() {
                close_dialog(window, cx);
            }
            cx.notify();
        })
        .detach();
        cx.on_release(|this, cx| this.0.update(cx, |setup, _| (setup.adding, setup.problem) = (None, None))).detach();
        Self(setup)
    }
}

impl Render for AddingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = self.0.update(cx, |setup, cx| {
            let adding = setup.adding.as_ref()?;
            // From the models back to what was typed for them.
            let back = (adding.connected.is_some() && matches!(adding.task, Task::Connect)).then(|| {
                let back = Button::new("back", "Back").on_click(cx.listener(|this, _, _, cx| this.step_back(cx)));
                back.into_any_element()
            });
            Some((setup.step(adding, cx), back, setup.trouble().into_any_element()))
        });
        let Some(((content, next), back, trouble)) = drawn else { return div() };
        let content = div().flex().flex_col().gap(px(16.)).child(content).child(trouble);
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(dialog_content(content, window, cx))
            .child(dialog_buttons(next, cancel, back, cx))
    }
}

/// What a million tokens cost.
pub(super) fn price(price: AiPrice) -> String {
    if price.output == 0. && price.input == 0. {
        return "Free".into();
    }
    format!("${} input, ${} output per million tokens", short(price.input), short(price.output))
}

/// Without zeros that say nothing.
pub(super) fn short(dollars: f64) -> String {
    let text = format!("{dollars:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn source_of(provider: &AiProvider) -> Source {
    match (provider.protocol, &provider.address) {
        (AiProtocol::Claude, None) => Source::Claude,
        (AiProtocol::OpenAi, None) => Source::OpenAi,
        (_, Some(address)) if address.starts_with("http://") => Source::Home,
        _ => Source::Other,
    }
}

/// People leave out the parts of an address that are always the same.
fn complete(address: &str) -> String {
    let address = address.trim_end_matches('/');
    let address = if address.contains("://") { address.to_owned() } else { format!("http://{address}") };
    let has_path = address.split_once("://").is_some_and(|(_, rest)| rest.contains('/'));
    if has_path { address } else { format!("{address}/v1") }
}

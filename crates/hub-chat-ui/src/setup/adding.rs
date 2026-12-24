//! Connecting an AI: what has to be typed for it, whether it answers, and which of its models to use for what.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Subscription, Window, div, px};
use hub_app::{Account, online};
use hub_client::protocol::ai::{AiOffer, AiPrice, AiProtocol, AiProvider};
use hub_ui::{ActiveStyle, Button, Card, Choice, Field, Icon, Link, Picked, StyledText, motion::Rise};

use super::{
    Setup, explain,
    source::{LANGUAGES, SERVICES, Source},
};
use crate::offers::{self, Purpose};

/// How much a model can read at once, when nobody else says so.
const ROOMS: [u32; 5] = [16_000, 32_000, 64_000, 128_000, 256_000];

/// More models than this are searched and not listed in a menu.
const MANY: usize = 12;

const PURPOSES: [(Purpose, &str, &str); 3] = [
    (Purpose::Standin, "Step in when others don't answer", "You see in the answer when it did"),
    (Purpose::First, "Answer first", "The one that did so far steps in for it"),
    (Purpose::Choice, "Be there to pick", "Everybody can pick it above the chat"),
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
                        let name = known.map_or_else(|| "Your own computer".to_owned(), |known| known.name.clone());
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
                Some(AiProvider { name, protocol, address, key, has_key }).filter(|_| has_key || may_lack_key)
            }
        }
    }
}

impl Setup {
    pub(super) fn add(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.at_home.first().and_then(|provider| provider.address.clone());
        let found = found.filter(|_| source == Source::Home);
        self.begin(source, Task::Connect, found, window, cx);
        if source == Source::Home && !self.at_home.is_empty() {
            // Nothing to type, so nothing to press either.
            self.connect(cx);
        }
    }

    pub(super) fn add_model(&mut self, provider: AiProvider, window: &mut Window, cx: &mut Context<Self>) {
        self.begin(source_of(&provider), Task::AnotherModel(provider), None, window, cx);
        self.connect(cx);
    }

    pub(super) fn renew(&mut self, provider: AiProvider, window: &mut Window, cx: &mut Context<Self>) {
        let address = provider.address.clone();
        self.begin(source_of(&provider), Task::Renew(provider), address, window, cx);
    }

    fn begin(
        &mut self,
        source: Source,
        task: Task,
        address: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut field = |placeholder: &'static str, value: String, is_secret: bool| {
            cx.new(|cx| InputState::new(window, cx).masked(is_secret).placeholder(placeholder).default_value(value))
        };
        let example =
            if source == Source::Home { "http://192.168.1.20:11434/v1" } else { "https://api.example.com/v1" };
        let name = field("What you call it", String::new(), false);
        let address = field(example, address.unwrap_or_default(), false);
        let key = field("Paste it here", String::new(), true);
        let model = field("As the service writes it", String::new(), false);
        let find = field("Find a model", String::new(), false);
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
        let first = if adding.needs_address() { &adding.address } else { &adding.key };
        first.update(cx, |first, cx| first.focus(window, cx));
        self.adding = Some(adding);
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
        let asked = provider.clone();
        let answer = online(cx, async move {
            match named {
                // Some services do not say what they have.
                Some(model) => {
                    Ok(vec![AiOffer { model, title: None, context_window: None, max_output: None, price: None }])
                }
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
                        let models = offers::to_talk(provider.protocol, &offers);
                        if models.is_empty() {
                            adding.problem = Some("It answered, but it has no model to talk to.".into());
                        } else {
                            let chosen = offers::best(provider.protocol, &models);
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
        offers::add(&mut settings, provider, offers, chosen, room, PURPOSES[*purpose].0);
        self.save(settings, cx);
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
            (_, Source::Home) => "An AI at home".into(),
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
        // What was typed has done its job once there is an answer.
        match &adding.connected {
            Some(connected) => card.child(self.connected(adding, connected, cx)).into_any_element(),
            None => card.child(self.typing(adding, cx)).into_any_element(),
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
            let names = SERVICES.iter().map(|service| service.name).chain(["Something else"]);
            Choice::new("service", names.map(Picked::from).collect(), Some(adding.service))
                .label("Which one")
                .on_pick(set(|adding, index| adding.service = index))
        });
        let is_free = is_new && adding.is_something_else();
        let name = is_free.then(|| Field::new(&adding.name, "Name").hint("So that you recognise it here."));
        let address = adding.needs_address().then(|| {
            let hint = match (adding.source, self.at_home.first()) {
                (Source::Home, Some(found)) if is_new => {
                    format!("{} answers here, on the computer your hub runs on.", found.name)
                }
                (Source::Home, _) => "Of a program that runs models, such as Ollama, LM Studio or llama.cpp.".into(),
                _ => "Its manual calls this the base URL. It often ends in /v1.".into(),
            };
            Field::new(&adding.address, "Address").hint(hint)
        });
        let language = is_free.then(|| {
            let options = LANGUAGES.iter().map(|(_, name, about)| Picked::from(*name).note(*about)).collect();
            Choice::new("language", options, Some(adding.language))
                .label("What it speaks")
                .on_pick(set(|adding, index| adding.language = index))
        });
        let model = is_free
            .then(|| Field::new(&adding.model, "Model").hint("Only if the service does not say which ones it has."));
        let had_key = matches!(&adding.task, Task::Renew(provider) if provider.has_key);
        let key_hint = match (&adding.task, adding.source) {
            _ if had_key && adding.needs_address() => "At another address it has to be entered again.",
            (_, Source::Home) => "Only if the program asks for one.",
            _ if is_free => "Most services need one. It stays on your hub.",
            _ => "It stays on your hub. Nobody at home can see it, and neither can the AI.",
        };
        let key_name = if had_key { "New key" } else { "Your key" };
        let key = Field::new(&adding.key, key_name).password().hint(key_hint).error(adding.problem.clone());
        let page = adding.source.keys().or(adding.known_service().map(|service| service.keys));
        let link = page.map(|page| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().text_body(&style).text_color(c.text_secondary).child("No key yet?"))
                .child(Link::new("keys", "Make one here", move |_, _, cx| cx.open_url(page)))
        });
        let is_missing = adding.provider(&self.at_home, cx).is_none();
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .children(service)
            .children(name)
            .children(address)
            .children(language)
            .child(div().flex().flex_col().items_start().gap(px(8.)).child(key).children(link))
            .children(model)
            .child(
                Button::new("connect", if is_new { "Connect" } else { "Try it and save" })
                    .primary()
                    .large()
                    .wide()
                    .busy(adding.is_asking || self.is_saving)
                    .disabled(is_missing)
                    .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
            )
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
                let names = connected.models.iter().map(|offer| offers::title(offer).into()).collect();
                Choice::new("model", names, Some(connected.chosen))
                    .label("Which one")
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
                        .label("How much it can read at once")
                        .on_pick(pick(|connected, index| connected.room = index)),
                )
                .child(div().text_caption(&style).child(match adding.source {
                    Source::Home => {
                        format!("The program has to be set to a context of at least {} tokens.", ROOMS[connected.room])
                    }
                    _ => format!("Its manual calls this the context, here {} tokens.", ROOMS[connected.room]),
                }))
        });
        let has_others = self.settings.ready().is_some_and(|settings| !settings.models.is_empty());
        let purpose = has_others.then(|| {
            let options = PURPOSES.iter().map(|(_, name, about)| Picked::from(*name).note(*about)).collect();
            Choice::new("purpose", options, Some(connected.purpose))
                .label("It should")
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
                        (Some(address), Source::Home) => format!("{} answers at {address}", connected.provider.name),
                        (Some(_), _) if connected.provider.key.is_none() => {
                            format!("{} answers", connected.provider.name)
                        }
                        _ => format!("{} knows your key", connected.provider.name),
                    })),
            )
            .child(models)
            .children(room)
            .children(purpose)
            .child(
                Button::new("use", "Use it")
                    .primary()
                    .large()
                    .wide()
                    .busy(self.is_saving)
                    .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
            )
            .rise("connected", 0)
    }

    /// For services with hundreds of models.
    fn finder(&self, adding: &Adding, connected: &Connected, cx: &Context<Self>) -> impl IntoElement + use<> {
        const MOST: usize = 60;
        let style = cx.style();
        let c = &style.colors;
        let wanted = adding.find.read(cx).value().to_lowercase();
        let words: Vec<_> = wanted.split_whitespace().collect();
        let fits = |offer: &AiOffer| {
            let name = format!("{} {}", offers::title(offer), offer.model).to_lowercase();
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
                            .child(div().text_body(&style).truncate().child(offers::title(offer)))
                            .children((!about.is_empty()).then(|| div().text_caption(&style).truncate().child(about))),
                    )
                    .children(is_chosen.then(|| Icon::Check.size(px(16.)).text_color(c.accent_text)))
            })
            .collect();
        let nothing = rows.is_empty().then(|| {
            div().p(px(10.)).text_body(&style).text_color(c.text_secondary).child("There is no model with this name.")
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                Field::new(&adding.find, format!("Which of its {} models", connected.models.len())).icon(Icon::Search),
            )
            // As high as before when there is less to show, so that nothing below moves while somebody types.
            .child(
                div().id("offers").h(px(264.)).overflow_y_scroll().flex().flex_col().children(rows).children(nothing),
            )
    }
}

/// What a million tokens cost.
pub(super) fn price(price: AiPrice) -> String {
    if price.output == 0. && price.input == 0. {
        return "Free".into();
    }
    format!("${} to read and ${} to write a million tokens", short(price.input), short(price.output))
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

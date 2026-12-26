//! The models of the home, what each of them is for, and who steps in when one does not answer.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Subscription, Window, div, px};
use hub_client::protocol::ai::{Absence, AiEffort, AiModel, AiPrice, AiSettings, AiTrouble};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Card, Choice, Field, Icon, Picked, StyledText, in_order, menu, row, smooth,
};
use hub_views::models;

use super::{Place, Setup, adding::short, heading, services::runs_at_home};

const EFFORTS: [(AiEffort, &str, &str); 4] = [
    (AiEffort::Low, "Low", "Fastest and cheapest"),
    (AiEffort::Medium, "Medium", "Good for most things"),
    (AiEffort::High, "High", "Better at hard tasks, but slower"),
    (AiEffort::Highest, "Max", "Slowest and most expensive"),
];

/// How many tokens a model may get to read at once.
const ROOMS: [u32; 7] = [16_000, 32_000, 64_000, 128_000, 200_000, 300_000, 1_000_000];

/// What somebody looks at more closely, by its name.
pub(super) struct Details {
    model: String,
    /// In dollars for a million tokens.
    input: Entity<InputState>,
    output: Entity<InputState>,
    _typed: [Subscription; 2],
}

/// What is wrong with this model or with everything its provider has.
fn trouble<'a>(model: &AiModel, troubles: &'a [AiTrouble]) -> Option<&'a AiTrouble> {
    troubles.iter().find(|trouble| match &trouble.provider {
        Some(provider) => *provider == model.provider,
        None => trouble.model == model.name,
    })
}

pub(super) fn in_words(why: Absence) -> &'static str {
    match why {
        Absence::Unreachable | Absence::Failed => "isn't responding",
        Absence::NoCredit => "is out of credit",
        Absence::PlanUsedUp => "has reached its usage limit",
        Absence::KeyRefused => "rejected the API key",
        Absence::SignedOut => "needs you to sign in again",
        Absence::LimitReached => "is paused until next month because you've reached the limit",
    }
}

impl Setup {
    pub(super) fn models(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let small = settings.small_model.as_deref();
        let is_own = self.place == Place::Own;
        let is_only = settings.models.len() == 1;
        let rows = settings.models.iter().enumerate().map(|(index, model)| {
            let mut jobs = Vec::new();
            if index == 0 && !is_own {
                jobs.push("Default model.");
            }
            if !is_own && (small == Some(&model.name) || (small.is_none() && index == 0)) {
                jobs.push("Used for small tasks, such as titles.");
            }
            let mut about = match jobs.is_empty() {
                true => model.provider.clone(),
                false => format!("{}. {}", model.provider, jobs.join(" ")),
            };
            if let Some(trouble) = trouble(model, &self.troubles) {
                let who = trouble.provider.as_ref().unwrap_or(&model.name);
                about = format!("{who} {}. {about}", in_words(trouble.why));
            }
            let actions = [
                (index > 0 && !is_own).then_some((Icon::Check, "Make default", 0)),
                (small != Some(&model.name) && !is_only && !is_own).then_some((Icon::Clock, "Use for small tasks", 1)),
                Some((Icon::Delete, "Remove", 2)),
            ];
            let actions: Vec<_> = actions.into_iter().flatten().collect();
            let options = actions.iter().map(|(icon, words, _)| Picked::from(*words).icon(*icon)).collect();
            let this = cx.weak_entity();
            let name = model.name.clone();
            let more = menu(
                ("more", index),
                Button::icon_only(("more", index), Icon::More, format!("More options for {name}")),
                Anchor::TopRight,
                options,
                move |picked, _, cx| {
                    let (action, name) = (actions.get(picked).map(|action| action.2), name.clone());
                    let _ = this.update(cx, |this, cx| {
                        let change = |settings: &mut AiSettings| match action {
                            Some(0) => settings.models.sort_by_key(|model| model.name != name),
                            Some(1) => settings.small_model = Some(name),
                            _ => models::remove(settings, &name),
                        };
                        this.change(change, cx);
                    });
                },
            );
            let is_open = self.details.as_ref().is_some_and(|details| details.model == model.name);
            let name = model.name.clone();
            let look = Button::arrow_only(("details", index), is_open, format!("Details for {name}"))
                .on_click(cx.listener(move |this, _, window, cx| this.look_at(&name, window, cx)));
            let front = AssistantIcon::new(("model", index), px(26.));
            let details = self.details.as_ref().filter(|_| is_open).map(|details| self.details(details, model, cx));
            let whole = div()
                .child(row(
                    front,
                    model.name.clone(),
                    about,
                    vec![div().flex().gap(px(4.)).child(look).child(more).into_any_element()],
                    index == 0,
                    cx,
                ))
                .child(smooth(("model-details", index)).children(details));
            (model.name.clone(), whole)
        });
        Card::new().flush().child(in_order("models", px(0.), rows))
    }

    fn look_at(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.details.take_if(|details| details.model == name).is_some() {
            return;
        }
        let model = self.settings.ready().and_then(|settings| settings.models.iter().find(|model| model.name == name));
        let price = model.and_then(|model| model.price);
        let mut field = |dollars: Option<f64>| {
            let value = dollars.map(short).unwrap_or_default();
            cx.new(|cx| InputState::new(window, cx).placeholder("Default").default_value(value))
        };
        let (input, output) = (field(price.map(|price| price.input)), field(price.map(|price| price.output)));
        let typed = [&input, &output].map(|field| {
            cx.subscribe(field, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.set_price(cx);
                }
            })
        });
        self.details = Some(Details { model: name.into(), input, output, _typed: typed });
    }

    /// Both prices are needed, and without them the hub goes by what it knows.
    fn set_price(&mut self, cx: &mut Context<Self>) {
        let Some(details) = &self.details else { return };
        let dollars = |field: &Entity<InputState>| {
            let typed = field.read(cx).value().trim().trim_start_matches('$').replace(',', ".");
            typed.parse::<f64>().ok().filter(|dollars| dollars.is_finite() && *dollars >= 0.)
        };
        let price = dollars(&details.input).zip(dollars(&details.output));
        let name = details.model.clone();
        let known = |settings: &AiSettings| settings.models.iter().position(|model| model.name == name);
        let Some((settings, place)) = self.settings.ready().and_then(|all| Some((all, known(all)?))) else { return };
        let now = settings.models[place].price;
        let price = price.map(|(input, output)| {
            // What is remembered usually costs a tenth.
            let cached = now.filter(|now| now.input == input).map_or(input / 10., |now| now.cached);
            AiPrice { input, cached, output }
        });
        if price != now {
            self.change(|settings| settings.models[place].price = price, cx);
        }
    }

    /// For people who like to decide everything themselves.
    fn details(&self, details: &Details, model: &AiModel, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let set = |change: fn(&mut AiModel, usize)| {
            let (this, name) = (cx.weak_entity(), model.name.clone());
            move |index: usize, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    let change = |settings: &mut AiSettings| {
                        settings.models.iter_mut().filter(|model| model.name == name).for_each(|it| change(it, index));
                    };
                    this.change(change, cx);
                });
            }
        };
        let effort = EFFORTS.iter().position(|(effort, ..)| *effort == model.effort);
        let efforts = EFFORTS.iter().map(|(_, name, about)| Picked::from(*name).note(*about)).collect();
        let room = ROOMS.iter().rposition(|room| *room <= model.context_window);
        let rooms =
            ROOMS.iter().map(|room| Picked::from(format!("{} pages", room / 500)).note(format!("{} tokens", room)));
        let provider =
            self.settings.ready().and_then(|all| all.providers.iter().find(|one| one.name == model.provider));
        let costs_something = model.price.is_some() || provider.is_none_or(|provider| !runs_at_home(provider));
        let half = || div().flex_1().min_w(px(220.));
        let text = |words: SharedString| div().text_caption(&style).child(words);
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(16.))
            .pt(px(4.))
            .pb(px(18.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(16.))
                    .child(
                        half().child(
                            Choice::new("effort", efforts, effort)
                                .label("Thinking")
                                .on_pick(set(|model, index| model.effort = EFFORTS[index].0)),
                        ),
                    )
                    .child(half().child(Choice::new("reads", rooms.collect(), room).label("Context window").on_pick(
                        set(|model, index| {
                            model.context_window = ROOMS[index];
                            model.max_output = model.max_output.min(ROOMS[index] / 4);
                        }),
                    ))),
            )
            .when(costs_something, |all| {
                all.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(16.))
                        .child(half().child(Field::new(&details.input, "Input price ($ per million tokens)")))
                        .child(half().child(Field::new(&details.output, "Output price ($ per million tokens)"))),
                )
            })
            .child(text(format!("Model ID at {}: {}", model.provider, model.model).into()))
            .into_any_element()
    }

    /// Who steps in, in their order.
    pub(super) fn standins(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let count = settings.standins.len();
        let rows = settings.standins.iter().enumerate().map(|(place, name)| {
            let from = settings.models.iter().find(|model| model.name == *name);
            let from = from.map_or_else(String::new, |model| model.provider.clone());
            let number = div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded_full()
                .bg(c.selected)
                .text_label(&style)
                .text_color(c.accent_text)
                .child((place + 1).to_string());
            let act = |id: &'static str, icon: Icon, words: String, act: fn(&mut Vec<String>, usize)| {
                Button::icon_only((id, place), icon, words).on_click(cx.listener(move |this, _, _, cx| {
                    this.change(|settings| act(&mut settings.standins, place), cx);
                }))
            };
            let actions = div()
                .flex()
                .gap(px(4.))
                .child(
                    act("earlier", Icon::Up, format!("Move {name} up"), |all, place| all.swap(place, place - 1))
                        .disabled(place == 0),
                )
                .child(
                    act("later", Icon::ChevronDown, format!("Move {name} down"), |all, place| {
                        all.swap(place, place + 1);
                    })
                    .disabled(place + 1 == count),
                )
                .child(act("never", Icon::Close, format!("Remove {name}"), |all, place| {
                    all.remove(place);
                }));
            row(number, name.clone(), from, vec![actions.into_any_element()], place == 0, cx)
        });
        let others: Vec<String> = settings
            .models
            .iter()
            .map(|model| model.name.clone())
            .filter(|name| !settings.standins.contains(name))
            .collect();
        let add = (!others.is_empty()).then(|| {
            let this = cx.weak_entity();
            let options = others.iter().map(|name| Picked::from(name.clone())).collect();
            let trigger = Button::new("add-standin", "Add a model").icon(Icon::Add).opens_menu();
            menu("add-standin", trigger, Anchor::TopLeft, options, move |picked, _, cx| {
                let Some(name) = others.get(picked).cloned() else { return };
                let _ = this.update(cx, |this, cx| this.change(|settings| settings.standins.push(name), cx));
            })
        });
        let nobody =
            (count == 0).then(|| {
                div().px(px(16.)).pt(px(14.)).text_body(&style).text_color(c.text_secondary).child(
                    "No fallback. If the model isn't available, the assistant retries a few times and then stops.",
                )
            });
        let at_home = "Chats with a local model only fall back to other local models, unless you allow it in the chat.";
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(heading(
                "Fallback models",
                "Used in this order when a model isn't available or is out of credit. The reply shows which model \
                 wrote it.",
                cx,
            ))
            .child(
                Card::new().flush().child(smooth("standins").children(nobody).children(rows)).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(14.))
                        .px(px(16.))
                        .py(px(12.))
                        .children(add)
                        .child(div().flex_1().min_w(px(260.)).text_caption(&style).child(at_home)),
                ),
            )
    }
}

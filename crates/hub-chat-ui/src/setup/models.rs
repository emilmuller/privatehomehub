//! The models of the home, what each of them is for, and who steps in when one does not answer.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, DragMoveEvent, Entity, SharedString, Subscription, Window, WindowId, div, px,
};
use hub_app::{Loaded, MODEL_RANKING};
use hub_client::protocol::ai::{AiModel, AiPrice, AiSettings, AiUse, AiUseNow, ChosenBy};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, CARD_EDGE, Card, Choice, Field, FormGroup, Icon, LineAbove, OnGlass, Picked,
    StyledText, form_row, glass, high, in_order, menu, note_width, row, section, section_with, smooth,
};
use hub_views::models::{
    self, EFFORTS,
    costs::short,
    sources::runs_at_home,
    troubles::{in_words, trouble},
};

use super::{Place, Setup};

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

/// A model on its way to another place in the ranking.
struct Dragged {
    name: SharedString,
    /// Where that began. Every window draws what is dragged, but it belongs in this list.
    window: Option<WindowId>,
}

/// What the menu of a model does.
#[derive(Clone, Copy)]
enum Does {
    Up,
    Down,
    Default,
    Small,
    Remove,
}

/// The place of a model in the ranking. The first one stands out.
fn place_sign(place: usize, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let (ground, ink) = if place == 0 { (c.accent_ground, c.on_accent) } else { (c.selected, c.accent_text) };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded_full()
        .bg(ground)
        .text_label(&style)
        .text_color(ink)
        .child((place + 1).to_string())
}

impl Setup {
    /// All models, the best one first.
    pub(super) fn ranking(&self, settings: &AiSettings, cx: &Context<Self>) -> AnyElement {
        // What is above the list waits until a dragged model is let go, or else the rows would move away from under it.
        let is_own_order = models::is_own_order(settings);
        let settings = self.dragged.as_ref().map_or(settings, |(_, settings)| settings);
        // A hub that is older than this app has no ranking.
        if settings.models.len() < 2 || settings.ranking.is_none() {
            return self.models(settings, false, cx).into_any_element();
        }
        let words = match is_own_order {
            true => "Best first. Drag to reorder.",
            false => "Best first, suggested by independent tests, size and price. Drag to reorder.",
        };
        let reset =
            Button::new("reset-ranking", "Reset order").icon(Icon::Undo).on_click(cx.listener(|this, _, _, cx| {
                this.change_at_once(|settings| settings.ranking = Some(settings.suggested.clone()), cx);
            }));
        let builds = self.for_home(AiUse::Building).filter(|now| now.chosen_by == ChosenBy::Ranking);
        let builds = builds.and_then(|now| now.model.as_ref());
        let best = models::ranked(settings).first().map(|model| model.name.clone()).unwrap_or_default();
        let about = match self.place {
            Place::Own => "When your default model is one of these, the best one writes the automations and pages that you \
                           ask for."
                .into(),
            _ if builds.is_some_and(|builds| builds.at_home && builds.name != best) => format!(
                "Your default model runs at home, so automations, pages and plugins are written by the best model that also \
                 runs at home. To use {best} for them, choose it below."
            ),
            _ => "The best model writes automations, pages and plugins. For that, it also gets the chat where you ask for \
                  one. The default model does everything else, unless you choose another one below."
                .to_owned(),
        };
        let style = cx.style();
        section_with(MODEL_RANKING, words, is_own_order.then_some(reset), cx)
            .child(self.models(settings, true, cx))
            .child(div().px(CARD_EDGE).text_caption(&style).max_w(note_width(&style)).child(about))
            .into_any_element()
    }

    /// Shows the change before the hub has made it.
    fn change_at_once(&mut self, change: impl FnOnce(&mut AiSettings), cx: &mut Context<Self>) {
        if let Some(mut settings) = self.settings.ready().cloned() {
            change(&mut settings);
            self.settings = Loaded::Ready(settings.clone());
            self.save(settings, cx);
        }
    }

    /// Something is over the upper or the lower half of a row. It takes that place when it is past the middle, so that two
    /// rows of different heights don't keep changing places under it.
    fn dragged_over(&mut self, name: &str, there: &str, is_upper_half: bool, cx: &mut Context<Self>) {
        let now = self.dragged.as_ref().map(|(_, settings)| settings).or(self.settings.ready());
        let Some(mut settings) = now.cloned() else { return };
        let place = |name: &str| models::ranked(&settings).iter().position(|model| model.name == name);
        let goes_up = place(name) > place(there);
        if goes_up != is_upper_half {
            return;
        }
        models::rank(&mut settings, name, there);
        if now.is_some_and(|now| now.ranking != settings.ranking) {
            self.dragged = Some((name.into(), settings));
            cx.notify();
        }
    }

    pub(super) fn dropped(&mut self, cx: &mut Context<Self>) {
        let Some((_, AiSettings { ranking, .. })) = self.dragged.take() else { return };
        if self.settings.ready().is_some_and(|settings| settings.ranking != ranking) {
            self.change_at_once(|settings| settings.ranking = ranking, cx);
        }
    }

    /// The model that does something for everyone at home.
    fn for_home(&self, what: AiUse) -> Option<&AiUseNow> {
        self.uses.ready()?.home.iter().find(|now| now.what == what)
    }

    /// What the home uses a model for.
    fn jobs(&self, settings: &AiSettings, model: &AiModel) -> Vec<&'static str> {
        if self.place == Place::Own {
            return Vec::new();
        }
        let is_first = settings.models.first().is_some_and(|first| first.name == model.name);
        let small = settings.small_model.as_ref();
        let builds = self.for_home(AiUse::Building).and_then(|now| now.model.as_ref());
        let builds = builds.is_some_and(|one| one.name == model.name);
        let all = [
            (is_first, "Default model."),
            (builds, "Writes automations and pages."),
            (small.map_or(is_first, |small| *small == model.name), "Used for small tasks, such as titles."),
        ];
        all.into_iter().filter(|(does, _)| *does).map(|(_, words)| words).collect()
    }

    fn models(&self, settings: &AiSettings, is_ranked: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let small = settings.small_model.as_deref();
        let is_own = self.place == Place::Own;
        let first = settings.models.first().map(|model| model.name.clone());
        let all = models::ranked(settings);
        let names: Vec<String> = all.iter().map(|model| model.name.clone()).collect();
        let rows = all.into_iter().enumerate().map(|(index, model)| {
            let mut about = [format!("{}.", model.provider)].into_iter().collect::<Vec<_>>();
            about.extend(self.jobs(settings, model).into_iter().map(str::to_owned));
            let mut about = if about.len() == 1 { model.provider.clone() } else { about.join(" ") };
            if let Some(trouble) = trouble(model, &self.troubles) {
                let who = trouble.provider.as_ref().unwrap_or(&model.name);
                about = format!("{who} {}. {about}", in_words(trouble.why));
            }
            let actions = [
                (is_ranked && index > 0).then_some((Icon::ChevronUp, "Move up", Does::Up)),
                (is_ranked && index + 1 < names.len()).then_some((Icon::ChevronDown, "Move down", Does::Down)),
                (!is_own && first.as_ref() != Some(&model.name)).then_some((
                    Icon::Check,
                    "Make default",
                    Does::Default,
                )),
                (!is_own && names.len() > 1 && small != Some(&model.name)).then_some((
                    Icon::Clock,
                    "Use for small tasks",
                    Does::Small,
                )),
                Some((Icon::Delete, "Remove", Does::Remove)),
            ];
            let actions: Vec<_> = actions.into_iter().flatten().collect();
            let options = actions.iter().map(|(icon, words, _)| Picked::from(*words).icon(*icon)).collect();
            let this = cx.weak_entity();
            let name = model.name.clone();
            let next = [index.checked_sub(1), Some(index + 1)].map(|place| names.get(place?).cloned());
            let more = menu(
                ("more", index),
                Button::icon_only(("more", index), Icon::More, format!("More options for {name}")),
                Anchor::TopRight,
                options,
                move |picked, _, cx| {
                    let Some(does) = actions.get(picked).map(|action| action.2) else { return };
                    let (name, [before, after]) = (name.clone(), next.clone());
                    let _ = this.update(cx, |this, cx| match does {
                        Does::Up | Does::Down => {
                            let there = if matches!(does, Does::Up) { before } else { after };
                            this.change_at_once(
                                |settings| models::rank(settings, &name, &there.unwrap_or_default()),
                                cx,
                            );
                        }
                        Does::Default => {
                            this.change(|settings| settings.models.sort_by_key(|model| model.name != name), cx);
                        }
                        Does::Small => this.change(|settings| settings.small_model = Some(name), cx),
                        Does::Remove => this.change(|settings| models::remove(settings, &name), cx),
                    });
                },
            );
            let is_open = self.details.as_ref().is_some_and(|details| details.model == model.name);
            let name = model.name.clone();
            let look = Button::arrow_only(("details", index), is_open, format!("Details for {name}"))
                .on_click(cx.listener(move |this, _, window, cx| this.look_at(&name, window, cx)));
            let front = match is_ranked {
                true => div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(Self::handle(model, cx))
                    .child(place_sign(index, cx))
                    .into_any_element(),
                false => AssistantIcon::new(("model", index), px(26.)).into_any_element(),
            };
            let details = self.details.as_ref().filter(|_| is_open).map(|details| self.details(details, model, cx));
            let is_dragged = self.dragged.as_ref().is_some_and(|(name, _)| *name == model.name);
            let there = model.name.clone();
            let whole = div()
                .id(("ranked", index))
                .when(is_dragged, |this| this.bg(style.colors.selected))
                .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<Dragged>, _, cx| {
                    let (at, bounds) = (event.event.position, event.bounds);
                    if bounds.contains(&at) {
                        this.dragged_over(&event.drag(cx).name.clone(), &there, at.y < bounds.center().y, cx);
                    }
                }))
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

    /// What somebody takes hold of to put a model somewhere else.
    fn handle(model: &AiModel, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let hover = c.subtle_hover;
        div()
            .id(SharedString::from(format!("move-{}", model.name)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded(style.metrics.control_radius)
            .cursor_grab()
            .hover(move |this| this.bg(hover))
            .text_color(c.text_tertiary)
            .child(Icon::Named("move").size(px(16.)))
            .on_drag(Dragged { name: model.name.clone().into(), window: None }, |dragged, _, window, cx| {
                let window = Some(window.window_handle().window_id());
                cx.new(|_| Dragged { name: dragged.name.clone(), window })
            })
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
        let effort = Choice::new("effort", efforts, effort)
            .label("Thinking")
            .on_pick(set(|model, index| model.effort = EFFORTS[index].0));
        let reads = Choice::new("reads", rooms.collect(), room).label("Context window").on_pick(set(|model, index| {
            model.context_window = ROOMS[index];
            model.max_output = model.max_output.min(ROOMS[index] / 4);
        }));
        let id = div().min_w_0().truncate().text_color(cx.style().colors.text_secondary).child(model.model.clone());
        let rows = FormGroup::new().in_card().child(effort).child(reads).when(costs_something, |rows| {
            rows.child(Field::new(&details.input, "Input price ($ per million tokens)"))
                .child(Field::new(&details.output, "Output price ($ per million tokens)"))
        });
        // They begin where the name of the model does.
        div().pl(px(40.)).child(rows.child(form_row("Model ID", id, cx))).into_any_element()
    }

    /// Who steps in, the best one first.
    pub(super) fn standins(&self, settings: &AiSettings, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let steps_in = |model: &AiModel| settings.standins.contains(&model.name);
        let ranked = models::ranked(settings);
        let standins = ranked.iter().enumerate().filter(|(_, model)| steps_in(model));
        let rows = standins.enumerate().map(|(index, (place, model))| {
            let name = model.name.clone();
            let remove = Button::icon_only(("never", index), Icon::Close, format!("Remove {name}")).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.change(|settings| settings.standins.retain(|standin| *standin != name), cx);
                }),
            );
            let provider = model.provider.clone();
            let line = row(
                place_sign(place, cx),
                model.name.clone(),
                provider,
                vec![remove.into_any_element()],
                index == 0,
                cx,
            );
            (model.name.clone(), line)
        });
        let others: Vec<String> =
            ranked.iter().filter(|model| !steps_in(model)).map(|model| model.name.clone()).collect();
        let add = (!others.is_empty()).then(|| {
            let this = cx.weak_entity();
            let options = others.iter().map(|name| Picked::from(name.clone())).collect();
            let trigger = Button::new("add-standin", "Add a model").icon(Icon::Add).opens_menu();
            menu("add-standin", trigger, Anchor::TopLeft, options, move |picked, _, cx| {
                let Some(name) = others.get(picked).cloned() else { return };
                let _ = this.update(cx, |this, cx| this.change(|settings| models::step_in(settings, name), cx));
            })
        });
        let has_some = !settings.standins.is_empty();
        let nobody =
            (!has_some).then(|| {
                div().px(CARD_EDGE).pt(px(12.)).text_note(&style).max_w(note_width(&style)).child(
                    "No fallback. If the model isn't available, the assistant retries a few times and then stops.",
                )
            });
        let at_home = "Chats with a local model only fall back to other local models, unless you allow it in the chat.";
        section(
            "Fallback models",
            "Used when a model isn't available or is out of credit, in the order of the ranking. The reply shows which \
             model wrote it.",
            cx,
        )
        .child(
            Card::new()
                .flush()
                .child(smooth("no-standins").children(nobody))
                .child(in_order("standins", px(0.), rows))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(14.))
                        .px(CARD_EDGE)
                        .py(px(10.))
                        .when(has_some, |this| this.line_above(&style))
                        .children(add)
                        .child(div().flex_1().min_w(px(260.)).text_caption(&style).child(at_home)),
                ),
        )
    }
}

impl Render for Dragged {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        if self.window != Some(window.window_handle().window_id()) {
            return div();
        }
        div()
            .flex()
            .items_center()
            .h(high(38.))
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .on_glass(glass(style.metrics.control_radius).high(1.6))
            .font_family(style.text_font.clone())
            .text_strong(&style)
            .text_color(style.colors.text)
            .child(self.name.clone())
    }
}

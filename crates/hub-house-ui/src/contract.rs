//! The window where an administrator enters what the home pays for electricity, as it is on the bills.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, did_not_work, failure, online};
use hub_client::protocol::electricity::{
    Contract, ContractChoices, Days, FeeAt, GridFee, MarketArea, Pays, SaveContract, Support, UsualContract,
};
use hub_ui::{
    ActiveStyle, Button, CheckBox, Choice, Field, FormGroup, FormOption, Icon, Kind, Labeled, Link, Notice, Picked,
    StyledText, Sure, Tone, close_dialog, close_dialog_then, dialog_buttons, dialog_content, open_dialog,
    progress_ring, region, switch,
};
use hub_views::house::electricity::{CURRENCIES, amount, amount_text, closest, times_of_day};
use jiff::civil::{Time, time};

const WIDTH: f32 = 480.;
const DAYS: [(Days, &str); 3] = [(Days::Every, "Every day"), (Days::Workdays, "Weekdays"), (Days::Weekend, "Weekends")];

/// A grid fee at other times.
struct Other {
    /// Something that stays the same while others come and go.
    key: usize,
    price: Entity<InputState>,
    days: Days,
    from: Time,
    until: Time,
}

struct PriceForm {
    /// What counted until now.
    before: Option<Contract>,
    choices: Loaded<ContractChoices>,
    /// Which one of the usual contracts it is like.
    chosen: usize,
    area: Option<String>,
    currency: String,
    price: Entity<InputState>,
    tax: Entity<InputState>,
    markup: Entity<InputState>,
    grid: Entity<InputState>,
    others: Vec<Other>,
    has_support: bool,
    above: Entity<InputState>,
    share: Entity<InputState>,
    also_before: bool,
    with_more: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

/// Asks for what the home pays, beginning with what is known.
pub fn open(before: Option<Contract>, window: &mut Window, cx: &mut App) {
    let title = if before.is_some() { "Electricity price" } else { "Add electricity price" };
    open_dialog(title, px(WIDTH), move |window, cx| cx.new(|cx| PriceForm::new(before, window, cx)), window, cx);
}

impl PriceForm {
    fn new(before: Option<Contract>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut field = |text: String, hint: &'static str| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
            cx.subscribe_in(&field, window, |this: &mut Self, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save(window, cx);
                }
            })
            .detach();
            field
        };
        let (price, tax, markup) =
            (field(String::new(), "0.00"), field(String::new(), "0"), field(String::new(), "0.00"));
        let (grid, above, share) =
            (field(String::new(), "0.00"), field(String::new(), "0.00"), field(String::new(), "0"));
        let session = Account::session(cx);
        Self::ask(async move { session.electricity_choices().await }, window, cx, |this, answer, window, cx| {
            match answer {
                Ok(choices) => {
                    this.choices = Loaded::Ready(choices);
                    this.begin(window, cx);
                }
                Err(error) => this.choices = Loaded::Failed(failure(&error, cx)),
            }
            cx.notify();
        });
        Self {
            before,
            choices: Loaded::Loading,
            chosen: 0,
            area: None,
            currency: "EUR".into(),
            price,
            tax,
            markup,
            grid,
            others: Vec::new(),
            has_support: false,
            above,
            share,
            also_before: false,
            with_more: false,
            busy: false,
            trouble: None,
        }
    }

    /// Asks the hub, and goes on with its answer in this window.
    fn ask<T: Send + 'static>(
        call: impl Future<Output = T> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let answer = online(cx, call);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| then(this, answer, window, cx))
        })
        .detach();
    }

    fn usual(&self) -> &[UsualContract] {
        self.choices.ready().map(|choices| choices.usual.as_slice()).unwrap_or_default()
    }

    fn areas(&self) -> &[MarketArea] {
        self.choices.ready().map(|choices| choices.areas.as_slice()).unwrap_or_default()
    }

    fn goes_by_market(&self) -> bool {
        self.usual().get(self.chosen).is_some_and(|usual| matches!(usual.contract.pays, Pays::Market { .. }))
    }

    /// Fills in what is known, or else what is usual here.
    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(before) = self.before.clone() else { return self.choose(0, window, cx) };
        let at = closest(&before, self.usual());
        self.choose(at, window, cx);
        self.fill(&before, window, cx);
        let set = |field: &Entity<InputState>, value: f64, window: &mut Window, cx: &mut Context<Self>| {
            field.update(cx, |field, cx| field.set_value(amount_text(value), window, cx));
        };
        set(&self.markup, before.markup, window, cx);
        set(&self.grid, before.grid.usual, window, cx);
        for fee in &before.grid.at_times {
            self.add_time(fee, window, cx);
        }
    }

    /// Everything that a usual contract says. What is only on the bill of this home stays as it is.
    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen = at;
        if let Some(contract) = self.usual().get(at).map(|usual| usual.contract.clone()) {
            self.fill(&contract, window, cx);
        }
        self.trouble = None;
        cx.notify();
    }

    fn fill(&mut self, contract: &Contract, window: &mut Window, cx: &mut Context<Self>) {
        let set = |field: &Entity<InputState>, value: f64, window: &mut Window, cx: &mut Context<Self>| {
            field.update(cx, |field, cx| field.set_value(amount_text(value), window, cx));
        };
        self.currency.clone_from(&contract.currency);
        match &contract.pays {
            Pays::Market { area, tax } => {
                self.area = Some(area.clone()).filter(|area| !area.is_empty());
                set(&self.tax, *tax, window, cx);
            }
            Pays::Fixed { price } => set(&self.price, *price, window, cx),
        }
        self.has_support = contract.support.is_some();
        if let Some(Support { above, share }) = contract.support {
            set(&self.above, above, window, cx);
            set(&self.share, share, window, cx);
        }
    }

    fn add_time(&mut self, fee: &FeeAt, window: &mut Window, cx: &mut Context<Self>) {
        let text = amount_text(fee.price);
        let price = cx.new(|cx| InputState::new(window, cx).placeholder("0.00").default_value(text));
        let key = self.others.iter().map(|other| other.key + 1).max().unwrap_or_default();
        self.others.push(Other { key, price, days: fee.days, from: fee.from, until: fee.until });
        cx.notify();
    }

    /// What is entered, or what has to be corrected.
    fn contract(&self, cx: &App) -> Result<Contract, String> {
        let number = |field: &Entity<InputState>, name: &str| {
            amount(&field.read(cx).value()).ok_or_else(|| format!("Enter a number for “{name}”."))
        };
        let pays = match self.goes_by_market() {
            true => Pays::Market {
                area: self.area.clone().ok_or("Select your price area.")?,
                tax: number(&self.tax, "Tax")?,
            },
            false => Pays::Fixed { price: number(&self.price, "Price")? },
        };
        let at_times = self.others.iter().map(|other| {
            let price = number(&other.price, "Price at these times")?;
            Ok(FeeAt { price, days: other.days, from: other.from, until: other.until })
        });
        let support = match self.has_support && self.goes_by_market() {
            true => Some(Support { above: number(&self.above, "Above")?, share: number(&self.share, "Share")? }),
            false => None,
        };
        let contract = Contract {
            currency: self.currency.clone(),
            pays,
            markup: number(&self.markup, "Markup")?,
            grid: GridFee {
                usual: number(&self.grid, "Grid fee")?,
                at_times: at_times.collect::<Result<_, String>>()?,
            },
            support,
        };
        contract.problem().map_or(Ok(contract), |problem| Err(format!("{problem}.")))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.choices.ready().is_none() {
            return;
        }
        let contract = match self.contract(cx) {
            Ok(contract) => contract,
            Err(problem) => {
                self.trouble = Some(problem.into());
                return cx.notify();
            }
        };
        (self.busy, self.trouble) = (true, None);
        cx.notify();
        let (session, save) = (Account::session(cx), SaveContract { contract, also_before: self.also_before });
        Self::ask(async move { session.save_electricity(&save).await }, window, cx, |this, answer, window, cx| {
            this.busy = false;
            match answer {
                Ok(()) => close_dialog(window, cx),
                Err(error) => this.trouble = Some(failure(&error, cx)),
            }
            cx.notify();
        });
    }

    /// The fee at other times, one row for each.
    fn others(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let this = cx.entity();
        let row = |(at, other): (usize, &Other)| {
            let change = |change: fn(&mut Other, usize, &[Time])| {
                let this = this.clone();
                move |index: usize, _: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| {
                        let Some(other) = this.others.get_mut(at) else { return };
                        let times = times_of_day(&[other.from, other.until]);
                        change(other, index, &times);
                        cx.notify();
                    });
                }
            };
            let times = times_of_day(&[other.from, other.until]);
            // `10:00 PM` needs more room than `22:00`.
            let for_time = px(if region().clock_24 { 98. } else { 122. });
            let names = || times.iter().map(|time| Picked::from(region().time(*time))).collect::<Vec<_>>();
            let position = |one: Time| times.iter().position(|time| *time == one);
            let from = Choice::new(("from", other.key), names(), position(other.from)).in_form().width(for_time);
            let until = Choice::new(("until", other.key), names(), position(other.until)).in_form().width(for_time);
            let days = DAYS.iter().map(|(_, name)| Picked::from(*name)).collect();
            let day = DAYS.iter().position(|(days, _)| *days == other.days);
            let days = Choice::new(("days", other.key), days, day).in_form().width(px(112.));
            let price = div().flex_1().min_w(px(70.)).child(Field::new(&other.price, "Price at this time").bare());
            let remove = Button::icon_only(("remove", other.key), Icon::Close, "Remove").kind(Kind::Subtle).on_click({
                let this = this.clone();
                move |_, _, cx| {
                    this.update(cx, |this, cx| {
                        this.others.remove(at);
                        cx.notify();
                    });
                }
            });
            let line = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(from.on_pick(change(|other, index, times| other.from = times[index])))
                .child("–")
                .child(until.on_pick(change(|other, index, times| other.until = times[index])))
                .child(days.on_pick(change(|other, index, _| other.days = DAYS[index].0)))
                .child(price);
            Labeled::new("Price at these times", line).aside(remove).into_any_element()
        };
        self.others.iter().enumerate().map(row).collect()
    }

    fn form(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity();
        let options = self.usual().iter().enumerate().map(|(at, usual)| {
            FormOption::new(("usual", at), usual.name.clone())
                .text(usual.about.clone())
                .chosen(at == self.chosen)
                .on_click(cx.listener(move |this, _, window, cx| this.choose(at, window, cx)))
        });
        let options = FormGroup::new().title("Contract").children(options.collect::<Vec<_>>());
        let goes_by_market = self.goes_by_market();
        let with_money = |words: &str| format!("{words} ({})", self.currency);

        let areas = self.areas();
        let area = goes_by_market.then(|| {
            let name = |area: &MarketArea| Picked::from(area.name.clone()).note(area.id.clone());
            let at = areas.iter().position(|area| Some(&area.id) == self.area.as_ref());
            let this = this.clone();
            let choice = Choice::new("area", areas.iter().map(name).collect(), at).label("Price area");
            choice.placeholder("Select").on_pick(move |at, _, cx| {
                this.update(cx, |this, cx| {
                    this.area = this.areas().get(at).map(|area| area.id.clone());
                    cx.notify();
                });
            })
        });
        let price = (!goes_by_market).then(|| Field::new(&self.price, with_money("Price")));
        let markup = Field::new(&self.markup, with_money("Markup"));
        let tax = (goes_by_market && self.with_more).then(|| Field::new(&self.tax, "Tax (%)"));
        let currency = self.with_more.then(|| {
            let at = CURRENCIES.iter().position(|one| *one == self.currency);
            let this = this.clone();
            let all = CURRENCIES.iter().map(|one| Picked::from(*one)).collect();
            Choice::new("currency", all, at).label("Currency").on_pick(move |at, _, cx| {
                this.update(cx, |this, cx| {
                    this.currency = CURRENCIES[at].into();
                    cx.notify();
                });
            })
        });
        let electricity = FormGroup::new()
            .title("Electricity")
            .children(area)
            .children(price)
            .child(markup)
            .children(tax)
            .children(currency)
            .note("Enter all prices per kWh and including taxes, as on your electricity bill.");
        let more = (!self.with_more).then(|| {
            div().flex().pl(px(11.)).child(Link::new(
                "with-more",
                "Other options",
                cx.listener(|this, _, _, cx| {
                    this.with_more = true;
                    cx.notify();
                }),
            ))
        });

        let add = Button::new("add-time", "Add another price").icon(Icon::Add).kind(Kind::Subtle).small();
        let add = add.on_click(cx.listener(|this, _, window, cx| {
            let night = FeeAt { price: 0., days: Days::Every, from: time(22, 0, 0, 0), until: time(6, 0, 0, 0) };
            this.add_time(&night, window, cx);
        }));
        let grid = FormGroup::new()
            .title("Grid fee")
            .aside(add)
            .child(Field::new(&self.grid, with_money("Grid fee")))
            .children(self.others(cx))
            .note("Add another price if it's cheaper at night or on weekends.");

        let support = goes_by_market.then(|| {
            let on = {
                let this = this.clone();
                switch("support", "Subtract government support", self.has_support, cx, move |on, _, cx| {
                    this.update(cx, |this, cx| {
                        this.has_support = on;
                        cx.notify();
                    });
                })
            };
            let group = FormGroup::new().title("Government support").child(on);
            match self.has_support {
                true => group
                    .child(Field::new(&self.share, "Share (%)"))
                    .child(Field::new(&self.above, with_money("Of the price above"))),
                false => group.note("Turn this on if the state pays a part of high prices."),
            }
        });
        let also_before = self.before.is_some().then(|| {
            CheckBox::new("also-before", "Correct past costs too", self.also_before, {
                let this = this.clone();
                move |on, _, cx| {
                    this.update(cx, |this, cx| {
                        this.also_before = on;
                        cx.notify();
                    });
                }
            })
            .about("Otherwise, the new price applies from now on.")
        });
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(options)
            .child(electricity)
            .children(more)
            .child(grid)
            .children(support)
            .children(also_before)
            .into_any_element()
    }
}

/// Asks first, because what the past has cost is gone with it.
fn remove(window: &mut Window, cx: &mut App) {
    let words = "You no longer see what your devices cost. Automations that wait for cheap hours use the first hours of \
                 their time instead.";
    let act = |cx: &mut App| {
        let session = Account::session(cx);
        let gone = online(cx, async move { session.forget_electricity().await });
        cx.spawn(async move |cx| {
            if let Err(error) = gone.await {
                cx.update(|cx| did_not_work("Couldn't remove the electricity price.", &error, cx));
            }
        })
        .detach();
    };
    close_dialog_then(window, cx, move |window, cx| {
        Sure::lose("Remove the electricity price?", words, "Remove", act, window, cx);
    });
}

impl Render for PriceForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let form = match &self.choices {
            Loaded::Ready(_) => self.form(cx),
            Loaded::Loading => {
                let waits = div().h(px(200.)).flex().items_center().justify_center();
                waits.child(progress_ring("loading", px(28.), cx)).into_any_element()
            }
            Loaded::Failed(words) => {
                Notice::new(Tone::Critical, "Couldn't load this").text(words.clone()).into_any_element()
            }
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, "Couldn't save").text(words));
        let save = Button::new("save", "Save").primary().busy(self.busy).disabled(self.choices.ready().is_none());
        let save = save.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let aside = self.before.is_some().then(|| {
            Button::new("remove", "Remove")
                .kind(Kind::Subtle)
                .on_click(|_, window, cx| remove(window, cx))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_body(&style)
            .child(dialog_content(form, window, cx))
            .children(trouble)
            .child(dialog_buttons(save, cancel, aside, cx))
    }
}

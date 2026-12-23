use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, PathPromptOptions, SharedString, WeakEntity, Window, div, px,
};
use hub_app::{Account, HomeLocation, Loaded, failure, online};
use hub_client::protocol::calendar::*;
use hub_ui::{
    ActiveStyle, Asked, Button, Choice, Field, Icon, IconChoice, Kind, Notice, Picture, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content, open_dialog, region, smooth,
};
use jiff::civil::Date;
use serde_json::Value;
use uuid::Uuid;

use crate::{
    elsewhere::Elsewhere,
    page::Known,
    person::set_birthday,
    provided::{Choices, Chosen},
    special,
    tint::{COLORS, Tint, color_dots},
};

const KINDS: [(&str, &str, Icon); 5] = [
    ("Events", "For things you and the family add", Icon::Calendar),
    ("From elsewhere", "iCloud, Google, a school", Icon::Link),
    ("Combined", "Several calendars seen as one", Icon::Eye),
    ("Holidays", "The public holidays of a country", Icon::Globe),
    ("Special days", "The moon, feasts and seasons", Icon::Moon),
];

/// The form for a calendar, new or not.
pub struct CalendarEditor {
    me: WeakEntity<Self>,
    known: Known,
    existing: Option<Calendar>,
    name: Entity<InputState>,
    /// The name was made up by the app and may change with what is picked.
    name_is_ours: bool,
    color: String,
    icon: Entity<IconChoice>,
    audience: Audience,
    content: CalendarContent,
    countries: Loaded<Vec<Country>>,
    special: Loaded<Vec<SpecialDay>>,
    /// The parts of the hub that can fill a calendar.
    providers: Loaded<Vec<ProviderAbout>>,
    choices: Option<Entity<Choices>>,
    search: Entity<InputState>,
    /// Where a followed calendar is.
    address: Entity<InputState>,
    /// Adding one from elsewhere has steps of its own.
    elsewhere: Option<Entity<Elsewhere>>,
    /// For the calendar with birthdays: whose, and when.
    person: Option<usize>,
    birthday: Entity<InputState>,
    deleting: bool,
    busy: bool,
    good: Option<SharedString>,
    trouble: Option<SharedString>,
}

impl CalendarEditor {
    pub fn open(existing: Option<Calendar>, known: Known, window: &mut Window, cx: &mut App) {
        let heading = if existing.is_some() { "Change calendar" } else { "New calendar" };
        let make = |window: &mut Window, cx: &mut App| {
            let view = cx.new(|cx| Self::new(existing, known, window, cx));
            let focus = view.read(cx).name.focus_handle(cx);
            Asked::focused(view, focus)
        };
        open_dialog(heading, px(580.), make, window, cx);
    }

    fn new(existing: Option<Calendar>, known: Known, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let details = existing.as_ref().map(|calendar| calendar.details.clone());
        let name = details.as_ref().map(|details| details.name.clone()).unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Kids, Work, Football").default_value(name));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        let address = match details.as_ref().map(|details| &details.content) {
            Some(CalendarContent::Followed { address }) => address.clone(),
            _ => String::new(),
        };
        let address = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://school.example/calendar.ics").default_value(address)
        });
        cx.subscribe_in(&address, window, |this, address, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let typed = address.read(cx).value().trim().to_owned();
                if let CalendarContent::Followed { address } = &mut this.content {
                    *address = typed;
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.save(window, cx),
            _ => {}
        })
        .detach();
        cx.subscribe_in(&name, window, |this, name, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let name = name.read(cx).value();
                this.name_is_ours = name.is_empty();
                this.icon.update(cx, |icon, cx| icon.set_name(&name, &[], cx));
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.save(window, cx),
            _ => {}
        })
        .detach();
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.countries, async move { session.holiday_countries().await });
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.special, async move { session.special_days().await });

        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.providers, async move { session.calendar_providers().await });
        let icon = cx.new(|cx| {
            let icon = details.as_ref().and_then(|details| details.icon.as_deref());
            let mut choice = IconChoice::new(icon, window, cx);
            if let Some(details) = &details {
                choice.set_name(&details.name, &[], cx);
            }
            if existing.is_none() { choice.takes_guess() } else { choice }
        });

        // A colour nobody has yet.
        let used: Vec<&String> = known.calendars.iter().map(|calendar| &calendar.details.color).collect();
        let free = COLORS.iter().find(|color| !used.iter().any(|used| used.eq_ignore_ascii_case(color)));
        Self {
            me: cx.weak_entity(),
            name_is_ours: existing.is_none(),
            audience: existing.as_ref().map_or(Audience::Family, |calendar| calendar.audience),
            color: details.as_ref().map_or(free.unwrap_or(&COLORS[0]).to_string(), |details| details.color.clone()),
            icon,
            content: details.map_or(CalendarContent::Events, |details| details.content),
            known,
            existing,
            name,
            countries: Loaded::Loading,
            special: Loaded::Loading,
            providers: Loaded::Loading,
            choices: None,
            search,
            address,
            elsewhere: None,
            person: None,
            birthday: cx.new(|cx| InputState::new(window, cx).placeholder("3 May 2014")),
            deleting: false,
            busy: false,
            good: None,
            trouble: None,
        }
    }

    /// Runs a change, and closes the dialog if `close`.
    fn run<T: Send + 'static>(
        &mut self,
        call: impl Future<Output = Result<T, hub_client::Error>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.trouble = None;
        self.good = None;
        let call = online(cx, call);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(value) => {
                        done(this, value, window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = self.name.read(cx).value().trim().to_owned();
        let missing = match &self.content {
            CalendarContent::Followed { address } if address.is_empty() => Some("Paste the address of the calendar."),
            // It has a name there.
            CalendarContent::Followed { .. } => None,
            _ if name.is_empty() => Some("Give it a name first."),
            CalendarContent::Combined { calendars } if calendars.is_empty() => Some("Pick the calendars to combine."),
            CalendarContent::SpecialDays { days } if days.is_empty() => Some("Pick at least one day."),
            _ => None,
        };
        if let Some(missing) = missing {
            self.trouble = Some(missing.into());
            cx.notify();
            return;
        }
        let description = self.existing.as_ref().map(|c| c.details.description.clone()).unwrap_or_default();
        let details = CalendarDetails {
            name,
            description,
            color: self.color.clone(),
            icon: self.icon.read(cx).icon(),
            content: self.content.clone(),
        };
        let session = Account::session(cx);
        let (audience, existing) = (self.audience, self.existing.as_ref().map(|c| (c.id, c.version, c.audience)));
        let call = async move {
            match existing {
                Some((id, version, before)) => {
                    let changed = session.change_calendar(id, &EditCalendar { version, details }).await?;
                    if before == audience { Ok(changed) } else { session.share_calendar(id, audience).await }
                }
                None => session.add_calendar(&NewCalendar { audience, details }).await,
            }
        };
        self.run(call, |_, _, window, cx| close_dialog(window, cx), window, cx);
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.existing.as_ref().map(|calendar| calendar.id) else { return };
        let session = Account::session(cx);
        let call = async move { session.delete_calendar(id).await };
        self.run(call, |_, (), window, cx| close_dialog(window, cx), window, cx);
    }

    /// What was picked has an icon of its own, such as the moon.
    fn suggest_icon(&mut self, emoji: &str, cx: &mut Context<Self>) {
        self.icon.update(cx, |icon, cx| icon.set_guess(emoji, cx));
    }

    /// Fills in a name that fits what was picked, unless somebody already typed one.
    fn suggest_name(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.name_is_ours {
            self.icon.update(cx, |icon, cx| icon.set_name(&name, &[], cx));
            self.name.update(cx, |field, cx| field.set_value(name, window, cx));
            self.name_is_ours = true;
        }
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.existing.as_ref().map(|calendar| calendar.id) else { return };
        let options =
            PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import".into()) };
        let picked = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let session = Account::session(cx);
                let call = async move {
                    let file = tokio::fs::read(&path).await?;
                    session.import_events(id, &String::from_utf8_lossy(&file)).await
                };
                let done = |this: &mut Self, imported: Imported, _: &mut Window, _: &mut Context<Self>| {
                    let left_out = match imported.skipped.len() {
                        0 => String::new(),
                        1 => " One entry could not be read.".into(),
                        count => format!(" {count} entries could not be read."),
                    };
                    this.good = Some(format!("{} events are in this calendar now.{left_out}", imported.events).into());
                };
                this.run(call, done, window, cx);
            });
        })
        .detach();
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(calendar) = self.existing.clone() else { return };
        let folder = std::env::home_dir().map(|home| home.join("Downloads")).filter(|folder| folder.is_dir());
        let name = format!("{}.ics", calendar.details.name.replace(['/', '\\', ':'], " "));
        let picked = cx.prompt_for_new_path(&folder.unwrap_or_else(|| PathBuf::from(".")), Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let session = Account::session(cx);
                let call = async move {
                    let file = session.export_events(calendar.id).await?;
                    Ok(tokio::fs::write(path, file).await?)
                };
                this.run(call, |_, (), _, _| {}, window, cx);
            });
        })
        .detach();
    }

    fn save_birthday(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let person = self.person.and_then(|index| self.known.people.get(index)).cloned();
        let text = self.birthday.read(cx).value().trim().to_owned();
        let Some(person) = person.filter(|_| !text.is_empty()) else {
            self.trouble = Some("Pick who, and write the day they were born.".into());
            cx.notify();
            return;
        };
        let call = set_birthday(Account::session(cx), person.id, text);
        let done = |this: &mut Self, day: Option<Date>, window: &mut Window, cx: &mut Context<Self>| {
            if day.is_none() {
                this.trouble = Some("Write the whole date, with the year, such as 3 May 2014.".into());
                return;
            }
            this.person = None;
            this.birthday.update(cx, |birthday, cx| birthday.set_value("", window, cx));
        };
        self.run(call, done, window, cx);
    }

    fn kinds(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let current = match self.content {
            CalendarContent::Events | CalendarContent::Live { .. } => 0,
            CalendarContent::Followed { .. } | CalendarContent::Connected { .. } => 1,
            CalendarContent::Combined { .. } => 2,
            CalendarContent::Holidays { .. } => 3,
            CalendarContent::SpecialDays { .. } => 4,
            CalendarContent::Provided { .. } => usize::MAX,
        };
        let card = |name: SharedString, about: SharedString, picked: bool, sign: AnyElement| {
            div()
                .id(name.clone())
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(10.))
                .rounded(style.metrics.card_radius)
                .border_1()
                .border_color(if picked { c.accent } else { c.control_border })
                .bg(if picked { c.selected } else { c.control })
                .hover(|this| this.bg(if picked { c.selected } else { c.control_hover }))
                .cursor_pointer()
                .child(sign)
                .child(div().text_strong(&style).child(name))
                .child(div().text_caption(&style).child(about))
        };
        let own = KINDS.iter().enumerate().map(|(index, (name, about, icon))| {
            let picked = index == current;
            let sign = icon.size(px(16.)).text_color(if picked { c.accent_text } else { c.text_secondary });
            card((*name).into(), (*about).into(), picked, sign.into_any_element())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.content = match index {
                        0 => CalendarContent::Events,
                        1 => CalendarContent::Followed { address: this.address.read(cx).value().trim().to_owned() },
                        2 => CalendarContent::Combined { calendars: vec![] },
                        // The family is most likely to want the ones where it lives, unless it did not say where.
                        3 => CalendarContent::Holidays {
                            country: if home_country(cx).is_some() { None } else { region().country.clone() },
                            region: None,
                        },
                        _ => CalendarContent::SpecialDays { days: vec![] },
                    };
                    let names = ["", "", "Everything", "Holidays", "Special days"];
                    this.suggest_name(names[index].into(), window, cx);
                    this.suggest_icon(["", "", "", "🎉", "🌙"][index], cx);
                    this.search.update(cx, |search, cx| search.set_value("", window, cx));
                    this.trouble = None;
                    this.elsewhere = (index == 1).then(|| {
                        let elsewhere = cx.new(|cx| Elsewhere::new(this.known.clone(), window, cx));
                        // It decides whether there is still a choice of something else.
                        cx.observe(&elsewhere, |_, _, cx| cx.notify()).detach();
                        elsewhere.read(cx).focus_handle(cx).focus(window, cx);
                        elsewhere
                    });
                    cx.notify();
                }))
                .into_any_element()
        });
        let provided = self.providers.ready().into_iter().flatten().map(|provider| {
            let picked = matches!(&self.content, CalendarContent::Provided { by, .. } if *by == provider.id);
            let sign = Picture::new(&provider.icon).size(px(16.)).into_any_element();
            let chosen = provider.clone();
            card(provider.name.clone().into(), provider.about.clone().into(), picked, sign)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.content = CalendarContent::Provided { by: chosen.id.clone(), options: Value::Null };
                    this.choices = None;
                    this.elsewhere = None;
                    this.suggest_name(chosen.name.clone(), window, cx);
                    this.suggest_icon(&chosen.icon, cx);
                    this.trouble = None;
                    cx.notify();
                }))
                .into_any_element()
        });
        let cards: Vec<_> = own.chain(provided).collect();
        // So that no row is left nearly empty.
        let columns = match cards.len() {
            5 => 5,
            6 | 9 => 3,
            _ => 4,
        };
        div().grid().grid_cols(columns).gap(px(8.)).children(cards).into_any_element()
    }

    fn colors(&self, cx: &mut Context<Self>) -> AnyElement {
        let pick = cx.listener(|this, color: &String, _, cx| {
            this.color = color.clone();
            cx.notify();
        });
        color_dots(&self.color, move |color, window, cx| pick(&color, window, cx), cx)
    }

    fn content(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let search = self.search.read(cx).value().to_string();
        match &self.content {
            CalendarContent::Events => None,
            CalendarContent::Provided { .. } => {
                let choices = self.choices.as_ref()?;
                (!choices.read(cx).about.options.is_empty()).then(|| choices.clone().into_any_element())
            }
            CalendarContent::Followed { .. } => Some(self.followed(cx)),
            CalendarContent::Connected { service, can_write } => Some(self.connected(service, *can_write, cx)),
            CalendarContent::Live { view } => (view == "calendar_birthdays").then(|| self.birthdays(cx)),
            CalendarContent::Combined { calendars } => {
                let style = cx.style();
                let c = &style.colors;
                let own = self.existing.as_ref().map(|calendar| calendar.id);
                let rows = self.known.calendars.iter().filter(|calendar| Some(calendar.id) != own).map(|calendar| {
                    let (id, picked) = (calendar.id, calendars.contains(&calendar.id));
                    let tint = Tint::of(&calendar.details.color, &style);
                    div()
                        .id(SharedString::from(format!("with-{id}")))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .h(px(38.))
                        .px(px(10.))
                        .rounded(style.metrics.control_radius)
                        .hover(|this| this.bg(c.subtle_hover))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle(id);
                            cx.notify();
                        }))
                        .child(div().size(px(10.)).rounded_full().bg(tint.solid))
                        .child(div().flex_1().text_body(&style).child(calendar.details.name.clone()))
                        .when(picked, |this| this.child(Icon::Check.size(px(16.)).text_color(c.accent_text)))
                        .into_any_element()
                });
                let rows: Vec<_> = rows.collect();
                Some(
                    div()
                        .id("combine")
                        .max_h(px(260.))
                        .overflow_y_scroll()
                        .p(px(4.))
                        .rounded(style.metrics.control_radius)
                        .border_1()
                        .border_color(c.control_border)
                        .children(rows)
                        .into_any_element(),
                )
            }
            CalendarContent::SpecialDays { days: picked } => {
                let toggle = cx.listener(|this, day: &SpecialDay, _, cx| {
                    if let CalendarContent::SpecialDays { days } = &mut this.content {
                        match days.iter().position(|id| *id == day.id) {
                            Some(index) => _ = days.remove(index),
                            None => days.push(day.id.clone()),
                        }
                    }
                    cx.notify();
                });
                let list = self.special.show(cx, |days| {
                    let is_picked = |day: &SpecialDay| picked.contains(&day.id);
                    special::list(days, &search, is_picked, move |day, window, cx| toggle(day, window, cx), cx)
                });
                let label = match picked.len() {
                    0 => "Which days?".to_owned(),
                    1 => "1 day picked".to_owned(),
                    count => format!("{count} days picked"),
                };
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(Field::new(&self.search, label).icon(Icon::Search))
                        .child(list)
                        .into_any_element(),
                )
            }
            CalendarContent::Holidays { country, region } => Some(
                self.countries
                    .show(cx, |countries| self.holidays(countries, country.as_deref(), region.as_deref(), &search, cx)),
            ),
        }
    }

    fn holidays(
        &self,
        countries: &[Country],
        country: Option<&str>,
        region: Option<&str>,
        search: &str,
        cx: &App,
    ) -> AnyElement {
        let style = cx.style();
        let picked = countries.iter().position(|known| Some(known.code.as_str()) == country);
        let c = &style.colors;
        let wanted = search.trim().to_lowercase();
        let lives_in = home_country(cx).and_then(|code| countries.iter().find(|known| known.code == code));
        let home = match lives_in {
            Some(country) => format!("Where we live ({})", country.name),
            None => "Where we live".into(),
        };
        let all = countries.iter().map(|known| (Some(known.code.clone()), known.name.clone()));
        let all = std::iter::once((None, home.clone())).chain(all);
        let rows = all.filter(|(_, name)| name.to_lowercase().contains(&wanted)).map(|(code, name)| {
            let editor = self.me.clone();
            let is_picked = code.as_deref() == country;
            let calendar = if code.is_some() { format!("Holidays in {name}") } else { "Holidays".into() };
            div()
                .id(SharedString::from(format!("country-{}", code.as_deref().unwrap_or_default())))
                .flex()
                .items_center()
                .h(px(34.))
                .px(px(10.))
                .rounded(style.metrics.control_radius)
                .when(is_picked, |this| this.bg(c.selected))
                .hover(|this| this.bg(c.subtle_hover))
                .cursor_pointer()
                .text_body(&style)
                .on_click(move |_, window, cx| {
                    let _ = editor.update(cx, |this, cx| {
                        this.content = CalendarContent::Holidays { country: code.clone(), region: None };
                        this.suggest_name(calendar.clone(), window, cx);
                        this.suggest_icon(&code.as_deref().map_or("🎉".into(), flag), cx);
                        cx.notify();
                    });
                })
                .child(div().flex_1().child(name))
                .when(is_picked, |this| this.child(Icon::Check.size(px(14.)).text_color(c.accent_text)))
                .into_any_element()
        });
        let label = match (country, picked) {
            (None, _) => home,
            (_, Some(index)) => format!("Country: {}", countries[index].name),
            _ => "Which country?".to_owned(),
        };
        let mut fields =
            div().flex().flex_col().gap(px(12.)).child(Field::new(&self.search, label).icon(Icon::Search)).child(
                div()
                    .id("countries")
                    .h(px(190.))
                    .overflow_y_scroll()
                    .p(px(4.))
                    .rounded(style.metrics.control_radius)
                    .border_1()
                    .border_color(c.control_border)
                    .children(rows.collect::<Vec<_>>()),
            );
        let regions = picked.map(|index| countries[index].regions.clone()).unwrap_or_default();
        if !regions.is_empty() {
            let mut names: Vec<hub_ui::Picked> = vec!["The whole country".into()];
            names.extend(regions.iter().map(|(_, name)| name.clone().into()));
            let selected =
                region.map_or(Some(0), |code| regions.iter().position(|(known, _)| known == code).map(|i| i + 1));
            let (editor, country) = (self.me.clone(), country.map(str::to_owned));
            fields =
                fields.child(Choice::new("region", names, selected).label("Region").on_pick(move |index, _, cx| {
                    let region = index.checked_sub(1).map(|index| regions[index].0.clone());
                    let _ = editor.update(cx, |this, cx| {
                        this.content = CalendarContent::Holidays { country: country.clone(), region };
                        cx.notify();
                    });
                }));
        }
        fields
            .child(div().text_caption(&style).child("Where the dates depend on the moon, they can be a day off."))
            .into_any_element()
    }

    fn followed(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let stop = self.existing.is_some().then(|| {
            div().flex().child(
                Button::new("stop-following", "Stop following, keep the events").icon(Icon::Calendar).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.content = CalendarContent::Events;
                        this.save(window, cx);
                    }),
                ),
            )
        });
        let about = "Schools, sports clubs, Google, Outlook and Apple give out addresses like this, often called iCal or \
            ICS. The hub looks for changes every hour. Some of these addresses are secret: everyone who sees this \
            calendar here can see its address too.";
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(Field::new(&self.address, "Address").icon(Icon::Globe))
            .child(div().text_caption(&style).child(about))
            .children(stop)
            .into_any_element()
    }

    fn connected(&self, service: &str, can_write: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let about = match can_write {
            true => {
                format!("This calendar lives at {service}. What changes here changes there, and the other way around.")
            }
            false => format!("This calendar lives at {service}, which only lets your hub look at it."),
        };
        let stop = Button::new("disconnect", "Disconnect, keep the events").icon(Icon::Calendar).on_click(cx.listener(
            |this, _, window, cx| {
                this.content = CalendarContent::Events;
                this.save(window, cx);
            },
        ));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().text_caption(&style).child(about))
            .child(div().flex().child(stop))
            .into_any_element()
    }

    fn birthdays(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let names = self.known.people.iter().map(|person| person.name.clone().into()).collect();
        let pick = cx.listener(|this, index: &usize, _, cx| {
            this.person = Some(*index);
            cx.notify();
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child("Everybody in People whose birthday is known shows up here by themselves."),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(12.))
                    .child(
                        div().flex_1().min_w_0().child(
                            Choice::new("person", names, self.person)
                                .label("Whose birthday?")
                                .placeholder("Pick somebody")
                                .on_pick(move |index, window, cx| pick(&index, window, cx)),
                        ),
                    )
                    .child(div().flex_1().min_w_0().child(Field::new(&self.birthday, "Born on")))
                    .child(
                        Button::new("save-birthday", "Add")
                            .large()
                            .busy(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.save_birthday(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// Makes the fields for what can be chosen, as soon as it is known what fills this calendar.
    fn prepare_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let CalendarContent::Provided { by, options } = &self.content else { return };
        if self.choices.as_ref().is_some_and(|choices| choices.read(cx).about.id == *by) {
            return;
        }
        let about = self.providers.ready().and_then(|all| all.iter().find(|provider| provider.id == *by));
        let Some(about) = about.cloned() else { return };
        let options = options.clone();
        let choices = cx.new(|cx| Choices::new(about, &options, window, cx));
        cx.subscribe_in(&choices, window, |this, choices, _: &Chosen, window, cx| {
            let choices = choices.read(cx);
            let (id, chosen, name) = (choices.about.id.clone(), choices.options(), choices.name());
            if let CalendarContent::Provided { by, options } = &mut this.content
                && *by == id
            {
                *options = chosen;
                this.suggest_name(name, window, cx);
                cx.notify();
            }
        })
        .detach();
        self.choices = Some(choices);
    }

    fn toggle(&mut self, calendar: Uuid) {
        if let CalendarContent::Combined { calendars } = &mut self.content {
            match calendars.iter().position(|id| *id == calendar) {
                Some(index) => _ = calendars.remove(index),
                None => calendars.push(calendar),
            }
        }
    }

    fn buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        if self.deleting {
            let words = match self.content {
                CalendarContent::Events => "This deletes the calendar and every event in it, for everyone who sees it.",
                CalendarContent::Followed { .. } | CalendarContent::Connected { .. } => {
                    "This only removes it here. It stays where it comes from."
                }
                _ => "This only removes the calendar. The things it shows stay where they are.",
            };
            let yes = Button::new("really", "Delete it")
                .kind(Kind::Danger)
                .busy(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx)));
            let no = Button::new("keep", "Keep it").on_click(cx.listener(|this, _, _, cx| {
                this.deleting = false;
                cx.notify();
            }));
            return div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_body(&style).child(words))
                .child(dialog_buttons(yes, no, None, cx))
                .into_any_element();
        }
        let delete = self.existing.is_some().then(|| {
            Button::new("delete", "Delete")
                .icon(Icon::Delete)
                .kind(Kind::Danger)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.deleting = true;
                    cx.notify();
                }))
                .into_any_element()
        });
        let save = Button::new("save", "Save")
            .primary()
            .busy(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        dialog_buttons(save, cancel, delete, cx).into_any_element()
    }
}

impl Render for CalendarEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_choices(window, cx);
        let is_new = self.existing.is_none();
        let pick = cx.listener(|this, index: &usize, _, cx| {
            this.audience = [Audience::Family, Audience::OnlyMe][*index];
            cx.notify();
        });
        let content = self.content(cx);
        if let Some(elsewhere) = &self.elsewhere {
            let begins = elsewhere.read(cx).begins();
            return div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .when(begins, |this| this.child(self.kinds(cx)))
                .child(elsewhere.clone());
        }
        // The others show the same to everybody, so there is nothing to keep to oneself.
        let has_audience = is_new || self.content.has_events();
        let files = self.existing.is_some() && self.content == CalendarContent::Events;
        let form = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .when(is_new, |this| this.child(self.kinds(cx)))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(self.icon.clone())
                    .child(div().flex_1().min_w_0().child(Field::new(&self.name, "Name")))
                    .when(has_audience, |this| {
                        this.child(
                            Choice::new(
                                "audience",
                                vec!["The whole family".into(), "Only you".into()],
                                Some(usize::from(self.audience == Audience::OnlyMe)),
                            )
                            .label("Who sees it")
                            .width(px(190.))
                            .on_pick(move |index, window, cx| pick(&index, window, cx)),
                        )
                    }),
            )
            .child(self.colors(cx))
            .children(content)
            .when(files, |this| {
                this.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            Button::new("import", "Import a file")
                                .icon(Icon::Download)
                                .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
                        )
                        .child(
                            Button::new("export", "Save as a file")
                                .icon(Icon::Upload)
                                .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                        ),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(form, window, cx))
            .child(
                smooth("good")
                    .in_gap(px(12.))
                    .children(self.good.clone().map(|words| Notice::new(Tone::Success, words))),
            )
            .child(
                smooth("trouble")
                    .in_gap(px(12.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(self.buttons(cx))
    }
}

/// The flag of a country with these two letters.
fn flag(country: &str) -> String {
    let letters = country.bytes().map(|letter| 0x1f1e6 + u32::from(letter.to_ascii_uppercase().saturating_sub(b'A')));
    letters.filter_map(char::from_u32).collect()
}

/// The country the family lives in, as two letters.
fn home_country(cx: &App) -> Option<String> {
    HomeLocation::get(cx)?.country.clone()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use crate::person::born;

    #[test]
    fn nobody_was_born_in_the_future() {
        let today = date(2026, 12, 23);
        assert_eq!(born(date(2085, 3, 12), today), Some(date(1985, 3, 12)));
        assert_eq!(born(date(2014, 5, 3), today), Some(date(2014, 5, 3)));
        assert_eq!(born(date(2027, 5, 3), today), None);
    }
}

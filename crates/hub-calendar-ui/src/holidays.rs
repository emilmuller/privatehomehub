//! Which holidays a calendar shows: of what country and region, and whether it is the public ones or something else there,
//! such as flag days.

use gpui_kit::prelude::*;
use gpui_kit::{Context, EventEmitter, Window, div};
use hub_app::{HomeLocation, Loaded, PLACE_TOPICS};
use hub_client::{
    Session,
    protocol::{
        SavedPlace,
        calendar::{Country, ReadyMade},
    },
};
use hub_ui::{Choice, FormGroup};
use hub_views::calendar::around::{around, flag, offered};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Picked {
    /// None is wherever the home is.
    pub country: Option<String>,
    pub region: Option<String>,
    /// None are the public holidays.
    pub kind: Option<String>,
}

pub struct HolidayPicker {
    countries: Loaded<Vec<Country>>,
    /// Where this person has something to do with, so those are offered first.
    places: Loaded<Vec<SavedPlace>>,
    pub picked: Picked,
}

/// Something else was picked. With a name and an icon that fit.
pub struct HolidaysPicked {
    pub picked: Picked,
    pub name: String,
    pub icon: String,
}

impl EventEmitter<HolidaysPicked> for HolidayPicker {}

impl HolidayPicker {
    pub fn new(picked: Picked, cx: &mut Context<Self>) -> Self {
        let countries = |session: Session| async move { session.holiday_countries().await };
        Loaded::follow(cx, &[], |this: &mut Self| &mut this.countries, countries);
        let places = |session: Session| async move { session.saved_places().await };
        Loaded::follow(cx, PLACE_TOPICS, |this: &mut Self| &mut this.places, places);
        Self { countries: Loaded::Loading, places: Loaded::Loading, picked }
    }

    fn country<'a>(&self, countries: &'a [Country], cx: &gpui_kit::App) -> Option<&'a Country> {
        let code = self.picked.country.clone().or_else(|| home_country(cx))?;
        countries.iter().find(|known| known.code == code)
    }

    fn pick(&mut self, picked: Picked, cx: &mut Context<Self>) {
        self.picked = picked;
        let Some(countries) = self.countries.ready() else { return };
        let country = self.country(countries, cx);
        let more = country.map(|country| offered(country, self.picked.region.as_deref())).unwrap_or_default();
        let kind = more.into_iter().find(|kind| Some(&kind.id) == self.picked.kind.as_ref());
        let what = kind.as_ref().map_or("Holidays", |kind| kind.name.as_str());
        let region = country.and_then(|country| {
            country.regions.iter().find(|region| Some(&region.code) == self.picked.region.as_ref())
        });
        let place = region.map(|region| &region.name).or(country.map(|country| &country.name));
        // At home nobody has to say where.
        let name = match place.filter(|_| self.picked.country.is_some()) {
            Some(place) => format!("{what} in {place}"),
            None => what.to_owned(),
        };
        let icon = match (kind, &self.picked.country) {
            (Some(kind), _) => kind.icon,
            (None, Some(country)) => flag(country),
            _ => "🎉".into(),
        };
        cx.emit(HolidaysPicked { picked: self.picked.clone(), name, icon });
        cx.notify();
    }

    /// The countries, first the ones that somebody here has something to do with. People search for the state they are from,
    /// and not always for its country, so the regions are found as well.
    fn places(&self, countries: &[Country], cx: &mut Context<Self>) -> Choice {
        let pick = |country: &Country, region: Option<&str>| Picked {
            country: Some(country.code.clone()),
            region: region.map(Into::into),
            kind: None,
        };
        let lives_in = home_country(cx).and_then(|code| countries.iter().find(|known| known.code == code));
        let home = match lives_in {
            Some(country) => hub_ui::Picked::from(country.name.clone()).emoji(flag(&country.code)).note(HOME),
            None => HOME.into(),
        };
        let mut options = vec![(Picked::default(), home)];
        for place in self.places.ready().into_iter().flatten() {
            if let Some((country, region)) = around(countries, &place.place.location()) {
                let name = region.map_or(country.name.clone(), |region| format!("{}, {}", region.1, country.name));
                let there = pick(country, region.map(|region| region.0));
                // Many saved places are around home, and one of them is enough.
                let is_listed = options.iter().any(|(other, _)| *other == there);
                let is_home = lives_in.is_some_and(|home| home.code == country.code) && region.is_none();
                if !is_listed && !is_home {
                    let note = format!("Near {}", place.place.name);
                    options.push((there, hub_ui::Picked::from(name).emoji(flag(&country.code)).note(note)));
                }
            }
        }
        let near = options.len();
        // A place that is offered first is not listed once more below.
        let is_new = |picked: &Picked, options: &[(Picked, hub_ui::Picked)]| {
            options[..near].iter().all(|(offered, _)| offered != picked)
        };
        for country in countries {
            let picked = pick(country, None);
            if is_new(&picked, &options) {
                let option = hub_ui::Picked::from(country.name.clone()).emoji(flag(&country.code));
                options.push((picked, if options.len() == near { option.divided() } else { option }));
            }
            for region in &country.regions {
                let picked = pick(country, Some(&region.code));
                if is_new(&picked, &options) {
                    let name = format!("{}, {}", region.name, country.name);
                    options.push((picked, hub_ui::Picked::from(name).emoji(flag(&country.code)).deep()));
                }
            }
        }
        // The region stands in a row of its own.
        let is_now = |(picked, _): &(Picked, _)| picked.country == self.picked.country && picked.region.is_none();
        let selected = options.iter().position(is_now);
        let (places, options): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        let this = cx.weak_entity();
        Choice::new("country", options, selected).label("Country").on_pick(move |index, _, cx| {
            let _ = this.update(cx, |this, cx| this.pick(places[index].clone(), cx));
        })
    }

    fn regions(&self, country: &Country, cx: &mut Context<Self>) -> Choice {
        let codes: Vec<_> = country.regions.iter().map(|region| region.code.clone()).collect();
        let mut names: Vec<hub_ui::Picked> = vec!["All regions".into()];
        names.extend(country.regions.iter().map(|region| region.name.clone().into()));
        let now = self.picked.region.as_ref();
        let selected = now.map_or(Some(0), |now| codes.iter().position(|code| code == now).map(|index| index + 1));
        let this = cx.weak_entity();
        Choice::new("region", names, selected).label("Region").on_pick(move |index, _, cx| {
            let region = index.checked_sub(1).map(|index| codes[index].clone());
            let _ = this.update(cx, |this, cx| this.pick(Picked { region, ..this.picked.clone() }, cx));
        })
    }

    /// The public holidays, and what else there is in this country.
    fn kinds(&self, more: Vec<ReadyMade>, cx: &mut Context<Self>) -> Choice {
        let public = hub_ui::Picked::from("Public holidays").emoji("🎉").note("Days off for most people");
        let ids: Vec<_> = more.iter().map(|kind| kind.id.clone()).collect();
        let others = more.into_iter().map(|kind| hub_ui::Picked::from(kind.name).emoji(kind.icon).note(kind.about));
        let now = self.picked.kind.as_ref();
        let selected = now.map_or(Some(0), |now| ids.iter().position(|id| id == now).map(|index| index + 1));
        let this = cx.weak_entity();
        let options = std::iter::once(public).chain(others).collect();
        Choice::new("kind", options, selected).label("Show").on_pick(move |index, _, cx| {
            let kind = index.checked_sub(1).map(|index| ids[index].clone());
            let _ = this.update(cx, |this, cx| this.pick(Picked { kind, ..this.picked.clone() }, cx));
        })
    }
}

const HOME: &str = "Your home's country";

impl Render for HolidayPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let countries = match self.countries.ready() {
            Some(countries) => countries.clone(),
            None => return self.countries.show(cx, |_| div().into_any_element()),
        };
        let country = self.country(&countries, cx);
        let has_regions = |country: &&Country| self.picked.country.is_some() && !country.regions.is_empty();
        let regions = country.filter(has_regions).map(|country| self.regions(country, cx));
        let more = country.map(|country| offered(country, self.picked.region.as_deref())).unwrap_or_default();
        let kinds = (!more.is_empty()).then(|| self.kinds(more, cx));
        FormGroup::new().child(self.places(&countries, cx)).children(regions).children(kinds).into_any_element()
    }
}

pub fn home_country(cx: &gpui_kit::App) -> Option<String> {
    HomeLocation::get(cx)?.country.clone()
}

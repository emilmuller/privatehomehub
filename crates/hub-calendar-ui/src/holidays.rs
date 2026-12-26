//! Which holidays a calendar shows: of what country and region, and whether it is the public ones or something else there,
//! such as flag days.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, SharedString, Window, div, px};
use hub_app::{HomeLocation, Loaded, PLACE_TOPICS};
use hub_client::{
    Session,
    protocol::{
        Location, SavedPlace,
        calendar::{Country, ReadyMade},
    },
};
use hub_ui::{ActiveStyle, Choice, Field, Icon, Picture, Scrolls, StyledText, high, search_key};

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
    search: Entity<InputState>,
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
    pub fn new(picked: Picked, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search for a country or region"));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        let countries = |session: Session| async move { session.holiday_countries().await };
        Loaded::follow(cx, &[], |this: &mut Self| &mut this.countries, countries);
        let places = |session: Session| async move { session.saved_places().await };
        Loaded::follow(cx, PLACE_TOPICS, |this: &mut Self| &mut this.places, places);
        Self { countries: Loaded::Loading, places: Loaded::Loading, search, picked }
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

    fn places(&self, countries: &[Country], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let wanted = self.search.read(cx).value().trim().to_owned();
        let wanted = search_key(&wanted);
        let lives_in = home_country(cx).and_then(|code| countries.iter().find(|known| known.code == code));
        let home = match lives_in {
            Some(country) => format!("Your home's country ({})", country.name),
            None => "Your home's country".into(),
        };
        let pick = |country: Option<&Country>, region: Option<&str>| Picked {
            country: country.map(|country| country.code.clone()),
            region: region.map(Into::into),
            kind: None,
        };
        let mut rows = vec![(pick(None, None), home, String::new())];
        for place in self.places.ready().into_iter().flatten() {
            if let Some((country, region)) = around(countries, &place.place.location()) {
                let name = region.map_or(country.name.clone(), |region| format!("{}, {}", region.1, country.name));
                let there = pick(Some(country), region.map(|region| region.0));
                // Many saved places are around home, and one of them is enough.
                let is_listed = rows.iter().any(|(other, ..)| *other == there);
                let is_home = country.code == lives_in.map_or("", |home| home.code.as_str()) && region.is_none();
                if !is_listed && !is_home {
                    rows.push((there, name, format!("Near {}", place.place.name)));
                }
            }
        }
        let near = rows.len();
        rows.extend(countries.iter().map(|country| (pick(Some(country), None), country.name.clone(), String::new())));
        if !wanted.is_empty() {
            // People search for the state they are from, and not always for its country.
            for country in countries {
                rows.extend(country.regions.iter().map(|region| {
                    let name = format!("{}, {}", region.name, country.name);
                    (pick(Some(country), Some(&region.code)), name, String::new())
                }));
            }
        }
        // A place that is offered first is not listed once more below.
        let offered_first: Vec<_> = rows[..near].iter().map(|(picked, ..)| picked.clone()).collect();
        let mut index = 0;
        rows.retain(|(picked, ..)| {
            index += 1;
            index <= near || !offered_first.contains(picked)
        });
        let place = |picked: &Picked| (picked.country.clone(), picked.region.clone());
        let mut shown_as_picked = false;
        let rows = rows.into_iter().enumerate().filter(|(_, (_, name, _))| search_key(name).contains(&wanted)).map(
            |(index, (picked, name, about))| {
                let is_picked = !shown_as_picked && place(&picked) == place(&self.picked);
                shown_as_picked |= is_picked;
                let sign = picked.country.as_deref().map_or("🏡".into(), flag);
                div()
                    .id(("place", index))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(high(34.))
                    .px(px(10.))
                    .rounded(style.metrics.control_radius)
                    .when(is_picked, |this| this.bg(c.selected))
                    .hover(|this| this.bg(c.subtle_hover))
                    .text_body(&style)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(picked.clone(), cx)))
                    .child(Picture::new(&sign).size(px(16.)))
                    .child(div().min_w_0().truncate().child(name))
                    .child(div().flex_1().text_caption(&style).child(about))
                    .when(is_picked, |this| this.child(Icon::Check.size(px(14.)).text_color(c.accent_text)))
                    .when(index + 1 == near && wanted.is_empty(), |this| this.mb(px(6.)))
                    .into_any_element()
            },
        );
        let rows: Vec<_> = rows.take(300).collect();
        div()
            .id("countries")
            .flex()
            .flex_col()
            .h(px(146.))
            .scrolls()
            .p(px(4.))
            .rounded(style.metrics.control_radius)
            .border_1()
            .border_color(c.control_border)
            .children(rows)
            .into_any_element()
    }

    /// The public holidays, and what else there is in this country.
    fn kinds(&self, more: Vec<ReadyMade>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = style.colors.clone();
        let public = ReadyMade {
            id: String::new(),
            name: "Public holidays".into(),
            about: "Days off for most people".into(),
            icon: "🎉".into(),
        };
        let cards = std::iter::once(public).chain(more).map(|kind| {
            let id = Some(kind.id.clone()).filter(|id| !id.is_empty());
            let is_picked = id == self.picked.kind;
            div()
                .id(SharedString::from(format!("kind-{}", kind.id)))
                .flex()
                .items_center()
                .gap(px(10.))
                .min_w_0()
                .p(px(9.))
                .rounded(style.metrics.card_radius)
                .border_1()
                .border_color(if is_picked { c.accent } else { c.control_border })
                .bg(if is_picked { c.selected } else { c.control })
                .hover(|this| this.bg(if is_picked { c.selected } else { c.control_hover }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick(Picked { kind: id.clone(), ..this.picked.clone() }, cx);
                }))
                .child(Picture::new(&kind.icon).size(px(20.)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().text_strong(&style).child(kind.name))
                        .child(div().text_caption(&style).child(kind.about)),
                )
        });
        div().grid().grid_cols(2).gap(px(8.)).children(cards.collect::<Vec<_>>()).into_any_element()
    }
}

impl Render for HolidayPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let countries = match self.countries.ready() {
            Some(countries) => countries.clone(),
            None => return self.countries.show(cx, |_| div().into_any_element()),
        };
        let country = self.country(&countries, cx);
        let regions = country.filter(|_| self.picked.country.is_some()).map(|country| country.regions.clone());
        let regions = regions.filter(|regions| !regions.is_empty()).map(|regions| {
            let mut names: Vec<hub_ui::Picked> = vec!["All regions".into()];
            names.extend(regions.iter().map(|region| region.name.clone().into()));
            let now = self.picked.region.as_ref();
            let selected =
                now.map_or(Some(0), |code| regions.iter().position(|region| region.code == *code).map(|i| i + 1));
            let this = cx.weak_entity();
            Choice::new("region", names, selected).label("Region").on_pick(move |index, _, cx| {
                let region = index.checked_sub(1).map(|index| regions[index].code.clone());
                let _ = this.update(cx, |this, cx| this.pick(Picked { region, ..this.picked.clone() }, cx));
            })
        });
        let more = country.map(|country| offered(country, self.picked.region.as_deref())).unwrap_or_default();
        let kinds = (!more.is_empty()).then(|| self.kinds(more, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(Field::new(&self.search, "Country").icon(Icon::Search))
            .child(self.places(&countries, cx))
            .children(regions)
            .children(kinds)
            .into_any_element()
    }
}

/// What there is in a country besides the public holidays.
fn offered(country: &Country, region: Option<&str>) -> Vec<ReadyMade> {
    let there = country.regions.iter().filter(|known| Some(known.code.as_str()) == region);
    country.more.iter().chain(there.flat_map(|region| &region.more)).cloned().collect()
}

/// The country a place is in, and the region if its address says so.
fn around<'a>(countries: &'a [Country], place: &Location) -> Option<(&'a Country, Option<(&'a str, &'a str)>)> {
    let country = countries.iter().find(|known| Some(&known.code) == place.country.as_ref())?;
    let parts: Vec<_> = place.address.split(',').map(|part| search_key(part.trim())).collect();
    let region = country.regions.iter().find(|region| parts.contains(&search_key(&region.name)));
    Some((country, region.map(|region| (region.code.as_str(), region.name.as_str()))))
}

pub fn home_country(cx: &gpui_kit::App) -> Option<String> {
    HomeLocation::get(cx)?.country.clone()
}

/// The two letters of a country as its flag.
pub fn flag(country: &str) -> String {
    let letter = |letter: char| char::from_u32(0x1f1e6 + (letter.to_ascii_uppercase() as u32).checked_sub(0x41)?);
    country.chars().filter_map(letter).collect()
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::calendar::Region;

    use super::*;

    #[test]
    fn knows_the_state_from_the_address() {
        let rajasthan = Region { code: "RJ".into(), name: "Rajasthan".into(), more: vec![] };
        let india = Country { code: "IN".into(), name: "India".into(), regions: vec![rajasthan], more: vec![] };
        let place = |address: &str| Location {
            address: address.into(),
            latitude: 26.9,
            longitude: 75.8,
            country: Some("IN".into()),
        };
        let countries = [india];
        let region = |address: &str| around(&countries, &place(address)).unwrap().1.map(|region| region.0);
        assert_eq!(region("Jaipur, Rajasthan, India"), Some("RJ"));
        assert_eq!(region("Jaipur, Rājasthān, India"), Some("RJ"));
        assert_eq!(region("Delhi, India"), None);
    }
}

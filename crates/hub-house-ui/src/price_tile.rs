//! What electricity costs now and in the next hours, for a widget.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, Pixels, Size, Window, div, px, relative};
use hub_ui::{ActiveStyle, HomeTile, StyledText, large_number, region, tile_name};
use hub_views::house::electricity::{PriceHour, is_flat};
use jiff::{Timestamp, tz::TimeZone};

use crate::{
    electricity::{ELECTRICITY, Prices, color},
    page::show_electricity,
};

/// From this width on, the hours have names.
const WIDE: Pixels = px(200.);
/// So many hours there are in it, from now on.
const HOURS: usize = 24;
const HOURS_IN_SMALL: usize = 12;

/// Whether the home has said what it pays, so that there is something to see.
pub fn has_price(cx: &mut App) -> bool {
    Prices::of(cx).read(cx).contract().is_some()
}

/// Draws a view again when the price is another one.
pub fn follow_price<V: 'static>(cx: &mut Context<V>) {
    let prices = Prices::of(cx);
    cx.observe(&prices, |_, _, cx| cx.notify()).detach();
}

/// None while nobody knows the price. Whoever shows it calls [`follow_price`] too.
pub fn price_widget(room: Size<Pixels>, cx: &mut App) -> Option<AnyElement> {
    let prices = Prices::of(cx);
    let (price, days) = (prices.read(cx).now()?, prices.read(cx).days());
    let style = cx.style();
    let is_wide = HomeTile::inside(room).width >= WIDE;
    let is_flat = is_flat(&days);
    // The hours after that are in the graph.
    let words = match (is_flat, price.in_short()) {
        (true, _) => "The same price all day",
        (false, "") => "Normal price",
        (false, short) => short,
    };
    let (amount, currency) = price.price.split_once(' ').unwrap_or((&price.price, ""));
    let unit = [currency, "per kWh"].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
    let unit = if is_wide || currency.is_empty() { unit.join(" ") } else { currency.to_owned() };
    let figure = div()
        .flex()
        .flex_none()
        .items_baseline()
        .gap(px(5.))
        .child(large_number(amount.to_owned(), px(30.), cx))
        .child(div().text_caption(&style).whitespace_nowrap().child(unit));
    let words = div().text_caption(&style).line_clamp(2).text_ellipsis().child(words.to_owned());
    let said = format!("{ELECTRICITY}, {} per kWh. {}", price.price, price.about);
    let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| show_electricity(cx);
    let tile = HomeTile::new("electricity", said, go).child(tile_name(ELECTRICITY, None, cx));
    if is_flat {
        return Some(tile.child(div().flex_1()).child(figure).child(words).into_any_element());
    }
    let now = Timestamp::now();
    let next: Vec<PriceHour> = days
        .iter()
        .flat_map(|day| &day.hours)
        .filter(|hour| hour.all.until > now)
        .take(if is_wide { HOURS } else { HOURS_IN_SMALL })
        .cloned()
        .collect();
    Some(match is_wide {
        true => {
            let top = div().flex().flex_none().items_center().justify_between().gap(px(14.)).child(figure);
            let top = top.child(div().min_w_0().text_right().child(words));
            tile.child(top).child(bars(&next, cx).mt(px(8.))).child(times(&next, cx)).into_any_element()
        }
        false => tile.child(bars(&next, cx).mb(px(4.))).child(figure).child(words).into_any_element(),
    })
}

/// How each hour compares with the others, as high as there is room.
fn bars(hours: &[PriceHour], cx: &App) -> Div {
    let style = cx.style();
    let prices = || hours.iter().map(PriceHour::price);
    let (low, high) = (prices().fold(0., f64::min), prices().fold(f64::EPSILON, f64::max));
    let share = |amount: f64| (amount / (high - low)) as f32;
    let bars = hours.iter().map(|hour| {
        let (price, zero) = (hour.price(), share(-low));
        let height = share(price.abs()).max(0.03);
        let bar = div().absolute().left_0().right_0().h(relative(height)).rounded(px(2.)).bg(color(hour.level, &style));
        let bar = bar.bottom(relative(if price < 0. { zero - height } else { zero }));
        div().relative().flex_1().h_full().child(bar)
    });
    div().flex().flex_1().min_h_0().gap(px(2.)).children(bars)
}

/// The time below every sixth hour.
fn times(hours: &[PriceHour], cx: &App) -> Div {
    let (style, zone) = (cx.style(), TimeZone::system());
    let count = hours.len() as f32;
    let times = hours.iter().enumerate().filter_map(|(index, hour)| {
        let at = zone.to_datetime(hour.all.from).time().hour();
        // At the very end, there is no room for it.
        (at % 6 == 0 && index + 2 < hours.len()).then(|| {
            let name = div().absolute().left(relative(index as f32 / count)).whitespace_nowrap().text_fine(&style);
            name.child(region().hour(at))
        })
    });
    div().relative().flex_none().h(px(14.)).mt(px(3.)).children(times)
}

//! The weather in one line, for Home.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Role, Task, Window, div, px};
use hub_app::{HomeLocation, Loaded, go_to};
use hub_client::protocol::weather::Forecast;
use hub_ui::{ActiveStyle, Icon, StyledText, region};
use jiff::{Timestamp, tz::TimeZone};

use crate::{TOPICS, WEATHER, words};

/// What it is like outside, and when the sun comes up or goes down next. A click opens the forecast. It has no surface
/// of its own, and nothing in it while nobody has said where home is.
pub struct WeatherLine {
    forecast: Loaded<Option<Forecast>>,
    _clock: Task<()>,
}

impl WeatherLine {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let call = |session: hub_client::Session| async move { session.forecast(None).await };
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.forecast, call);
        cx.observe_global::<HomeLocation>(|_, cx| cx.notify()).detach();
        Self { forecast: Loaded::Loading, _clock: every_minute(cx) }
    }
}

/// Draws a view again every minute, because time goes on.
pub fn every_minute<V: 'static>(cx: &mut Context<V>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        }
    })
}

impl Render for WeatherLine {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let now = Timestamp::now();
        let zone = TimeZone::system();
        let weather = self.forecast.ready().and_then(|forecast| forecast.as_ref()?.at(now));
        let turn = HomeLocation::get(cx).and_then(|at| words::next_turn(now, &zone, at.latitude, at.longitude));
        if weather.is_none() && turn.is_none() {
            return div().into_any_element();
        }
        let part =
            |icon: Icon, text: String| div().flex().items_center().gap(px(7.)).child(icon.size(px(20.))).child(text);
        let mut said = Vec::new();
        let sky = weather.map(|hour| {
            let temperature = region().temperature(hour.temperature);
            said.push(format!("{temperature}, {}", hour.sky.words()));
            part(words::icon(hour.sky, hour.night), temperature)
        });
        let sun = turn.map(|(at, up)| {
            let (icon, name) = if up { ("sunrise", "Sunrise") } else { ("sunset", "Sunset") };
            let at = words::clock(at, &zone);
            said.push(format!("{name} {at}"));
            part(Icon::Named(icon), at)
        });
        let c = &style.colors;
        div()
            .id("weather-line")
            .role(Role::Link)
            .aria_label(said.join(". "))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .px(px(10.))
            .py(px(5.))
            .mx(px(-10.))
            .rounded(style.metrics.control_radius)
            .cursor_pointer()
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(|_, _, cx| go_to(WEATHER.id, cx))
            .text_body(&style)
            .text_size(px(15.))
            .children(sky)
            .children(sun)
            .into_any_element()
    }
}

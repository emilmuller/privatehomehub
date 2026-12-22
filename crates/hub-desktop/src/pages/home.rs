use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, EventEmitter, Window, div, px, white};
use hub_app::{
    Account, Loaded,
    words::{ago, capital},
};
use hub_client::protocol::{Device, PersonSummary, RestorePoint, Role};
use hub_ui::{ActiveStyle, Avatar, Button, Card, House, Icon, StyledText};
use jiff::ZonedDateTime;

use super::PAGE_WIDTH;
use crate::{hub_details::hub_details, shell::Place};

/// Where you land: a warm welcome and how the home is doing.
pub struct Home {
    house: Entity<House>,
    people: Loaded<Vec<PersonSummary>>,
    devices: Loaded<Vec<Device>>,
    restore_points: Loaded<Vec<RestorePoint>>,
    shows_details: bool,
}

/// Emitted when somebody wants to see more of something.
impl EventEmitter<Place> for Home {}

impl Home {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let Account { session, me } = cx.global::<Account>().clone();
        let calls = (session.clone(), session.clone(), session);
        Loaded::fetch(cx, |this: &mut Self| &mut this.people, async move { calls.0.people().await });
        Loaded::fetch(cx, |this: &mut Self| &mut this.devices, async move { calls.1.devices().await });
        if me.role == Role::Owner {
            let call = async move { calls.2.restore_points().await };
            Loaded::fetch(cx, |this: &mut Self| &mut this.restore_points, call);
        }
        Self {
            house: cx.new(|cx| House::new(House::banner(), true, cx)),
            people: Loaded::Loading,
            devices: Loaded::Loading,
            restore_points: Loaded::Loading,
            shows_details: false,
        }
    }

    fn banner(&self, cx: &Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let now = ZonedDateTime::now();
        let name = &cx.global::<Account>().me.person.name;
        let first_name = name.split_whitespace().next().unwrap_or(name);
        let greeting = match now.hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        let on_picture = |this: gpui_kit::Div| {
            // Words on a picture need a little shade behind them, whatever the sky does.
            this.text_color(white())
        };
        div()
            .relative()
            .flex_none()
            .w_full()
            .h(px(250.))
            .overflow_hidden()
            .when(style.platform == hub_ui::Platform::Windows, |this| this.rounded_tl(style.metrics.card_radius))
            .child(div().absolute().inset_0().child(self.house.clone()))
            .child(div().absolute().inset_0().bg(gpui_kit::linear_gradient(
                90.,
                gpui_kit::linear_color_stop(gpui_kit::black().opacity(0.38), 0.),
                gpui_kit::linear_color_stop(gpui_kit::black().opacity(0.), 0.55),
            )))
            .child(
                div()
                    .absolute()
                    .left(px(40.))
                    .top(px(72.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(on_picture(div().text_display(&style)).child(format!("{greeting}, {first_name}")))
                    .child(
                        on_picture(div().text_body(&style)).opacity(0.86).child(now.strftime("%A %-d %B").to_string()),
                    ),
            )
    }

    fn people(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        self.tile(Icon::People, "People", Place::People, cx).child(self.people.show(cx, |people| {
            let count = people.len();
            let words = match count {
                1 => "Only you so far. Invite the others at home.".to_owned(),
                _ => format!("{count} people"),
            };
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(div().flex().gap(px(6.)).children(
                    people.iter().take(8).map(|person| Avatar::new(person.person.name.clone()).size(px(36.))),
                ))
                .child(div().text_caption(&style).child(words))
                .into_any_element()
        }))
    }

    fn devices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        self.tile(Icon::Devices, "Your devices", Place::Devices, cx).child(self.devices.show(cx, |devices| {
            let this_one = devices.iter().find(|device| device.current).map(|device| device.name.clone());
            let words = match devices.len() {
                1 => "Signed in on this device only".to_owned(),
                count => format!("Signed in on {count} devices"),
            };
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_subtitle(&style).truncate().child(this_one.unwrap_or_default()))
                .child(div().text_caption(&style).child(words))
                .into_any_element()
        }))
    }

    fn restore_points(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        self.tile(Icon::History, "Restore points", Place::RestorePoints, cx).child(self.restore_points.show(
            cx,
            |points| {
                let newest = points.iter().map(|point| point.created_at).max();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_subtitle(&style)
                            .truncate()
                            .child(newest.map_or("None yet".to_owned(), |moment| capital(&ago(moment)))),
                    )
                    .child(div().text_caption(&style).child(match points.len() {
                        1 => "1 point to go back to".to_owned(),
                        count => format!("{count} points to go back to"),
                    }))
                    .into_any_element()
            },
        ))
    }

    /// A card that leads somewhere.
    fn tile(&self, icon: Icon, title: &'static str, place: Place, cx: &mut Context<Self>) -> gpui_kit::Div {
        let style = cx.style();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(220.))
            .min_h(px(132.))
            .gap(px(14.))
            .p(px(16.))
            .rounded(style.metrics.card_radius)
            .border_1()
            .border_color(style.colors.card_border)
            .bg(style.colors.card)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon.size(px(16.)).text_color(style.colors.accent_text))
                    .child(div().flex_1().text_strong(&style).child(title))
                    .child(
                        Button::icon_only(title, Icon::Forward, format!("Open {title}"))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(place))),
                    ),
            )
    }

    fn hub(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let Account { session, me } = cx.global::<Account>().clone();
        Card::new()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(Icon::Shield.size(px(24.)).text_color(style.colors.success))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_strong(&style).truncate().child(format!("{} is up and running", me.hub.name)))
                            .child(div().text_caption(&style).child("Your data stays on your own hub, and everything between it and this device is encrypted.")),
                    )
                    .child(
                        Button::new("details", if self.shows_details { "Hide details" } else { "Details" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shows_details = !this.shows_details;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.shows_details, |this| {
                this.child(
                    div().pt(px(12.)).border_t_1().border_color(style.colors.divider).child(hub_details(session.hub(), cx)),
                )
            })
    }
}

impl Render for Home {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.global::<Account>().me.role == Role::Owner;
        div().id("home").size_full().overflow_y_scroll().child(self.banner(cx)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .px(px(40.))
                .py(px(28.))
                .max_w(PAGE_WIDTH + px(80.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(16.))
                        .child(self.people(cx))
                        .child(self.devices(cx))
                        .when(owner, |this| this.child(self.restore_points(cx))),
                )
                .child(self.hub(cx)),
        )
    }
}

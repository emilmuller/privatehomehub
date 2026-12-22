use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, EventEmitter, Window, div, px};
use hub_app::Account;
use hub_client::protocol::Role;
use hub_ui::{ActiveStyle, Avatar, Button, Icon, Platform, StyledText, TitleBar, logo, nav_item};

use crate::{
    desktop::Going,
    pages::{Devices, Home, People, RestorePoints},
};

/// The inside of the hub: places to go on the left, and the one you are at on the right.
pub struct Shell {
    place: Place,
    page: Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Home,
    People,
    Devices,
    RestorePoints,
}

impl Place {
    fn icon(self) -> Icon {
        match self {
            Self::Home => Icon::Home,
            Self::People => Icon::People,
            Self::Devices => Icon::Devices,
            Self::RestorePoints => Icon::History,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::People => "People",
            Self::Devices => "Your devices",
            Self::RestorePoints => "Restore points",
        }
    }
}

/// The page on show. Pages are made when somebody goes there, so what they show is always fresh.
enum Page {
    Home(Entity<Home>),
    People(Entity<People>),
    Devices(Entity<Devices>),
    RestorePoints(Entity<RestorePoints>),
}

impl EventEmitter<Going> for Shell {}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let page = Self::open(Place::Home, window, cx);
        Self { place: Place::Home, page }
    }

    fn open(place: Place, window: &mut Window, cx: &mut Context<Self>) -> Page {
        match place {
            Place::Home => {
                let home = cx.new(|cx| Home::new(window, cx));
                cx.subscribe_in(&home, window, |this, _, place, window, cx| this.go_to(*place, window, cx)).detach();
                Page::Home(home)
            }
            Place::People => Page::People(cx.new(|cx| People::new(window, cx))),
            Place::Devices => Page::Devices(cx.new(Devices::new)),
            Place::RestorePoints => Page::RestorePoints(cx.new(|cx| RestorePoints::new(window, cx))),
        }
    }

    fn go_to(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.place = place;
        self.page = Self::open(place, window, cx);
        cx.notify();
    }

    fn navigation(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let me = cx.global::<Account>().me.clone();
        let mut places = vec![Place::Home, Place::People, Place::Devices];
        if me.role == Role::Owner {
            places.push(Place::RestorePoints);
        }
        let items: Vec<AnyElement> = places
            .into_iter()
            .map(|place| {
                let go = cx.listener(move |this, _, window, cx| this.go_to(place, window, cx));
                nav_item(place.name(), place.icon(), place.name(), self.place == place, cx, go).into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(style.metrics.nav_width)
            .h_full()
            .px(px(8.))
            .pb(px(8.))
            .gap(px(4.))
            .children(items)
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pl(px(8.))
                    .child(Avatar::new(me.person.name.clone()).size(px(32.)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_body(&style).truncate().child(me.person.name))
                            .child(div().text_caption(&style).truncate().child(me.username)),
                    )
                    .child(
                        Button::icon_only("sign-out", Icon::SignOut, "Sign out")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Going::Out))),
                    ),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let hub = cx.global::<Account>().me.hub.name.clone();
        let page = match &self.page {
            Page::Home(page) => page.clone().into_any_element(),
            Page::People(page) => page.clone().into_any_element(),
            Page::Devices(page) => page.clone().into_any_element(),
            Page::RestorePoints(page) => page.clone().into_any_element(),
        };
        div().flex().flex_col().size_full().child(TitleBar::new().child(logo(px(16.))).child(hub)).child(
            div().flex().flex_1().min_h_0().child(self.navigation(cx)).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .bg(style.colors.layer)
                    .border_color(style.colors.layer_border)
                    .border_l_1()
                    .border_t_1()
                    .when(style.platform == Platform::Windows, |this| this.rounded_tl(style.metrics.card_radius))
                    .child(page),
            ),
        )
    }
}

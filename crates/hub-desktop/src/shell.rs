use gpui_kit::prelude::*;
use gpui_kit::{AnyView, Context, Entity, EventEmitter, Window, div, px};
use hub_app::{Account, Destination, Section};
use hub_ui::{
    ActiveStyle, Avatar, Backdrop, Button, Icon, NavItem, Navigation, StyledText, TitleBar, logo,
    motion::{ARRIVE, Rise},
};

use crate::{desktop::Going, pages};

/// Everything there is to see, in the order of the list on the left. A new feature adds its section here.
pub const SECTIONS: &[Section] = &[
    pages::HOME,
    hub_chat_ui::ASSISTANT,
    hub_calendar_ui::CALENDAR,
    hub_files_ui::PHOTOS,
    pages::PEOPLE,
    pages::DEVICES,
    hub_apps_ui::CONNECTED_APPS,
    pages::RESTORE_POINTS,
];

/// The inside of the hub: places to go on the left, and the one you are at on the right.
pub struct Shell {
    section: &'static str,
    page: AnyView,
    /// Counts the pages, so that each one moves into view.
    visit: usize,
    backdrop: Entity<Backdrop>,
}

impl EventEmitter<Going> for Shell {}

impl Shell {
    pub fn new(backdrop: Entity<Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_global_in::<Destination>(window, |this, window, cx| {
            let wanted = std::mem::take(&mut cx.global_mut::<Destination>().0);
            if let Some(section) = wanted.and_then(|id| SECTIONS.iter().find(|section| section.id == id)) {
                this.open(section, window, cx);
            }
        })
        .detach();
        let first = &SECTIONS[0];
        Self { section: first.id, page: (first.open)(window, cx), visit: 0, backdrop }
    }

    fn open(&mut self, section: &Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section.id;
        self.page = (section.open)(window, cx);
        self.visit += 1;
        // The house is what Home is about. Everywhere else it stays in the background.
        self.backdrop.update(cx, |backdrop, cx| backdrop.focus(section.id == pages::HOME.id, cx));
        cx.notify();
    }

    fn navigation(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let me = cx.global::<Account>().me.clone();
        let items: Vec<NavItem> = SECTIONS
            .iter()
            .filter(|section| section.is_for_me(cx))
            .map(|section| {
                let go = cx.listener(move |this, _, window, cx| this.open(section, window, cx));
                NavItem::new(section.id, section.icon, section.name, go).selected(self.section == section.id)
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(style.metrics.nav_width)
            .h_full()
            .px(px(12.))
            .pt(px(12.))
            .pb(px(14.))
            .child(Navigation::new(items))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .pl(px(8.))
                    .child(Avatar::new(me.person.name.clone()).size(px(36.)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_strong(&style).truncate().child(me.person.name))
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
        let hub = cx.global::<Account>().me.hub.name.clone();
        let page = div().size_full().child(self.page.clone()).rise(("page", self.visit), 0);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(TitleBar::new().child(logo(px(16.))).child(hub))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.navigation(cx))
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(page)),
            )
            .rise_for(ARRIVE, 0., "inside", 0)
    }
}

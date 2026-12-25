//! Shows everything that is made of glass, over a photo that moves behind it and over a plain page.
//!
//! ```sh
//! cargo run -p hub-ui --example glass -- autumn         # or another photo of hub-scenes, or `page`
//! HUB_THEME=light HUB_GLASS=1 cargo run -p hub-ui --example glass -- page
//! ```

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Hsla, ObjectFit, Pixels, Point, SharedString, Window, WindowBounds, div,
    img, point, px, size,
};
use hub_ui::{
    ActiveStyle, Button, Glass, Icon, OnGlass, Picked, RightClickMenu, Segmented, StyledText, Touch, floats, glass,
    menu_layer, over_photo, pane, raised, sheet, window_options,
};

struct Gallery {
    /// A photo, or nothing for a page with words.
    photo: Option<SharedString>,
    pointer: Point<Pixels>,
    picked: usize,
}

impl Gallery {
    fn behind(&self, cx: &App) -> AnyElement {
        let style = cx.style();
        let Some(photo) = self.photo.clone() else {
            let words = "The boat leaves at nine. Somebody has to bring the rope, the small anchor and the sandwiches. ";
            let line = |at: usize| {
                let color = Hsla { h: at as f32 / 26., s: 0.7, l: 0.55, a: 1. };
                let dot = div().flex_none().size(px(14.)).rounded_full().bg(color);
                div().flex().items_center().gap(px(10.)).text_body(&style).child(dot).child(words.repeat(3))
            };
            let page = div().size_full().overflow_hidden().bg(style.colors.on_pane(style.colors.pane)).p(px(20.));
            return page.flex().flex_col().gap(px(9.)).children((0..26).map(line)).into_any_element();
        };
        let path = std::path::PathBuf::from(photo.to_string());
        img(path).size_full().object_fit(ObjectFit::Cover).into_any_element()
    }
}

fn labelled(glass: Glass, name: &str, cx: &App) -> Div {
    let style = cx.style();
    div()
        .w(px(190.))
        .h(px(104.))
        .p(px(14.))
        .flex()
        .flex_col()
        .on_glass(glass)
        .child(div().relative().text_strong(&style).child(name.to_owned()))
        .child(div().relative().text_note(&style).child("Dinner at six"))
        .child(div().relative().text_caption(&style).text_color(style.colors.text_tertiary).child("Yesterday, 18:20"))
}

impl Gallery {
    fn all(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let radius = px(20.);
        let glasses = [
            (glass(radius).thick(0.), "Thin"),
            (glass(radius), "Regular"),
            (glass(radius).thick(1.), "Thick"),
            (glass(radius).tinted(c.accent.opacity(0.5)), "Tinted"),
            (glass(radius).tinted(c.danger.opacity(0.8)), "Warning"),
        ];
        let row = || div().flex().gap(px(16.)).items_start();
        let old: [(&str, AnyElement); 3] = [
            ("pane", pane(radius).into_any_element()),
            ("sheet", sheet(radius).into_any_element()),
            ("raised", raised(radius).into_any_element()),
        ];
        let buttons = row()
            .p(px(12.))
            .on_glass(glass(px(26.)))
            .child(div().relative().child(Button::new("first", "Turn on").primary()))
            .child(div().relative().child(Button::new("second", "Version history")))
            .child(div().relative().child(Button::icon_only("third", Icon::Search, "Search")))
            .child(div().relative().child(Segmented::new(
                "ways",
                &["Day", "Week", "Month"],
                self.picked,
                cx.processor(|this, picked, _, cx| {
                    this.picked = picked;
                    cx.notify();
                }),
            )));
        let menu = floats().p(px(5.)).w(px(230.)).flex().flex_col().children(
            [(Icon::Edit, "Rename"), (Icon::Heart, "Share"), (Icon::Close, "Delete")].map(|(icon, name)| {
                let row = div().relative().flex().items_center().gap(px(10.)).px(px(10.)).h(px(30.)).text_body(&style);
                row.child(icon.size(px(16.))).child(name)
            }),
        );
        let middle = point(px(95.), px(52.));
        div()
            .absolute()
            .inset_0()
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(row().children(glasses.map(|(glass, name)| labelled(glass, name, cx))))
            .child(row().children(old.map(|(name, ground)| {
                let card = div().relative().w(px(190.)).h(px(84.)).p(px(14.)).child(ground);
                card.child(div().relative().text_strong(&style).child(name))
                    .child(div().relative().text_note(&style).child("Dinner at six"))
            })))
            .child(buttons)
            .child(
                row()
                    .child(menu)
                    .child(labelled(glass(radius).touched(Touch { at: middle, much: 1. }), "Touched", cx))
                    .child(div().size(px(120.)).on_glass(glass(px(60.)).clear()))
                    .child(labelled(glass(px(4.)), "Little corners", cx)),
            )
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = match self.photo {
            Some(_) => over_photo(cx, |cx| self.all(cx)).into_any_element(),
            None => self.all(cx).into_any_element(),
        };
        div()
            .id("gallery")
            .size_full()
            .relative()
            .child(self.behind(cx))
            .child(all)
            .on_mouse_move(cx.listener(|this, event: &gpui_kit::MouseMoveEvent, _, cx| {
                this.pointer = event.position;
                cx.notify();
            }))
            .child(
                div()
                    .absolute()
                    .left(self.pointer.x - px(70.))
                    .top(self.pointer.y - px(28.))
                    .w(px(140.))
                    .h(px(56.))
                    .on_glass(glass(px(28.))),
            )
            .right_click_menu(|_, _| {
                let options = ["Rename", "Share", "Delete"].map(Picked::from).to_vec();
                (options, |_, _: &mut Window, _: &mut App| {})
            })
            .children(menu_layer(window, cx))
    }
}

fn main() {
    tracing_subscriber::fmt().with_max_level(tracing::Level::INFO).init();
    let what = std::env::args().nth(1).unwrap_or_else(|| "autumn".into());
    let photo = (what != "page").then(|| format!("{}/../hub-scenes/photos/{what}.jpg", env!("CARGO_MANIFEST_DIR")));
    gpui_kit::application().with_assets(hub_ui::Assets).run(move |cx| {
        hub_ui::init(cx);
        cx.activate(true);
        let place = Bounds { origin: point(px(20.), px(20.)), size: size(px(1100.), px(700.)) };
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(place)),
            ..window_options()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            window.set_window_title("Test copy: glass");
            cx.new(|cx| {
                hub_ui::Style::follow_system(window, cx).into_iter().for_each(|it| it.detach());
                Gallery { photo: photo.map(Into::into), pointer: point(px(940.), px(560.)), picked: 1 }
            })
        })
        .detach();
    });
}

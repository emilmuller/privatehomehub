//! Shows pictures of what there is to see over a place, without a hub:
//! `cargo run -p hub-astronomy-ui --example look -- 59.91 10.75 Europe/Oslo 2027-01-01 2028-01-01 [Words in the title …]`

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window, WindowBounds, WindowOptions, div, px, size};
use hub_astronomy::Place;
use hub_astronomy_ui::SkyPicture;
use hub_ui::{ActiveStyle, StyledText};
use jiff::tz::TimeZone;

struct Look(Vec<(String, Entity<SkyPicture>)>);

impl Render for Look {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let pictures = self.0.iter().map(|(title, picture)| {
            let words = div().text_body(&style).child(title.clone());
            div().w(px(372.)).flex().flex_col().gap(px(6.)).child(words).child(picture.clone())
        });
        div().size_full().bg(style.colors.pane).flex().flex_wrap().gap(px(20.)).p(px(20.)).children(pictures)
    }
}

fn main() {
    let asked: Vec<String> = std::env::args().skip(1).collect();
    let [latitude, longitude, zone, from, to, titles @ ..] = &asked[..] else { panic!("see the top of this file") };
    let place = Place {
        latitude: latitude.parse().expect("a latitude"),
        longitude: longitude.parse().expect("a longitude"),
        zone: TimeZone::get(zone).expect("a time zone"),
        region: hub_ui::region().clone(),
    };
    let events = hub_astronomy::between(from.parse().expect("a day"), to.parse().expect("a day"), &place);
    let is_asked = |title: &str| titles.is_empty() || titles.iter().any(|words| title.contains(words.as_str()));
    let scenes = events.iter().filter(|event| is_asked(&event.title));
    let scenes: Vec<_> =
        scenes.filter_map(|event| Some((format!("{} · {}", event.title, event.hint), event.scene(&place)?))).collect();
    gpui_kit::application().with_assets(hub_ui::Assets).run(move |cx| {
        hub_ui::init(cx);
        let bounds = WindowBounds::centered(None, size(px(1200.), px(960.)), cx);
        let options = WindowOptions { window_bounds: Some(bounds), ..Default::default() };
        let opening = gpui_kit::open_window(options, cx, move |_, cx| {
            let pictures = scenes.into_iter().map(|(title, scene)| (title, cx.new(|_| SkyPicture::new(&scene))));
            let pictures = pictures.collect();
            cx.new(|_| Look(pictures))
        });
        cx.spawn(async move |_| opening.await.map(drop)).detach_and_log_err(cx);
    });
}

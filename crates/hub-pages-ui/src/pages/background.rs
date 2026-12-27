use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Role, SharedString, Toggled, Window, div, px};
use hub_app::{Account, For, HomeBackground, Loaded, Part, Section, Seen, awaited, on_awaited, on_change};
use hub_client::{
    Session,
    protocol::{
        HomePhotos, WallPhoto,
        background::{Background, Scene},
        front::HomeKind,
    },
};
use hub_day_ui::Front;
use hub_files_ui::{Pictures, choose_one_photo, photo_filling};
use hub_ui::{
    ActiveStyle, Button, CARD_EDGE, Icon, KeyboardFocus, PAGE_WIDTH, ScenePreview, StyledText, heading,
    live::{self, Trouble},
    page, page_width,
};

use crate::device::device;

pub const BACKGROUND: Section = Section::new("background", "Background", Icon::Named("wallpaper"), |window, cx| {
    cx.new(|cx| BackgroundPage::new(window, cx)).into()
})
.seen(Seen::App)
.setting()
.also("wallpaper, picture behind, desktop picture, home picture, bakgrunn, bakgrunnsbilde")
.parts(&[PHOTO, SCENE]);

const PHOTO: Part = Part::of(OF_THE_DAY, Icon::Photos);
const SCENE: Part = Part::of(SCENES, Icon::Named("wallpaper"));

const OF_THE_DAY: &str = "Photo of the day";
const SCENES: &str = "Scenes";

/// Space between two pictures to choose from.
const GAP: f32 = 16.;
/// How far the ring around the chosen picture goes beyond it. The pictures line up with the text of the page, not the ring.
const RING: f32 = 6.;

/// What is behind Home and the sign-in: a photo of the hub, or one of the scenes, which move as soon as somebody points
/// at them.
struct BackgroundPage {
    scenes: Vec<(Scene, Entity<ScenePreview>)>,
    pictures: Entity<Pictures>,
    /// The best photos for today, and the one that this person chose.
    today: Loaded<HomePhotos>,
    chosen: Loaded<HomePhotos>,
    front: Entity<Front>,
}

/// Something to choose.
struct Choice {
    name: &'static str,
    about: SharedString,
    picture: AnyElement,
    is_chosen: bool,
}

impl BackgroundPage {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        Trouble::observe(cx, |_, cx| cx.notify()).detach();
        on_awaited(cx);
        cx.observe_global::<HomeBackground>(|this, cx| this.show_chosen(cx)).detach();
        on_change(cx, &["home_photos", "files"], |this, cx| this.show_chosen(cx));
        let today = |session: Session| async move { session.photos_of_the_day(None).await };
        Loaded::follow(cx, &["home_photos", "files"], |this: &mut Self| &mut this.today, today);
        let pictures = Pictures::of(cx);
        let scenes = Scene::ALL.map(|scene| (scene, cx.new(|cx| ScenePreview::new(scene, cx)))).into();
        let front = Front::of(cx);
        cx.observe(&front, |_, _, cx| cx.notify()).detach();
        let (today, chosen) = (Loaded::Loading, Loaded::Loading);
        let mut page = Self { scenes, pictures, today, chosen, front };
        page.show_chosen(cx);
        page
    }

    /// Finds out what the chosen photo looks like.
    fn show_chosen(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Background::Photo(photo) = HomeBackground::get(cx) else { return };
        let session = Account::session(cx);
        let ask = async move { session.photos_of_the_day(Some(photo)).await };
        Loaded::fetch(cx, |this: &mut Self| &mut this.chosen, ask);
    }

    /// The first photo of a list, or what stands for it as long as there is none.
    fn photo(&self, photos: &Loaded<HomePhotos>, window: &mut Window, cx: &mut App) -> AnyElement {
        if let Some(first) = photos.ready().and_then(|all| all.photos.first()) {
            let first = first.photo.clone();
            return photo_filling(&first, true, px(0.), &self.pictures, window, cx);
        }
        let c = &cx.style().colors;
        let icon = Icon::Photos.size(px(32.)).text_color(c.text_tertiary);
        div().size_full().flex().items_center().justify_center().bg(c.subtle_hover).child(icon).into_any_element()
    }

    fn shown(&self, cx: &App) -> Option<Background> {
        (!self.front.read(cx).has_no_background()).then(|| HomeBackground::get(cx))
    }

    /// What a tile does that chooses one, or none.
    fn choose(&self, background: Option<Background>) -> impl Fn(&mut Window, &mut App) + use<> {
        let front = self.front.clone();
        move |_, cx| {
            front.update(cx, |front, cx| match background {
                Some(background) => front.choose_background(background, cx),
                None => front.hide(HomeKind::Background.into(), cx),
            });
        }
    }

    fn photos(&self, window: &mut Window, cx: &mut Context<Self>) -> [AnyElement; 3] {
        let shown = self.shown(cx);
        let has_none = self.today.ready().is_some_and(|today| today.photos.is_empty());
        let of_the_day = Choice {
            name: OF_THE_DAY,
            about: match has_none {
                true => "The Earth until you add photos".into(),
                false => "A different photo every day".into(),
            },
            picture: self.photo(&self.today, window, cx),
            is_chosen: shown == Some(Background::PhotoOfTheDay),
        };
        let is_own = matches!(shown, Some(Background::Photo(_)));
        let own = Choice {
            name: "Your photo",
            about: if is_own { "Choose another photo" } else { "Choose a photo" }.into(),
            picture: self.photo(if is_own { &self.chosen } else { &Loaded::Loading }, window, cx),
            is_chosen: is_own,
        };
        let c = &cx.style().colors;
        let icon = Icon::Named("eye-off").size(px(32.)).text_color(c.text_tertiary);
        let picture = div().size_full().flex().items_center().justify_center().bg(c.subtle_hover).child(icon);
        let none = Choice {
            name: "None",
            about: "No picture".into(),
            picture: picture.into_any_element(),
            is_chosen: shown.is_none(),
        };
        let front = self.front.clone();
        let choose_own = move |window: &mut Window, cx: &mut App| {
            let front = front.clone();
            let take = move |photo: WallPhoto, cx: &mut App| {
                front.update(cx, |front, cx| front.choose_background(Background::Photo(photo.id), cx));
            };
            choose_one_photo("Choose a background", take, window, cx);
        };
        [
            tile("photo-of-the-day", of_the_day, self.choose(Some(Background::PhotoOfTheDay)), window, cx),
            tile("own-photo", own, choose_own, window, cx),
            tile("none", none, self.choose(None), window, cx),
        ]
    }

    fn scenes(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shown = self.shown(cx);
        let tiles = self.scenes.iter().map(|(scene, preview)| {
            let scene = *scene;
            let scene_of = Choice {
                name: scene.name(),
                about: awaited(For::Background(scene), cx).map_or(scene.about().into(), |awaited| awaited.short),
                picture: preview.clone().into_any_element(),
                is_chosen: shown == Some(Background::Scene(scene)),
            };
            tile(scene.id(), scene_of, self.choose(Some(Background::Scene(scene))), window, cx)
        });
        tiles.collect()
    }

    /// What others see of it. The sign-in shows it even if they want none anywhere else.
    fn who_sees_it(&self, cx: &App) -> SharedString {
        let has_none = self.shown(cx).is_none();
        let words = match HomeBackground::get(cx) {
            Background::PhotoOfTheDay if has_none => "The sign-in screen shows the Earth.",
            Background::Scene(scene) if has_none => {
                return format!("The sign-in screen still shows “{}”.", scene.name()).into();
            }
            Background::PhotoOfTheDay => "The sign-in screen shows the Earth instead, so your photos stay private.",
            Background::Photo(_) => {
                "The sign-in screen shows this photo too. Anyone who uses this computer can see it."
            }
            Background::Scene(_) => "The sign-in screen shows the same scene.",
        };
        words.into()
    }

    /// How to see the scenes move, or why they don't. The page says both in the same place, because whatever comes in
    /// above them moves the scene away that somebody points at.
    fn how_they_move(cx: &App) -> SharedString {
        if cx.reduce_motion() {
            return "Scenes don't move because animation effects are turned off in the settings of this computer."
                .into();
        }
        if !live::MOVES {
            return "Scenes don't move in a browser yet.".into();
        }
        Trouble::now(cx).map_or("Point at one to see it move.".into(), |trouble| trouble.text)
    }
}

/// A picture with its name below it. The chosen one has a frame.
fn tile(
    id: &'static str,
    choice: Choice,
    choose: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let radius = px(12.);
    let focus = KeyboardFocus::of(&id.into(), window, cx);
    let Choice { name, about, picture, is_chosen } = choice;
    let check = is_chosen.then(|| {
        let icon = Icon::Check.size(px(13.)).text_color(c.on_accent);
        let round = div().size(px(22.)).flex().items_center().justify_center().rounded_full().bg(c.accent_ground);
        div().absolute().top(px(10.)).right(px(10.)).child(round.child(icon))
    });
    let picture = div()
        .relative()
        .w_full()
        .aspect_ratio(16. / 9.)
        .rounded(radius)
        .overflow_hidden()
        .border_1()
        .border_color(c.edge)
        .child(picture);
    let frame = div()
        .relative()
        .p(px(3.))
        .rounded(radius + px(3.))
        .border_2()
        .border_color(if is_chosen { c.accent } else { c.accent.opacity(0.) })
        .child(picture)
        .children(check)
        .children(focus.ring(radius + px(3.), &style));
    div()
        .id(id)
        .role(Role::RadioButton)
        .aria_label(name)
        .aria_toggled(if is_chosen { Toggled::True } else { Toggled::False })
        .track_focus(&focus.handle)
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(4.))
        .cursor_pointer()
        .on_click(move |_, window, cx| choose(window, cx))
        .child(frame)
        .child(
            div()
                .px(px(RING))
                .child(div().truncate().text_strong(&style).child(name))
                .child(div().truncate().text_caption(&style).child(about)),
        )
        .into_any_element()
}

impl Render for BackgroundPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Next to the edges of the page there is some space.
        let room = (page_width(window, cx).as_f32() - 56.).min(PAGE_WIDTH.as_f32());
        let columns = ((room / 220.) as u16).clamp(1, 3);
        let grid = |tiles: Vec<AnyElement>| div().mx(px(-RING)).grid().grid_cols(columns).gap(px(GAP)).children(tiles);
        let photos = grid(self.photos(window, cx).into());
        let scenes = grid(self.scenes(window, cx));
        let words = match (device().has_home)(cx) {
            true => "What you see behind Home and when you sign in, on all your devices.",
            false => {
                "What you see behind the start window, the one with your apps, and when you sign in, on all your devices."
            }
        };
        let name = if (device().has_home)(cx) { "Open Home" } else { "Open start window" };
        let show = Button::new("show", name).on_click(|_, _, cx| (device().open_hub)(cx));
        let who = div().flex_1().min_w_0().text_note(&cx.style()).child(self.who_sees_it(cx));
        let who = div().flex().items_center().gap(px(16.)).px(CARD_EDGE).child(who).child(show);
        page(
            "background",
            "Background",
            words,
            div()
                .flex()
                .flex_col()
                .gap(px(26.))
                .child(div().flex().flex_col().gap(px(10.)).child(photos).child(who))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(heading(SCENES, Self::how_they_move(cx), cx))
                        .child(scenes),
                ),
            cx,
        )
    }
}

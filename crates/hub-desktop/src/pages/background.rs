use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Role, SharedString, Toggled, Window, div, px};
use hub_app::{Account, For, HomeBackground, Loaded, Part, Section, awaited, on_awaited, on_change};
use hub_client::{
    Session,
    protocol::{
        HomePhotos,
        background::{Background, Scene},
    },
};
use hub_files_ui::{Pictures, choose_one_photo, photo_filling};
use hub_ui::{
    ActiveStyle, Card, Icon, KeyboardFocus, PAGE_WIDTH, ScenePreview, StyledText, heading, live::Trouble, page,
    page_width, row, switch,
};

use crate::{desk, wallpaper::OnDesktop};

pub const BACKGROUND: Section = Section::new("background", "Background", Icon::Named("wallpaper"), |window, cx| {
    cx.new(|cx| BackgroundPage::new(window, cx)).into()
})
.setting()
.parts(if cfg!(windows) { &[PHOTO, SCENE, WALLPAPER] } else { &[PHOTO, SCENE] });

const PHOTO: Part = Part::of(OF_THE_DAY, Icon::Photos);
const SCENE: Part = Part::of(SCENES, Icon::Named("wallpaper"));
const WALLPAPER: Part = Part::of(ON_DESKTOP, Icon::Named("wallpaper"));

const ON_DESKTOP: &str = "Desktop wallpaper";
const OF_THE_DAY: &str = "Photo of the day";
const SCENES: &str = "Scenes";

/// Space between two pictures to choose from.
const GAP: f32 = 16.;
/// How far the ring around the chosen picture goes beyond it. The pictures line up with the text of the page, not the ring.
const RING: f32 = 6.;

/// What is behind Home, the sign-in and the desktop: a photo of the hub, or one of the scenes, which move as soon as
/// somebody points at them.
struct BackgroundPage {
    scenes: Vec<(Scene, Entity<ScenePreview>)>,
    pictures: Entity<Pictures>,
    /// The best photos for today, and the one that this person chose.
    today: Loaded<HomePhotos>,
    chosen: Loaded<HomePhotos>,
    on_desktop: Option<Entity<OnDesktop>>,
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
        let on_desktop = OnDesktop::of(cx);
        if let Some(on_desktop) = &on_desktop {
            cx.observe(on_desktop, |_, _, cx| cx.notify()).detach();
        }
        let mut page = Self { scenes, pictures, today: Loaded::Loading, chosen: Loaded::Loading, on_desktop };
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

    fn photos(&self, window: &mut Window, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let background = HomeBackground::get(cx);
        let has_none = self.today.ready().is_some_and(|today| today.photos.is_empty());
        let of_the_day = Choice {
            name: OF_THE_DAY,
            about: match has_none {
                true => "The Earth until you add photos".into(),
                false => "A different photo every day".into(),
            },
            picture: self.photo(&self.today, window, cx),
            is_chosen: background == Background::PhotoOfTheDay,
        };
        let is_own = matches!(background, Background::Photo(_));
        let own = Choice {
            name: "Your photo",
            about: if is_own { "Choose another photo" } else { "Choose a photo" }.into(),
            picture: self.photo(if is_own { &self.chosen } else { &Loaded::Loading }, window, cx),
            is_chosen: is_own,
        };
        let choose_own = |window: &mut Window, cx: &mut App| {
            choose_one_photo("Choose a background", |photo, cx| choose(Background::Photo(photo.id), cx), window, cx);
        };
        [
            tile("photo-of-the-day", of_the_day, |_, cx| choose(Background::PhotoOfTheDay, cx), window, cx),
            tile("own-photo", own, choose_own, window, cx),
        ]
    }

    fn scenes(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let background = HomeBackground::get(cx);
        let tiles = self.scenes.iter().map(|(scene, preview)| {
            let scene = *scene;
            let scene_of = Choice {
                name: scene.name(),
                about: awaited(For::Background(scene), cx).map_or(scene.about().into(), |awaited| awaited.short),
                picture: preview.clone().into_any_element(),
                is_chosen: background == Background::Scene(scene),
            };
            tile(scene.id(), scene_of, move |_, cx| choose(Background::Scene(scene), cx), window, cx)
        });
        tiles.collect()
    }

    /// The same on the desktop of this computer.
    fn on_desktop(&self, cx: &App) -> Option<Card> {
        let on_desktop = self.on_desktop.clone()?;
        let (on, words) = (on_desktop.read(cx).is_on(), on_desktop.read(cx).words(cx));
        let turn = move |on, _: &mut Window, cx: &mut App| on_desktop.update(cx, |it, cx| it.turn(on, cx));
        let icon = Icon::Named("wallpaper").size(px(24.)).text_color(cx.style().colors.text_secondary);
        let switch = switch("wallpaper", if on { "On" } else { "Off" }, on, cx, turn).into_any_element();
        Some(Card::new().flush().child(row(icon, ON_DESKTOP, words, vec![switch], true, cx)))
    }

    /// Who else sees it.
    fn who_sees_it(cx: &App) -> &'static str {
        match HomeBackground::get(cx) {
            Background::PhotoOfTheDay => "The sign-in screen shows the Earth instead, so your photos stay private.",
            Background::Photo(_) => {
                "The sign-in screen shows this photo too. Anyone who uses this computer can see it."
            }
            Background::Scene(_) => "The sign-in screen shows the same scene.",
        }
    }

    /// How to see the scenes move, or why they don't. The page says both in the same place, because whatever comes in
    /// above them moves the scene away that somebody points at.
    fn how_they_move(cx: &App) -> SharedString {
        if cx.reduce_motion() {
            return "Scenes don't move because animation effects are turned off in the settings of this computer."
                .into();
        }
        Trouble::now(cx).map_or("Point at one to see it move.".into(), |trouble| trouble.text)
    }
}

fn choose(background: Background, cx: &mut App) {
    HomeBackground::choose(background, cx);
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
        let round = div().size(px(22.)).flex().items_center().justify_center().rounded_full().bg(c.accent);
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
        let who = div().text_note(&cx.style()).child(Self::who_sees_it(cx));
        let words = match desk::has_home(cx) {
            true => "What you see behind Home and when you sign in, on all your devices.",
            false => "What you see when you sign in, on all your devices.",
        };
        page(
            "background",
            "Background",
            words,
            div()
                .flex()
                .flex_col()
                .gap(px(26.))
                .children(self.on_desktop(cx))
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

//! How the app looks on this computer. A small file, because it has to be right before anybody has signed in.

use std::{fs, io, path::PathBuf};

use gpui_kit::{App, BorrowAppContext, Global};
use hub_app::{Account, HomeBackground, own_folder};
use hub_client::protocol::background::{Background, Scene};
use hub_ui::{
    AccentColor, Appearance, EffectsChoice, IconStyle, Place, ReadingFont, TextSize, Transparency, choose_effects,
    effects_choice, home_place, init_effects, remember_glass_in, set_place,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use hub_app::folder;

/// In the folder of each person.
const TEXT: &str = "text-size.json";
const FONT: &str = "reading-font.json";

/// Whether the icons at the bottom of Home grow around the pointer, as in the Dock of a Mac.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Magnification {
    #[default]
    On,
    Off,
}

impl Global for Magnification {}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Look {
    appearance: Appearance,
    accent: AccentColor,
    transparency: Transparency,
    icons: IconStyle,
    magnification: Magnification,
    effects: EffectsChoice,
    /// For whoever used the app last. Everybody has their own once they are in.
    text: TextSize,
    /// The same.
    font: ReadingFont,
    /// Where the sun shone last, so that it does not jump when somebody comes in. Rounded, because anybody can read it.
    sky: Option<Place>,
    /// Whether somebody was told that the app goes on by the clock when all its windows are closed.
    said_it_stays: bool,
    /// Whether this computer hangs on the wall and shows Home in full screen.
    is_on_wall: bool,
    /// The background of whoever used the app last, and which account that was.
    background: Background,
    background_of: Option<Uuid>,
    /// Whether something else than a scene was behind Home last, such as a photo.
    no_scene_on_home: bool,
}

/// The same, while the app runs.
struct Noted {
    is_on_wall: bool,
    said_it_stays: bool,
    no_scene_on_home: bool,
}

impl Global for Noted {}

pub fn init(cx: &mut App) {
    let look = load();
    cx.set_global(look.appearance);
    cx.set_global(look.accent);
    cx.set_global(look.transparency);
    cx.set_global(look.icons);
    cx.set_global(look.magnification);
    if let Some(folder) = folder() {
        remember_glass_in(folder.join("trying-glass"));
    }
    init_effects(look.effects, folder().map(|folder| folder.join("effects.json")), cx);
    cx.set_global(look.text);
    cx.set_global(look.font);
    set_place(look.sky, cx);
    HomeBackground::init(look.background, look.background_of, cx);
    let Look { is_on_wall, said_it_stays, no_scene_on_home, .. } = look;
    cx.set_global(Noted { is_on_wall, said_it_stays, no_scene_on_home });
    cx.observe_global::<HomeBackground>(|cx| save(cx)).detach();
    cx.observe_global::<Account>(|cx| {
        if Account::is_in(cx) {
            show::<TextSize>(own(TEXT, cx), cx);
            show::<ReadingFont>(own(FONT, cx), cx);
        }
    })
    .detach();
}

pub fn set_appearance(appearance: Appearance, cx: &mut App) {
    cx.update_global::<Appearance, _>(|current, _| *current = appearance);
    save(cx);
}

pub fn set_accent(accent: AccentColor, cx: &mut App) {
    cx.set_global(accent);
    save(cx);
}

pub fn set_transparency(transparency: Transparency, cx: &mut App) {
    cx.set_global(transparency);
    save(cx);
}

pub fn set_effects(choice: EffectsChoice, cx: &mut App) {
    choose_effects(choice, cx);
    save(cx);
}

pub fn set_icon_style(style: IconStyle, cx: &mut App) {
    cx.set_global(style);
    save(cx);
}

pub fn set_magnification(magnification: Magnification, cx: &mut App) {
    cx.set_global(magnification);
    save(cx);
}

/// What somebody has chosen for themselves on this computer.
fn own<T: Default + DeserializeOwned>(name: &str, cx: &App) -> T {
    let read = || serde_json::from_slice(&fs::read(own_folder(cx)?.join(name)).ok()?).ok();
    read().unwrap_or_default()
}

fn show<T: Global + PartialEq>(chosen: T, cx: &mut App) {
    if *cx.global::<T>() != chosen {
        cx.set_global(chosen);
        save(cx);
    }
}

fn remember(name: &str, chosen: &impl Serialize, cx: &App) {
    let Some(folder) = own_folder(cx) else { return };
    let write = || {
        fs::create_dir_all(&folder)?;
        fs::write(folder.join(name), serde_json::to_vec(chosen)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, name, "the look of the app could not be saved");
    }
}

fn choose<T: Global + PartialEq + Serialize>(name: &str, chosen: T, cx: &mut App) {
    remember(name, &chosen, cx);
    show(chosen, cx);
}

pub fn set_text_size(size: TextSize, cx: &mut App) {
    choose(TEXT, size, cx);
}

pub fn set_reading_font(font: ReadingFont, cx: &mut App) {
    choose(FONT, font, cx);
}

/// Whether it is time to say that the app goes on without a window. That is so only once.
#[cfg(target_os = "windows")]
pub fn says_it_stays(cx: &mut App) -> bool {
    let is_new = !std::mem::replace(&mut cx.global_mut::<Noted>().said_it_stays, true);
    if is_new {
        save(cx);
    }
    is_new
}

/// There is more to say about it than there was the last time.
pub fn says_it_stays_again(cx: &mut App) {
    cx.global_mut::<Noted>().said_it_stays = false;
    save(cx);
}

/// Whether this computer always shows Home in full screen, such as a tablet on the wall.
pub fn is_on_wall(cx: &App) -> bool {
    cx.global::<Noted>().is_on_wall
}

pub fn set_on_wall(is_there: bool, cx: &mut App) {
    cx.global_mut::<Noted>().is_on_wall = is_there;
    save(cx);
}

/// The scene that whoever signs in sees first. None if it is a photo.
pub fn first_scene() -> Option<Scene> {
    match load().background {
        Background::Scene(scene) => Some(scene),
        // Nobody sees the photo of the day before they are in.
        Background::PhotoOfTheDay => Some(Scene::Earth),
        Background::Photo(_) => None,
    }
}

/// Whether a scene will be behind Home, as far as anybody knows before the hub has answered.
pub fn is_scene_on_home(cx: &App) -> bool {
    !cx.global::<Noted>().no_scene_on_home
}

pub fn set_scene_on_home(is_there: bool, cx: &mut App) {
    if is_scene_on_home(cx) != is_there {
        cx.global_mut::<Noted>().no_scene_on_home = !is_there;
        save(cx);
    }
}

/// Remembers what is on the screen now.
pub fn save(cx: &App) {
    let round = |degrees: f64| (degrees * 2.).round() / 2.;
    let sky = home_place(cx).map(|place| Place { latitude: round(place.latitude), longitude: round(place.longitude) });
    let Noted { is_on_wall, said_it_stays, no_scene_on_home } = *cx.global::<Noted>();
    let (background, background_of) = (HomeBackground::get(cx), HomeBackground::of(cx));
    let (appearance, accent, text) =
        (*cx.global::<Appearance>(), *cx.global::<AccentColor>(), *cx.global::<TextSize>());
    let (font, transparency) = (cx.global::<ReadingFont>().clone(), *cx.global::<Transparency>());
    let (effects, icons) = (effects_choice(cx), *cx.global::<IconStyle>());
    let magnification = *cx.global::<Magnification>();
    let look = Look {
        appearance,
        accent,
        transparency,
        icons,
        magnification,
        effects,
        text,
        font,
        sky,
        is_on_wall,
        said_it_stays,
        background,
        background_of,
        no_scene_on_home,
    };
    let write = || {
        let file = file().ok_or_else(|| io::Error::other("this user has no folder for app data"))?;
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::write(file, serde_json::to_vec_pretty(&look)?)
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "the look of the app could not be saved");
    }
}

fn load() -> Look {
    let read = || serde_json::from_slice(&fs::read(file()?).ok()?).ok();
    read().unwrap_or_default()
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("look.json"))
}

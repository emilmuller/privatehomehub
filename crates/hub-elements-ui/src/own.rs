//! Things of the home that a part only refers to, such as an event or a photo.

use gpui_kit::{AnyView, App, Context, Corners, Global, Pixels, Window};
use hub_client::protocol::{design::Photo, screens::Part};

use crate::Live;

/// Draws parts of one kind, and fetches what they are about with the account of whoever looks. None for all others.
pub type Draws = fn(&Part, &mut Window, &mut Context<Live>) -> Option<AnyView>;

/// Says something to the AI, in a conversation that opens for it.
type Asks = fn(String, &mut App);

struct Asked(Asks);

impl Global for Asked {}

/// Lets a crate pass on what somebody asks the AI from a program. Called once, when the app starts.
pub fn asks(ask: Asks, cx: &mut App) {
    cx.set_global(Asked(ask));
}

pub fn ask(words: String, cx: &mut App) {
    if let Some(Asked(ask)) = cx.try_global::<Asked>() {
        ask(words, cx);
    }
}

#[derive(Default)]
struct Known(Vec<Draws>);

impl Global for Known {}

/// Lets a crate draw the parts that are about its things. Called once, when the app starts.
pub fn draws(part: Draws, cx: &mut App) {
    cx.default_global::<Known>().0.push(part);
}

pub fn view(part: &Part, window: &mut Window, cx: &mut Context<Live>) -> Option<AnyView> {
    let known = cx.default_global::<Known>().0.clone();
    known.into_iter().find_map(|draw| draw(part, window, cx))
}

/// Draws one photo that fills its place, with these corners. The last one says whether a click on it opens it.
pub type ShowsPhoto = fn(&Photo, Corners<Pixels>, bool, &mut Window, &mut Context<Live>) -> AnyView;

struct Photos(ShowsPhoto);

impl Global for Photos {}

/// Lets a crate draw the photos in what the AI designs. Called once, when the app starts.
pub fn shows_photos(show: ShowsPhoto, cx: &mut App) {
    cx.set_global(Photos(show));
}

pub fn photo(
    photo: &Photo,
    corners: Corners<Pixels>,
    opens: bool,
    window: &mut Window,
    cx: &mut Context<Live>,
) -> Option<AnyView> {
    let show = cx.try_global::<Photos>()?.0;
    Some(show(photo, corners, opens, window, cx))
}

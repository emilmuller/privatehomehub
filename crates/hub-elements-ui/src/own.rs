//! Things of the home that a part only refers to, such as an event or a photo.

use gpui_kit::{AnyView, App, Context, Corners, Global, Pixels, Task, Window};
use hub_client::{
    Error,
    protocol::{attachments::ChangeAttachments, design::Photo, screens::Part},
};
use uuid::Uuid;

use crate::Live;

/// Draws parts of one kind, and fetches what they are about with the account of whoever looks. None for all others.
pub type Draws = fn(&Part, &mut Window, &mut Context<Live>) -> Option<AnyView>;

/// What a press on something says to the AI that the AI made itself.
pub struct Pressed {
    pub words: String,
    /// What stood there, see [`hub_client::protocol::ai::NewMessage::pressed`].
    pub on: String,
}

/// Says something to the AI, in a conversation that opens for it.
type Asks = fn(String, &mut App);
type Presses = fn(Pressed, &mut App);

struct Asked(Asks, Presses);

impl Global for Asked {}

/// Lets a crate pass on what somebody asks the AI, with a button of the app or from a program. Called once, when the app
/// starts.
pub fn asks(ask: Asks, press: Presses, cx: &mut App) {
    cx.set_global(Asked(ask, press));
}

pub fn ask(words: String, cx: &mut App) {
    if let Some(Asked(ask, _)) = cx.try_global::<Asked>() {
        ask(words, cx);
    }
}

pub fn press(pressed: Pressed, cx: &mut App) {
    if let Some(Asked(_, press)) = cx.try_global::<Asked>() {
        press(pressed, cx);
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

/// What is attached to the thing that a form is about.
pub trait Attached {
    /// Shows it, with everything to change it. None of that is saved yet.
    fn view(&self) -> AnyView;
    /// Uploads what is new. The answer is what to save.
    fn upload(&self, cx: &mut App) -> Task<Result<ChangeAttachments, Error>>;
}

/// Makes it for the thing with this id, which the hub may not know yet.
pub type Attaches = fn(Uuid, &mut App) -> Box<dyn Attached>;

struct AttachesIn(Attaches);

impl Global for AttachesIn {}

/// Lets a crate draw what is attached to something in a form. Called once, when the app starts.
pub fn attaches(attaches: Attaches, cx: &mut App) {
    cx.set_global(AttachesIn(attaches));
}

pub fn attached_to(id: Uuid, cx: &mut App) -> Option<Box<dyn Attached>> {
    let attaches = cx.try_global::<AttachesIn>()?.0;
    Some(attaches(id, cx))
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

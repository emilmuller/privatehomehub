//! Things of the home that a part only refers to, such as an event or a photo.

use gpui_kit::{AnyView, App, Context, Global, Window};
use hub_client::protocol::screens::Part;

use crate::Live;

/// Draws parts of one kind, and fetches what they are about with the account of whoever looks. None for all others.
pub type Draws = fn(&Part, &mut Window, &mut Context<Live>) -> Option<AnyView>;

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

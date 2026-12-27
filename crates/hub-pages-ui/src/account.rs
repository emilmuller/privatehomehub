//! What somebody can do with their account from everywhere: change their picture, let somebody else use the app, or sign
//! out.

use std::rc::Rc;

use gpui_kit::component::Selectable;
use gpui_kit::{Anchor, App, IntoElement, Window};
use hub_app::Account;
use hub_files_ui::choose_picture;
use hub_ui::{Icon, Menu, Picked, menu};

use crate::device::{Leaves, Offers};

/// The menu that opens next to `trigger`. `leaves` is what [this device](crate::Device::leaves) offers. `before` runs
/// before anything else does, for a window that is only there for a moment.
pub fn account_menu(
    leaves: &Leaves,
    trigger: impl Selectable + IntoElement + 'static,
    anchor: Anchor,
    before: fn(&mut Window, &mut App),
    cx: &App,
) -> Menu {
    let myself = cx.global::<Account>().me.person.clone();
    let picture: Offers = vec![(
        Picked::from("Change picture").icon(Icon::Smile),
        Rc::new(move |window, cx| choose_picture(myself.clone(), None, window, cx)),
    )];
    let (options, all): (Vec<_>, Vec<_>) = picture.into_iter().chain(leaves(cx)).unzip();
    menu("account-menu", trigger, anchor, options, move |index, window, cx| {
        before(window, cx);
        all[index](window, cx);
    })
}

use gpui_kit::{App, Global, SharedString};
use hub_app::go_to;
use hub_map::Spot;
use uuid::Uuid;

/// What the page with the map should show.
#[derive(Debug, Clone, PartialEq)]
pub enum Wish {
    /// Whoever shares where they are.
    Everyone,
    /// One of them.
    Somebody(Uuid),
    Place {
        name: SharedString,
        address: SharedString,
        spot: Spot,
    },
    /// Something that people wrote down, such as the location of an event.
    Search(SharedString),
}

/// The last wish, until the page has taken it.
#[derive(Default)]
struct Wished(Option<Wish>);

impl Global for Wished {}

/// The key of the page, for [`hub_app::go_to`].
pub const MAP: &str = "map";

/// Opens the map with this on it, from anywhere in the app.
pub fn show_on_map(wish: Wish, cx: &mut App) {
    cx.set_global(Wished(Some(wish)));
    go_to(MAP, cx);
}

/// Calls this whenever there is a wish. Only the page with the map does that.
pub fn on_wish<V: 'static>(
    cx: &mut gpui_kit::Context<V>,
    then: impl Fn(&mut V, Wish, &mut gpui_kit::Context<V>) + 'static,
) -> gpui_kit::Subscription {
    cx.default_global::<Wished>();
    cx.observe_global::<Wished>(move |this, cx| {
        if let Some(wish) = take_wish(cx) {
            then(this, wish, cx);
        }
    })
}

/// The wish that this page was opened for.
pub fn take_wish(cx: &mut App) -> Option<Wish> {
    // Only a look, because a change would call everyone who waits for a wish.
    cx.try_global::<Wished>()?.0.as_ref()?;
    cx.global_mut::<Wished>().0.take()
}

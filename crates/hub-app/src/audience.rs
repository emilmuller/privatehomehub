//! Who may see something, in the same words and with the same signs in every part of the app.

use gpui_kit::{App, BorrowAppContext, Global, SharedString};
use hub_client::protocol::{Audience, Circle};
use hub_ui::Icon;
use uuid::Uuid;

use crate::{Account, HomePeople};

/// The circles that whoever is signed in belongs to, those with a name first.
#[derive(Default)]
pub struct Circles(pub(crate) Vec<Circle>);

impl Global for Circles {}

impl Circles {
    pub fn all(cx: &App) -> &[Circle] {
        &cx.global::<Self>().0
    }

    /// Knows one that somebody has just made or changed before the next answer of the hub has it.
    pub fn learn(circle: Circle, cx: &mut App) {
        cx.update_global::<Self, _>(|circles, _| {
            circles.0.retain(|other| other.id != circle.id);
            circles.0.push(circle);
        });
    }

    pub fn get(id: Uuid, cx: &App) -> Option<&Circle> {
        Self::all(cx).iter().find(|circle| circle.id == id)
    }
}

/// Everyone, only this person, or who is in the circle: “Everyone at home”, “Private”, “You and Kari”.
pub fn seen_by(audience: Audience, cx: &App) -> SharedString {
    audience.label(cx.global::<Account>().me.person.id, HomePeople::with_account(cx), Circles::all(cx)).into()
}

pub fn seen_by_icon(audience: Audience) -> Icon {
    match audience {
        Audience::Home => Icon::People,
        Audience::Private => Icon::Lock,
        Audience::Circle(_) => Icon::Named("group"),
    }
}

/// Every audience that this person can put something into right now, the home first.
pub fn audiences(cx: &App) -> Vec<Audience> {
    let circles = Circles::all(cx).iter().map(|circle| Audience::Circle(circle.id));
    [Audience::Home, Audience::Private].into_iter().chain(circles).collect()
}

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
        let is_in_it = circle.people.contains(&cx.global::<Account>().me.person.id);
        cx.update_global::<Self, _>(|circles, _| {
            let before = circles.0.iter().position(|other| other.id == circle.id);
            match before {
                Some(index) if is_in_it => circles.0[index] = circle,
                Some(index) => _ = circles.0.remove(index),
                None if is_in_it => circles.0.push(circle),
                None => {}
            }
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

/// What that means, for a line under the choice: who is in a group with a name, and who doesn't see it.
pub fn seen_by_means(audience: Audience, cx: &App) -> SharedString {
    const HIDDEN: &str = "Hidden from everyone else.";
    match audience {
        Audience::Home => "Includes people who get an account later.".into(),
        Audience::Private => "Hidden from everyone but you.".into(),
        Audience::Circle(id) => match Circles::get(id, cx).filter(|circle| circle.name.is_some()) {
            Some(group) => {
                let me = cx.global::<Account>().me.person.id;
                let people = Circle { name: None, ..group.clone() }.label(me, HomePeople::with_account(cx));
                format!("{people}. {HIDDEN}").into()
            }
            None => HIDDEN.into(),
        },
    }
}

/// Every audience that this person can put something into right now, the home first.
pub fn audiences(cx: &App) -> Vec<Audience> {
    let circles = Circles::all(cx).iter().map(|circle| Audience::Circle(circle.id));
    [Audience::Home, Audience::Private].into_iter().chain(circles).collect()
}

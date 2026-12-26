//! Who may see something, in the same words and with the same signs in every part of the app.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, BorrowAppContext, Global, Hsla, Pixels, SharedString, div, px};
use hub_client::protocol::{Audience, Circle};
use hub_ui::{ActiveStyle, Avatar, Icon, StyledText};
use uuid::Uuid;

use crate::{Account, HomePeople, OtherHomes, group_face, words::and};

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

    /// The same for one that is deleted.
    pub(crate) fn forget(id: Uuid, cx: &mut App) {
        cx.update_global::<Self, _>(|circles, _| circles.0.retain(|circle| circle.id != id));
    }

    pub fn get(id: Uuid, cx: &App) -> Option<&Circle> {
        Self::all(cx).iter().find(|circle| circle.id == id)
    }

    /// The groups. The others were only chosen for one thing and have no name.
    pub fn groups(cx: &App) -> impl Iterator<Item = &Circle> {
        Self::all(cx).iter().filter(|circle| circle.name.is_some())
    }
}

/// Everyone, only this person, or who is in the circle: “Everyone at home”, “Private”, “You and Kari”.
pub fn seen_by(audience: Audience, cx: &App) -> SharedString {
    audience.label(cx.global::<Account>().me.person.id, HomePeople::with_account(cx), Circles::all(cx)).into()
}

/// Who is in a group that has a name: “You and Kari”. For anything else, [`seen_by`] says it already.
pub fn seen_by_members(audience: Audience, cx: &App) -> Option<SharedString> {
    Some(members(named_group(audience, cx)?, cx))
}

fn members(circle: &Circle, cx: &App) -> SharedString {
    let me = cx.global::<Account>().me.person.id;
    Circle { name: None, ..circle.clone() }.label(me, HomePeople::with_account(cx)).into()
}

/// The same as [`seen_by`], also for whoever doesn't know the group: “Parents (you and Kari)”.
pub fn seen_by_whom(audience: Audience, cx: &App) -> SharedString {
    let name = seen_by(audience, cx);
    match seen_by_members(audience, cx) {
        Some(people) => format!("{name} ({})", inside(&people)).into(),
        None => name,
    }
}

/// The way it is written in the middle of a sentence: “Only you and Kari can see files here.”
fn inside(people: &str) -> String {
    // Anything else is the name of somebody.
    match people.split([' ', ',']).next() {
        Some("You" | "Everyone" | "Only" | "Some") => people[..1].to_lowercase() + &people[1..],
        _ => people.into(),
    }
}

/// The whole sentence about what is in one place: “Only you and Kari can see files here.”
pub fn who_can_see(audience: Audience, what: &str, cx: &App) -> SharedString {
    let people = seen_by_members(audience, cx).unwrap_or_else(|| seen_by(audience, cx));
    match audience {
        Audience::Home => format!("Everyone at home can see {what}."),
        Audience::Private => format!("Only you can see {what}. Not even administrators can."),
        Audience::Circle(_) if ["Everyone", "Only"].iter().any(|word| people.starts_with(word)) => {
            format!("{people} can see {what}.")
        }
        Audience::Circle(_) => format!("Only {} can see {what}.", inside(&people)),
    }
    .into()
}

/// What a page is called that has `things` for them: “Files for Parents”, “Files for you and Kari”.
pub fn things_for(audience: Audience, things: &str, cx: &App) -> SharedString {
    let name = seen_by(audience, cx);
    match audience {
        Audience::Private => format!("Private {}", things.to_lowercase()),
        _ if seen_by_members(audience, cx).is_some() => format!("{things} for {name}"),
        _ => format!("{things} for {}", inside(&name)),
    }
    .into()
}

/// Who is in a group, as faces next to its name. Each lies a little over the one before, with a line around it in the
/// color of what is `behind`. There are none for everyone, or for only one person.
pub fn faces(audience: Audience, size: f32, behind: Hsla, cx: &App) -> Option<impl IntoElement + use<>> {
    const MOST: usize = 4;
    let Audience::Circle(id) = audience else { return None };
    let circle = Circles::get(id, cx)?;
    let style = cx.style();
    let all = HomePeople::with_account(cx).iter().filter(|(id, _)| circle.people.contains(id));
    let more = circle.people.len().saturating_sub(MOST);
    let line = (size / 14.).clamp(1., 2.);
    let faces = all.take(MOST).enumerate().map(|(index, (id, name))| {
        div()
            .flex_none()
            .when(index > 0, |this| this.ml(px(-size * 0.3)))
            .p(px(line))
            .rounded_full()
            .bg(behind)
            .child(Avatar::new(name.clone()).of(*id).size(px(size)))
    });
    let faces: Vec<_> = faces.collect();
    let more = (more > 0).then(|| {
        div().pl(px(4.)).text_caption(&style).text_color(style.colors.text_tertiary).child(format!("+{more}"))
    });
    let who = members(circle, cx);
    let faces =
        div().id(("faces", id.as_u64_pair().1)).flex().flex_none().items_center().children(faces).children(more);
    Some(faces.tooltip(move |window, cx| Tooltip::new(who.clone()).build(window, cx)))
}

pub fn seen_by_icon(audience: Audience) -> Icon {
    match audience {
        Audience::Home => Icon::People,
        Audience::Private => Icon::Lock,
        Audience::Circle(_) => Icon::Named("group"),
    }
}

/// The same in a list, where people look for a group by its picture.
pub fn seen_by_picture(audience: Audience, size: Pixels, cx: &App) -> AnyElement {
    match named_group(audience, cx) {
        Some(group) => group_face(group, size, cx),
        None => seen_by_icon(audience).size(size).flex_none().into_any_element(),
    }
}

/// The group that this is for, unless its people were only chosen for one thing.
pub fn named_group(audience: Audience, cx: &App) -> Option<&Circle> {
    let Audience::Circle(id) = audience else { return None };
    Circles::get(id, cx).filter(|circle| circle.name.is_some())
}

/// What that means, for a line under the choice: who is in a group with a name, and who doesn't see it.
pub fn seen_by_means(audience: Audience, cx: &App) -> SharedString {
    const HIDDEN: &str = "Hidden from everyone else.";
    match audience {
        Audience::Home => "Includes people who get an account later.".into(),
        Audience::Private => "Hidden from everyone but you.".into(),
        Audience::Circle(_) => match seen_by_members(audience, cx) {
            // These words say it already.
            Some(people) if ["Everyone", "Only"].iter().any(|word| people.starts_with(word)) => {
                format!("{people}.").into()
            }
            Some(people) => format!("{people}. {HIDDEN}").into(),
            None => HIDDEN.into(),
        },
    }
}

/// The same for something that these other homes can see as well.
pub(crate) fn seen_with_homes(audience: Audience, homes: &[Uuid], cx: &App) -> SharedString {
    let names = match homes.len() {
        0 => return seen_by_means(audience, cx),
        1..=2 => and(&homes.iter().map(|home| OtherHomes::name(*home, cx)).collect::<Vec<_>>()).unwrap_or_default(),
        many => format!("{many} other homes"),
    };
    match audience {
        Audience::Home => format!("Includes people who get an account later. {names} can also see it."),
        Audience::Private => format!("Hidden from everyone else at home. {names} can also see it."),
        Audience::Circle(_) => match seen_by_members(audience, cx) {
            Some(people) => format!("{people}. {names} can also see it."),
            None => format!("{names} can also see it."),
        },
    }
    .into()
}

/// Every audience that this person can put something into right now, the home first.
pub fn audiences(cx: &App) -> Vec<Audience> {
    let circles = Circles::all(cx).iter().map(|circle| Audience::Circle(circle.id));
    [Audience::Home, Audience::Private].into_iter().chain(circles).collect()
}

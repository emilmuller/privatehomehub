//! Who may see something, in the same words and with the same signs in every part of the app.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, BorrowAppContext, Global, Hsla, Pixels, SharedString, div, px};
use hub_client::protocol::{Audience, Chosen, Circle};
use hub_ui::{ActiveStyle, Avatar, Icon, StyledText};
use hub_views::audience::{Everyone, icon};
use uuid::Uuid;

use crate::{Account, HomePeople, OtherHomes, group_face};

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

/// Everybody that whoever is signed in knows, for the words of [`hub_views::audience`].
pub(crate) fn everyone(cx: &App) -> Everyone<'_> {
    let me = cx.global::<Account>().me.person.id;
    Everyone { me, people: HomePeople::with_account(cx), circles: Circles::all(cx), homes: OtherHomes::all(cx) }
}

/// Everyone, only this person, or who is in the circle: “Everyone at home”, “Private”, “You and Kari”.
pub fn seen_by(audience: Audience, cx: &App) -> SharedString {
    everyone(cx).seen_by(audience).into()
}

/// Who is in a group that has a name: “You and Kari”. For anything else, [`seen_by`] says it already.
pub fn seen_by_members(audience: Audience, cx: &App) -> Option<SharedString> {
    everyone(cx).seen_by_members(audience).map(Into::into)
}

/// The same as [`seen_by`], also for whoever doesn't know the group: “Parents (you and Kari)”.
pub fn seen_by_whom(audience: Audience, cx: &App) -> SharedString {
    everyone(cx).seen_by_whom(audience).into()
}

/// The whole sentence about what is in one place: “Only you and Kari can see files here.”
pub fn who_can_see(audience: Audience, what: &str, cx: &App) -> SharedString {
    everyone(cx).who_can_see(audience, what).into()
}

/// The same for what those who see it can change as well.
pub fn who_can_see_and_change(audience: Audience, what: &str, cx: &App) -> SharedString {
    everyone(cx).who_can_see_and_change(audience, what).into()
}

/// What a page is called that has `things` for them: “Files for Parents”, “Files for you and Kari”.
pub fn things_for(audience: Audience, things: &str, cx: &App) -> SharedString {
    everyone(cx).things_for(audience, things).into()
}

/// What groups and people are called together that share nothing yet: “Football and Leo”, or “You and Kari”.
pub fn name_of_chosen(chosen: &Chosen, cx: &App) -> SharedString {
    everyone(cx).name_of_chosen(chosen).into()
}

/// Who is in a group, as faces next to its name. Each lies a little over the one before, with a line around it in the
/// color of what is `behind`. There are none for everyone, or for only one person.
pub fn faces(audience: Audience, size: f32, behind: Hsla, cx: &App) -> Option<impl IntoElement + use<>> {
    let Audience::Circle(id) = audience else { return None };
    let circle = Circles::get(id, cx)?;
    let who = SharedString::from(everyone(cx).members(circle));
    let faces = faces_of(&|id| circle.people.contains(&id), circle.people.len(), size, behind, cx);
    let faces = div().id(("faces", id.as_u64_pair().1)).flex().flex_none().items_center().children(faces);
    Some(faces.tooltip(move |window, cx| Tooltip::new(who.clone()).build(window, cx)))
}

/// The same for any people at home, of whom there are `count`.
pub(crate) fn faces_of(
    is_one: &dyn Fn(Uuid) -> bool,
    count: usize,
    size: f32,
    behind: Hsla,
    cx: &App,
) -> Vec<AnyElement> {
    const MOST: usize = 4;
    let style = cx.style();
    let all = HomePeople::with_account(cx).iter().filter(|(id, _)| is_one(*id));
    let line = (size / 14.).clamp(1., 2.);
    let faces = all.take(MOST).enumerate().map(|(index, (id, name))| {
        div()
            .flex_none()
            .when(index > 0, |this| this.ml(px(-size * 0.3)))
            .p(px(line))
            .rounded_full()
            .bg(behind)
            .child(Avatar::new(name.clone()).of(*id).size(px(size)))
            .into_any_element()
    });
    let more = count.checked_sub(MOST).filter(|count| *count > 0).map(|count| {
        let more = div().pl(px(4.)).text_caption(&style).text_color(style.colors.text_tertiary);
        more.child(format!("+{count}")).into_any_element()
    });
    faces.chain(more).collect()
}

pub fn seen_by_icon(audience: Audience) -> Icon {
    Icon::Named(icon(audience))
}

/// The same in a list, where people look for a group by its picture.
pub fn seen_by_picture(audience: Audience, size: Pixels, cx: &App) -> AnyElement {
    match audience {
        Audience::Circle(id) if let Some(circle) = Circles::get(id, cx) => group_face(circle, size, cx),
        _ => seen_by_icon(audience).size(size).flex_none().into_any_element(),
    }
}

/// The group that this is for, unless its people were only chosen for one thing.
pub fn named_group(audience: Audience, cx: &App) -> Option<&Circle> {
    everyone(cx).group(audience)
}

/// What that means, for a line under the choice: who is in a group with a name, and who doesn't see it.
pub fn seen_by_means(audience: Audience, cx: &App) -> SharedString {
    everyone(cx).means(audience).into()
}

/// Every audience that this person can put something into right now, the home first.
pub fn audiences(cx: &App) -> Vec<Audience> {
    everyone(cx).audiences()
}

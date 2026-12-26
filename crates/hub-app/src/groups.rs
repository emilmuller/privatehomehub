//! The groups at home: what one looks like in every part of the app, and the ways to make, change and leave one.
//!
//! Every group has a chat. So the part of the app with the chats says what stands for a group, and brings the dialog that
//! makes one, see [`GroupWays`].

use std::{collections::HashMap, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Global, Pixels, SharedString, Window};
use hub_client::protocol::{Audience, Circle};
use hub_ui::{ActiveStyle, Avatar, Faces, GROUP, Icon, Picked, Sign, Sure, emoji_face, together};
use uuid::Uuid;

use crate::{Account, Circles, HomePeople, Reference, did_not_work, gone, online};

/// What somebody chose to stand for a group. Without anything it is a few of those in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupPicture {
    Emoji(SharedString),
    /// A photo that is among the [`Faces`] by this id.
    Photo(Uuid),
}

/// The pictures of all groups that have one, by the ids of the groups.
#[derive(Default)]
pub struct GroupPictures(HashMap<Uuid, GroupPicture>);

impl Global for GroupPictures {}

impl GroupPictures {
    pub fn set(pictures: HashMap<Uuid, GroupPicture>, cx: &mut App) {
        if cx.try_global::<Self>().is_none_or(|now| now.0 != pictures) {
            cx.set_global(Self(pictures));
        }
    }

    pub fn of(group: Uuid, cx: &App) -> Option<&GroupPicture> {
        cx.try_global::<Self>()?.0.get(&group)
    }
}

/// Hears of a group that somebody has just made.
pub type OnMade = Rc<dyn Fn(Circle, &mut Window, &mut App)>;

/// The dialogs about a group, which also know its chat.
pub struct GroupWays {
    /// Asks who is in a new one, with these people chosen already.
    pub add: fn(Vec<Uuid>, OnMade, &mut Window, &mut App),
    pub edit: fn(Circle, &mut Window, &mut App),
}

impl Global for GroupWays {}

/// Makes a new group, and shows it.
pub fn add_group(window: &mut Window, cx: &mut App) {
    add_group_with(Vec::new(), |group, window, cx| open_group(group.id, window, cx), window, cx);
}

/// Makes a new group for something, with these people chosen already.
pub fn add_group_with(
    people: Vec<Uuid>,
    on_made: impl Fn(Circle, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(ways) = cx.try_global::<GroupWays>() {
        (ways.add)(people, Rc::new(on_made), window, cx);
    }
}

/// Changes what a group is called, what stands for it and who is in it.
pub fn edit_group(group: Circle, window: &mut Window, cx: &mut App) {
    if let Some(ways) = cx.try_global::<GroupWays>() {
        (ways.edit)(group, window, cx);
    }
}

/// Shows the page of a group, with everything that is shared with it.
pub fn open_group(id: Uuid, window: &mut Window, cx: &mut App) {
    let group = Reference {
        source: "home".into(),
        id,
        kind: "group".into(),
        part: None,
        at: None,
        audience: Audience::Circle(id),
    };
    if let Some(go) = group.way(cx) {
        go(window, cx);
    }
}

/// Takes whoever is signed in out of a group. Its chat follows by itself.
pub fn leave_group(group: &Circle, window: &mut Window, cx: &mut App) {
    let me = cx.global::<Account>().me.person.id;
    // Nobody would be left who could see anything of it.
    if group.people == [me] {
        return delete_group(group, window, cx);
    }
    let title = format!("Leave “{}”?", group.name.as_deref().unwrap_or_default());
    let words = "You won't see its chat, files, photos and events any more. Someone in the group can add you again.";
    let leave = take_out(group, me, "Couldn't leave the group.");
    Sure::ask(title, words, "Leave", "Cancel", leave, window, cx);
}

/// The same for somebody else.
pub fn remove_from_group(group: &Circle, person: Uuid, window: &mut Window, cx: &mut App) {
    let name = HomePeople::name(person, cx).unwrap_or("this person").to_owned();
    let title = format!("Remove {name} from “{}”?", group.name.as_deref().unwrap_or_default());
    let words = "They won't see its files, photos and events any more. They keep the messages they've already \
                 received, but won't get new ones.";
    let remove = take_out(group, person, "Couldn't remove them from the group.");
    Sure::ask(title, words, "Remove", "Cancel", remove, window, cx);
}

fn take_out(group: &Circle, person: Uuid, trouble: &'static str) -> impl Fn(&mut App) + 'static {
    let group = group.clone();
    move |cx| {
        // As it is now, because the question may have waited for a while.
        let now = Circles::get(group.id, cx).unwrap_or(&group);
        let (id, name) = (group.id, now.name.clone().unwrap_or_default());
        let people = now.people.iter().copied().filter(|one| *one != person).collect();
        let session = Account::session(cx);
        let answer = online(cx, async move { session.change_circle(id, name, people).await });
        cx.spawn(async move |cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(group) => Circles::learn(group, cx),
                Err(error) => did_not_work(trouble, &error, cx),
            });
        })
        .detach();
    }
}

/// Deletes a group for everybody in it. They can restore it for 30 days.
pub fn delete_group(group: &Circle, window: &mut Window, cx: &mut App) {
    let (id, name) = (group.id, group.name.clone().unwrap_or_default());
    let title = format!("Delete “{name}” for everyone?");
    let words = "This deletes its chat, files, photos, events and wiki pages for everyone in it. Anyone in the group \
                 can restore it for 30 days, in People under “Groups”.";
    let delete = move |cx: &mut App| {
        let (session, name) = (Account::session(cx), name.clone());
        let answer = online(cx, async move { session.delete_circle(id).await });
        cx.spawn(async move |cx| {
            let answer = answer.await;
            cx.update(|cx| match answer {
                Ok(()) => {
                    Circles::forget(id, cx);
                    let back = async move |session: hub_client::Session| session.restore_circle(id).await.map(drop);
                    gone(format!("Deleted “{name}”"), back, cx);
                }
                Err(error) => did_not_work("Couldn't delete the group.", &error, cx),
            });
        })
        .detach();
    };
    Sure::ask(title, words, "Delete", "Cancel", delete, window, cx);
}

#[derive(Clone, Copy)]
enum Act {
    Open,
    Edit,
    Leave,
    Delete,
}

/// What can be done with a group, for a menu. `is_open` is for where its page is in view already.
pub fn group_deeds(
    group: &Circle,
    is_open: bool,
) -> (Vec<Picked>, impl Fn(usize, &mut Window, &mut App) + Clone + 'static + use<>) {
    let all = [
        (Picked::from("Open group").icon(Icon::Named("group")), Act::Open),
        (Picked::from("Edit group").icon(Icon::Edit), Act::Edit),
        (Picked::from("Leave group").icon(Icon::SignOut).divided(), Act::Leave),
        (Picked::from("Delete group").icon(Icon::Delete), Act::Delete),
    ];
    let (options, acts): (Vec<_>, Vec<_>) = all.into_iter().skip(usize::from(is_open)).unzip();
    let group = group.clone();
    let run = move |index: usize, window: &mut Window, cx: &mut App| match acts.get(index) {
        Some(Act::Open) => open_group(group.id, window, cx),
        Some(Act::Edit) => edit_group(group.clone(), window, cx),
        Some(Act::Leave) => leave_group(&group, window, cx),
        Some(Act::Delete) => delete_group(&group, window, cx),
        None => {}
    };
    (options, run)
}

// What stands for a group

/// The picture of a group for a window or a list, if it has one of its own.
pub fn group_sign(group: Uuid, cx: &App) -> Option<Sign> {
    let name = Circles::get(group, cx)?.name.clone()?.into();
    Some(match GroupPictures::of(group, cx)? {
        GroupPicture::Photo(photo) => Sign::Face { name, person: Some(*photo) },
        GroupPicture::Emoji(emoji) => Sign::Emoji { emoji: emoji.clone(), name },
    })
}

/// The picture of a group, or a few of those in it.
pub fn group_face(group: &Circle, size: Pixels, cx: &App) -> AnyElement {
    let me = cx.global::<Account>().me.person.id;
    let others = HomePeople::with_account(cx).iter().filter(|(id, _)| *id != me && group.people.contains(id));
    let others: Vec<_> = others.map(|(id, name)| (name.clone(), Some(*id))).collect();
    let title = group.label(me, HomePeople::with_account(cx));
    match GroupPictures::of(group.id, cx) {
        Some(GroupPicture::Photo(photo)) if Faces::knows(*photo, cx) => {
            Avatar::new(title).of(*photo).size(size).round(GROUP).into_any_element()
        }
        Some(GroupPicture::Emoji(emoji)) => emoji_face(emoji, &title, size),
        _ => several_faces(&others, &title, size, cx),
    }
}

/// A few of the people in a group called `title`.
pub fn several_faces(people: &[(String, Option<Uuid>)], title: &str, size: Pixels, cx: &App) -> AnyElement {
    match people {
        [] => emoji_face("💬", title, size),
        // The face of the only other one would look like that person and not like a group.
        [(name, person)] => {
            let me = &cx.global::<Account>().me.person;
            let front = Avatar::new(name.clone()).of(*person);
            let behind = Avatar::new(me.name.clone()).of(me.id);
            together(front, behind, size, cx.style().colors.window).into_any_element()
        }
        [(first, first_person), (second, second_person), ..] => {
            let front = Avatar::new(first.clone()).of(*first_person);
            let behind = Avatar::new(second.clone()).of(*second_person);
            together(front, behind, size, cx.style().colors.window).into_any_element()
        }
    }
}

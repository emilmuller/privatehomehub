//! Who can see what people say to the assistant, their projects and their tasks. The hub keeps those in books of its own, so
//! the card behind the sign gets its facts from here.

use gpui_kit::App;
use hub_app::{AccessChip, Fact, who_can_see_and_change};
use hub_client::protocol::{Audience, projects::Project, search::Named};
use hub_ui::Icon;
use uuid::Uuid;

use crate::model::where_it_goes;

const ONLY_YOU: &str = "Only you. Administrators can't see it either.";

/// Of a chat, or of one that is about to begin, which is when people want to know it.
pub fn of_chat(chat: Option<Uuid>, cx: &mut App) -> AccessChip {
    if let Some(id) = chat {
        return AccessChip::new("chat-access", Named::conversation(id), Audience::Private);
    }
    let facts = [
        Fact::new(Icon::Assistant, where_it_goes("What you write", cx)),
        Fact::new(Icon::Lock, "What the assistant saves stays private unless you share it."),
        Fact::in_the_database(),
    ];
    AccessChip::of("chat-access", Audience::Private, ONLY_YOU, facts)
}

pub fn of_tasks(cx: &mut App) -> AccessChip {
    let facts = [
        Fact::new(Icon::Assistant, where_it_goes("What a task reads", cx)),
        Fact::new(Icon::Lock, "What a task saves stays private unless you share it."),
        Fact::in_the_database(),
    ];
    AccessChip::of("tasks-access", Audience::Private, ONLY_YOU, facts)
}

pub fn of_project(project: &Project, cx: &mut App) -> AccessChip {
    let goes = Fact::new(Icon::Assistant, where_it_goes("What is in it", cx));
    if project.audience == Audience::Private {
        return AccessChip::of("project-access", Audience::Private, ONLY_YOU, [goes, Fact::in_the_database()]);
    }
    let facts = [
        Fact::new(Icon::Lock, "Each person's chats in the project are visible only to that person."),
        goes,
        Fact::in_the_database(),
    ];
    AccessChip::of("project-access", project.audience, "Its name, instructions and files.", facts)
}

/// Of the instructions in a project that others have as well. Nothing in one that is private, where everything is: the sign
/// beside its name says so.
pub fn of_instructions(project: &Project, cx: &App) -> Option<AccessChip> {
    let of = project.audience;
    let who = || who_can_see_and_change(of, "these instructions", cx);
    (of != Audience::Private)
        .then(|| AccessChip::of("project-instructions-access", of, who(), [Fact::in_the_database()]).plain())
}

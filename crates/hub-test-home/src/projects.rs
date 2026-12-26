//! What the family works on for longer with the assistant.

use std::time::Duration;

use hub_client::{
    Session,
    protocol::{
        Audience, FileKind,
        ai::{Content, ConversationState, NewConversation, NewMessage},
        projects::NewProject,
    },
};
use uuid::Uuid;

struct Sample {
    name: &'static str,
    icon: &'static str,
    about: &'static str,
    audience: Audience,
    /// Files that everybody at home has, by their folder and name.
    files: &'static [(&'static str, &'static str)],
    chats: &'static [&'static str],
}

const SAMPLES: [Sample; 3] = [
    Sample {
        name: "Summer holiday",
        icon: "🏖️",
        about: "Two weeks in Denmark in July, all four of us.\n\nWe travel without a car. Emma is allergic to nuts, and Leo \
                gets seasick. Suggest things that cost less than 500 kr for the whole family.",
        audience: Audience::Home,
        files: &[("Holidays", "Ferry tickets.pdf"), ("Holidays", "Packing list.md"), ("Holidays", "Route.gpx")],
        chats: &["Should we take the train or the ferry on our holiday?", "What do we have to pack?"],
    },
    Sample {
        name: "New bathroom",
        icon: "🛁",
        about: "",
        audience: Audience::Home,
        files: &[("House", "Floor plan.pdf"), ("House", "Renovation budget.csv")],
        chats: &["How is the monthly payment of our loan worked out?"],
    },
    Sample {
        name: "Alice's birthday",
        icon: "🎁",
        about: "Alice must not find out about this.",
        audience: Audience::Private,
        files: &[],
        chats: &["Suggest a birthday party that Alice doesn't expect"],
    },
];

pub async fn fill(bob: &Session) -> anyhow::Result<()> {
    let ai = bob.ai();
    for sample in SAMPLES {
        let new = NewProject {
            name: sample.name.into(),
            icon: sample.icon.into(),
            about: sample.about.into(),
            audience: sample.audience,
            computer: None,
        };
        let project = ai.make_project(&new).await?.id;
        let mut files = Vec::new();
        for (folder, name) in sample.files {
            files.extend(find(bob, folder, name).await?);
        }
        if !files.is_empty() {
            ai.add_to_project(project, files).await?;
        }
        for question in sample.chats {
            let new = NewConversation { project: Some(project), ..Default::default() };
            let words = Content::Text { text: (*question).into() };
            let begun = ai.begin(new, NewMessage { content: vec![words], ..Default::default() }).await?;
            wait(bob, begun.conversation.id).await?;
        }
    }
    Ok(())
}

async fn find(bob: &Session, folder: &str, name: &str) -> anyhow::Result<Option<Uuid>> {
    let all = bob.files(Audience::Home, None, 0).await?;
    let Some(folder) = all.iter().find(|file| file.kind == FileKind::Folder && file.name == folder) else {
        return Ok(None);
    };
    let within = bob.files(Audience::Home, Some(folder.id), 0).await?;
    Ok(within.iter().find(|file| file.name == name).map(|file| file.id))
}

/// Until the AI has said all it has to say.
pub async fn wait(bob: &Session, conversation: Uuid) -> anyhow::Result<()> {
    for _ in 0..200 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let now = bob.ai().conversation(conversation).await?;
        if now.conversation.state != ConversationState::Working && now.queued.is_empty() {
            break;
        }
    }
    Ok(())
}

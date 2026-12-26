//! What people work on for longer, see [`crate::projects`].

use hub_protocol::{
    Audience,
    projects::{NewProject, Project, ProjectChange},
};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{Failure, Job, Output, Place, Request, Spot, Work, is_helper, open::Opened, sharing, skill::Edit};
use crate::{
    books::Talk,
    projects::{self, ProjectError},
    recorder,
    secrecy::Secrecy,
};

pub(super) async fn list(work: &Work) -> Result<Opened, Failure> {
    let all = work.account.projects().await?;
    if all.is_empty() {
        return Ok(Opened::new("There are no projects yet.", Secrecy::Open));
    }
    let groups = work.account.groups.names().await?;
    let text = all.iter().map(|project| format!("- {}", projects::in_short(project, &groups))).collect::<Vec<_>>();
    Ok(Opened::new(text.join("\n"), all.iter().map(|project| project.audience).collect::<Secrecy>()))
}

/// What is written about a project, what belongs to it, and its conversations.
pub(super) async fn read(work: &Work, id: Uuid) -> Result<Option<Opened>, Failure> {
    let project = match work.account.project(id).await {
        Err(ProjectError::NotFound) => return Ok(None),
        project => project?,
    };
    // It names other conversations.
    let opened = Opened::new(projects::in_full(&work.account, id).await?, Secrecy::Own);
    Ok(Some(opened.titled("Viewing a project", project.name)))
}

#[derive(Deserialize, JsonSchema)]
pub struct SaveInput {
    /// The id of the project that you change. Leave it out to make a new one.
    #[serde(default)]
    project: Option<Uuid>,
    /// A few words. A new project needs them.
    #[serde(default)]
    name: Option<String>,
    /// One emoji that stands for it, such as 🧳 for a trip.
    #[serde(default)]
    icon: Option<String>,
    /// The whole text about it, if there is none yet or you write all of it again: what it is about, what is decided, and
    /// how the person wants things done.
    #[serde(default)]
    about: Option<String>,
    /// Changes to the text about it. Each finds a passage and puts something else in its place. Without a passage to find,
    /// the new text is added at the end.
    #[serde(default)]
    edits: Vec<Edit>,
    /// Who has it, each with their own conversations. A new one is only for the person when left out.
    #[serde(default)]
    visible_to: Option<Place>,
    /// Whether the conversation that you are in belongs to it from now on. False takes it out.
    #[serde(default)]
    this_conversation: Option<bool>,
    /// Ids of other conversations that belong to it from now on.
    #[serde(default)]
    conversations: Vec<Uuid>,
    /// Ids of anything in the databases that belongs to it from now on: files, photos, events, people, places.
    #[serde(default)]
    add: Vec<Uuid>,
    /// Ids of what no longer belongs to it. Nothing is deleted.
    #[serde(default)]
    take_out: Vec<Uuid>,
    /// Whether the person is done with it, so that it is out of the way.
    #[serde(default)]
    put_away: Option<bool>,
}

impl SaveInput {
    fn brings_conversations(&self) -> bool {
        self.this_conversation == Some(true) || !self.conversations.is_empty()
    }

    /// Whether others would see something new when they have it.
    fn writes(&self) -> bool {
        self.name.is_some() || self.about.is_some() || !self.edits.is_empty() || !self.add.is_empty()
    }

    fn details(&self) -> String {
        let mut lines: Vec<&str> = [&self.name, &self.about].into_iter().flatten().map(String::as_str).collect();
        lines.extend(self.edits.iter().map(|edit| edit.new.as_str()));
        lines.join("\n\n")
    }
}

pub struct SaveProject;

impl Job for SaveProject {
    type Input = SaveInput;
    const NAME: &'static str = "save_project";
    const ABOUT: &'static str = "Makes a project or changes one. In all conversations of a project you know what is \
        written about it and what belongs to it. Make one when the person asks for it, or offer it when something will take \
        them many conversations over weeks, such as a trip, a move, a renovation or a website. Say where they find it: in the \
        list beside your conversations. A folder on a computer to work in can only be chosen in the app, on the page of the \
        project.";
    const CHANGES: bool = true;

    fn title(input: &Self::Input) -> String {
        match (&input.name, input.project) {
            (Some(name), None) => format!("Creating the project “{name}”"),
            _ if input.about.is_some() || !input.edits.is_empty() => "Updating the project's instructions".into(),
            _ => "Updating a project".into(),
        }
    }

    fn is_offered(talk: &Talk) -> bool {
        !is_helper(talk)
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let known = match input.project {
            Some(id) => Some(work.account.project(id).await?),
            None => None,
        };
        let request = |question: String, details: String| Request { question, details, ..Request::default() };
        if let Some(Project { name, computer: Some(computer), .. }) = &known
            && input.brings_conversations()
            && work.talk.shown.project != input.project
        {
            // Otherwise a web page could talk its way into the files of somebody.
            let question = format!("Move this chat to “{name}”, where I can work on your computer?");
            return Ok(Some(request(question, computer.folder.clone())));
        }
        let now = known.as_ref().map_or(Audience::Private, |project| project.audience);
        let spot = match &input.visible_to {
            Some(place) => place.find(&work.account).await?,
            None => now.into(),
        };
        if let Some(known) = known.filter(|_| spot != now.into() && spot != Audience::Private.into()) {
            let question = format!("Share this project with {}?", spot.who(&work.account).await?);
            let details = [known.name, known.about, input.details()].join("\n\n");
            return Ok(Some(request(question, details.trim().into())));
        }
        if !input.writes() {
            return Ok(None);
        }
        sharing(work, &[spot], |who| format!("Update a project that {who} can see?"), input.details()).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        let is_open = !work.is_private();
        if input.about.is_some() && !input.edits.is_empty() {
            return Err(Failure("Give either the text or edits".into()));
        }
        let audience = match &input.visible_to {
            Some(place) => Some(place.find(account).await?.made(account).await?),
            None => None,
        };
        let project = match input.project {
            Some(id) => {
                let known = account.project(id).await?;
                recorder::about([&*known.name]);
                let about = match input.edits.is_empty() {
                    true => input.about,
                    false => Some(super::skill::edited(&known.about, &input.edits)?),
                };
                let change = ProjectChange {
                    name: input.name,
                    icon: input.icon,
                    about,
                    audience,
                    archived: input.put_away,
                    ..Default::default()
                };
                account.change_project(id, change, is_open).await?
            }
            None => {
                let new = NewProject {
                    name: input.name.unwrap_or_default(),
                    icon: input.icon.unwrap_or_default(),
                    about: match input.edits.is_empty() {
                        true => input.about.unwrap_or_default(),
                        false => super::skill::edited("", &input.edits)?,
                    },
                    audience: audience.unwrap_or(Audience::Private),
                    ..Default::default()
                };
                account.make_project(new, is_open).await?
            }
        };
        let id = project.id;
        account.add_to_project(id, &input.add).await?;
        for thing in &input.take_out {
            account.take_out_of_project(id, *thing).await?;
        }
        for conversation in &input.conversations {
            let is_there = account.books.talk(*conversation).await?.is_some();
            if !is_there {
                return Err(Failure(format!("There is no conversation {conversation}. The rest is done")));
            }
            account.put_into_project(*conversation, Some(id)).await?;
        }
        if let Some(belongs) = input.this_conversation {
            account.put_into_project(work.talk.shown.id, belongs.then_some(id)).await?;
        }
        Ok(format!("Saved. {}", projects::in_short(&project, &account.groups.names().await?)).into())
    }
}

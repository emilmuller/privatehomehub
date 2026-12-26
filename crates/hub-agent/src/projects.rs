//! Projects, for the person the AI works for: what there is to them is in `hub-projects`, and which conversations belong to
//! them and where the AI works on a computer is in the books.
//!
//! **What to do in it.** That is on the page about the project in the wiki of whoever has it, see `hub_wiki::instructions`.
//! It goes where the project goes: to those who have it from now on, away with it, and back with it.
//!
//! **What is private.** A conversation knows what a project is called from the start. When the AI names it, that can come
//! from a conversation that knows something private. So the books remember the name that nothing private can have got into,
//! and with any other, a conversation is private from the start.

use std::sync::Arc;

use futures::future::BoxFuture;
use hub_changes::who_deletes;
use hub_emoji::Emoji;
use hub_postgres::trash::{self, Unwanted};
use hub_projects::{KIND as PROJECT, Projects};
use hub_protocol::{
    Audience,
    ai::{AiEvent, Computer, Conversation},
    projects::{NewProject, Project, ProjectChange, ProjectThing},
    wiki::{AppliesTo, Topic, WikiTopic},
};
use hub_wiki::{Person, Sight, Topics, Wiki, WikiError};
use hub_words::shortened;
use serde_json::Value;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    Agents,
    account::{Account, WorksFor},
    books::{Books, Talk},
    clock,
    finds::CONVERSATIONS,
    groups::Names,
    secrecy::Secrecy,
};

const LONGEST_NAME: usize = 80;
/// Those that the AI hears about without asking.
const MOST_THINGS: usize = 60;
const MOST_TALKS: i64 = 30;

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("This project no longer exists")]
    NotFound,
    #[error("Enter a name for the project")]
    NoName,
    #[error("An icon is one emoji, such as 🧳")]
    NoIcon,
    #[error("Only the person who created this project can do that")]
    NotYours,
    #[error("Some of these items no longer exist")]
    NoSuchThing,
    #[error(transparent)]
    Wiki(#[from] WikiError),
    #[error(transparent)]
    Home(#[from] hub_home::HomeError),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

type Result<T> = std::result::Result<T, ProjectError>;

/// What only this person has of a project.
#[derive(Default, sqlx::FromRow)]
struct Own {
    id: Uuid,
    computer: Option<Json<Computer>>,
    also_on: Json<Vec<Computer>>,
    archived: bool,
    open_name: String,
}

/// A project with everything that this person has of it.
struct Whole {
    project: hub_projects::Project,
    own: Own,
}

impl Whole {
    /// Whether nothing private can have got into its name.
    fn is_open(&self) -> bool {
        self.project.audience == Audience::Home || self.own.open_name == self.project.name
    }

    fn shown(self) -> Project {
        let hub_projects::Project { id, name, icon, made_by, audience, created_at } = self.project;
        let computer = self.own.computer.map(|computer| computer.0);
        let (also_on, archived) = (self.own.also_on.0, self.own.archived);
        Project { id, name, icon, audience, made_by, computer, also_on, archived, created_at }
    }
}

impl Account {
    /// None where nobody has projects, such as in a chat between people.
    async fn shelf(&self) -> Result<Option<(Projects, Uuid)>> {
        let WorksFor::Person { person, .. } = &self.works_for else { return Ok(None) };
        let mut places = vec![(Audience::Private, self.private.home.clone())];
        for group in self.groups.all() {
            places.push((Audience::Circle(group.id), self.groups.open(group.id).await?.home));
        }
        places.push((Audience::Home, self.home.home.clone()));
        Ok(Some((Projects::open(places).await?, *person)))
    }

    async fn whole(&self, id: Uuid) -> Result<(Projects, Whole)> {
        let (projects, _) = self.shelf().await?.ok_or(ProjectError::NotFound)?;
        let project = projects.one(id).await?.ok_or(ProjectError::NotFound)?;
        let own = self.books.own_project(id).await?;
        Ok((projects, Whole { project, own }))
    }

    pub async fn projects(&self) -> Result<Vec<Project>> {
        let Some((projects, _)) = self.shelf().await? else { return Ok(vec![]) };
        let all = projects.all().await?;
        let mut own = self.books.own_projects(&all.iter().map(|project| project.id).collect::<Vec<_>>()).await?;
        let whole = all.into_iter().map(|project| {
            let own = own.iter().position(|own| own.id == project.id).map(|at| own.swap_remove(at));
            Whole { project, own: own.unwrap_or_default() }.shown()
        });
        Ok(whole.collect())
    }

    pub async fn project(&self, id: Uuid) -> Result<Project> {
        Ok(self.whole(id).await?.1.shown())
    }

    /// `is_open` says that nothing private can be in its name. What a person writes about it is where the page in the wiki
    /// begins.
    pub async fn make_project(&self, new: NewProject, is_open: bool) -> Result<Project> {
        let (projects, person) = self.shelf().await?.ok_or(ProjectError::NotFound)?;
        let (name, icon) = (named(&new.name)?, emoji(&new.icon)?);
        let icon = icon.or_else(|| hub_emoji::best(&name));
        let icon = icon.map_or("", |icon| icon.as_str());
        let project = projects.make(&name, icon, person, new.audience).await?;
        let own = Own {
            id: project.id,
            computer: new.computer.map(Json),
            also_on: Json::default(),
            archived: false,
            open_name: if is_open { name } else { String::new() },
        };
        self.books.keep_project(&own).await?;
        if !new.about.trim().is_empty() {
            let (wiki, who) = self.wiki_of(new.audience).await?;
            wiki.instruct_at_length(&who, &topic(project.id).into(), &new.about).await?;
        }
        self.emit(AiEvent::ProjectsChanged);
        Ok(Whole { project, own }.shown())
    }

    /// `is_open` says that nothing private can be in a new name.
    pub async fn change_project(self: &Arc<Self>, id: Uuid, change: ProjectChange, is_open: bool) -> Result<Project> {
        let (projects, Whole { mut project, mut own }) = self.whole(id).await?;
        let before = project.clone();
        let was_open = project.audience == Audience::Home || own.open_name == project.name;
        if let Some(name) = change.name {
            project.name = named(&name)?;
        }
        if let Some(icon) = change.icon {
            project.icon = emoji(&icon)?.map_or_else(String::new, |icon| icon.as_str().into());
        }
        if let Some(audience) = change.audience.filter(|audience| *audience != project.audience) {
            let (_, person) = self.shelf().await?.ok_or(ProjectError::NotFound)?;
            if !project.belongs_to(person) {
                return Err(ProjectError::NotYours);
            }
            project.audience = audience;
        }
        let is_open = if project.name == before.name { was_open } else { is_open };
        own.open_name = if is_open { project.name.clone() } else { String::new() };
        let moves = change.computer.is_some() || change.also_on.is_some();
        if let Some(computer) = change.computer {
            let was = own.computer.take();
            if !computer.folder.is_empty() {
                own.also_on.retain(|place| place.device_id != computer.device_id);
                if let Some(was) = was.filter(|was| was.device_id != computer.device_id) {
                    self.books.move_work(id, was.device_id, computer.device_id).await?;
                }
                own.computer = Some(Json(computer));
            }
        }
        // The person decides on which computer a project is, and in which folder.
        let is_other = |place: &Computer| own.computer.as_ref().is_none_or(|main| main.device_id != place.device_id);
        if let Some(place) = change.also_on.filter(is_other) {
            place.put_among(&mut own.also_on);
        }
        own.archived = change.archived.unwrap_or(own.archived);
        own.id = id;
        // Its page in the wiki first, because that can have something that the others must not see. Then the books: with the
        // new name and the old mark, something private would look open for a moment.
        self.take_page_along(&before, &project).await?;
        self.books.keep_project(&own).await?;
        if project != before {
            projects.save(&project, before.audience).await?;
        }
        self.emit(AiEvent::ProjectsChanged);
        if moves {
            self.show_conversations_of(id).await?;
        }
        Ok(Whole { project, own }.shown())
    }

    /// Its conversations stay, and so does everything that belonged to it. They still know which project they were in, so
    /// that they are in it again when somebody restores it. Returns the change that does.
    pub async fn remove_project(self: &Arc<Self>, id: Uuid) -> Result<Uuid> {
        let (projects, person) = self.shelf().await?.ok_or(ProjectError::NotFound)?;
        let project = projects.one(id).await?.ok_or(ProjectError::NotFound)?;
        if !project.belongs_to(person) {
            return Err(ProjectError::NotYours);
        }
        projects.remove(&project).await?;
        self.wiki_of(project.audience).await?.0.drop_topic(&topic(id)).await?;
        self.delete_own_project(id, &project.name, person).await?;
        Ok(who_deletes(person).deed)
    }

    /// The databases of the home keep the project itself, see `History`. This is what only this person has of it.
    pub(crate) async fn delete_own_project(self: &Arc<Self>, id: Uuid, name: &str, person: Uuid) -> Result<bool> {
        let mut tx = self.books.pool.begin().await?;
        let own = Unwanted { table: Some("projects"), id, kind: PROJECT, name, about: &Value::Null };
        let was_there = trash::throw_away(&mut tx, who_deletes(person), own).await?;
        tx.commit().await?;
        self.project_changed(id).await?;
        Ok(was_there)
    }

    // Its page in the wiki

    /// The wiki of those who have a project, and who writes there.
    async fn wiki_of(&self, audience: Audience) -> Result<(Wiki, Person)> {
        let WorksFor::Person { user, person } = self.works_for else { return Err(ProjectError::NotFound) };
        let wiki = self.hub.wikis.of(audience, user, person).await?;
        Ok((wiki, Person { id: user, name: self.whom().await? }))
    }

    /// The page is with those who have the project, and has its name.
    async fn take_page_along(&self, before: &hub_projects::Project, now: &hub_projects::Project) -> Result<()> {
        let WorksFor::Person { person, .. } = self.works_for else { return Ok(()) };
        let topic = topic(now.id);
        let (wiki, who) = self.wiki_of(before.audience).await?;
        if before.name != now.name {
            wiki.rename_topic(&who, &topic, &page_name(&before.name), &page_name(&now.name)).await?;
        }
        if before.audience == now.audience {
            return Ok(());
        }
        match wiki.page_about(&topic.into(), Sight::All).await {
            Ok(page) => Ok(self.hub.wikis.show_to(&who, person, page.card.id, now.audience).await?),
            Err(WikiError::NotFound) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// What people want in it, for whoever may know all of it. Empty if nobody has said anything.
    pub async fn wanted_in(&self, project: &Project) -> Result<String> {
        let (wiki, _) = self.wiki_of(project.audience).await?;
        let told = wiki.instructions(&[topic(project.id).into()], Sight::All).await?;
        Ok(told.into_iter().map(|page| page.asked).collect())
    }

    /// The project is there again.
    pub(crate) async fn restore_page_of(&self, id: Uuid) -> Result<()> {
        let project = match self.project(id).await {
            Err(ProjectError::NotFound) => return Ok(()),
            project => project?,
        };
        let (wiki, who) = self.wiki_of(project.audience).await?;
        Ok(wiki.restore_topic(&who, &topic(id)).await?)
    }

    /// It was deleted or restored.
    pub(crate) async fn project_changed(self: &Arc<Self>, id: Uuid) -> Result<()> {
        self.show_conversations_of(id).await?;
        self.emit(AiEvent::ProjectsChanged);
        self.show_changes();
        Ok(())
    }

    /// The AI works somewhere else in all of them, or may do more or less there.
    async fn show_conversations_of(self: &Arc<Self>, project: Uuid) -> Result<()> {
        for conversation in self.books.talks_of(project).await? {
            self.show_conversation(conversation).await?;
        }
        Ok(())
    }

    async fn show_conversation(self: &Arc<Self>, id: Uuid) -> Result<()> {
        if let Some(talk) = self.books.talk(id).await? {
            self.changed(CONVERSATIONS, id);
            self.show(talk.shown);
            // What waits for a yes may be allowed now.
            self.nudge(id);
        }
        Ok(())
    }

    /// Puts a conversation into a project, or takes it out of the one it is in.
    pub async fn put_into_project(self: &Arc<Self>, conversation: Uuid, project: Option<Uuid>) -> Result<()> {
        let computer = match project {
            Some(project) => self.project(project).await?.computer,
            None => None,
        };
        let was = self.books.talk(conversation).await?.and_then(|talk| talk.shown.computer);
        self.books.set_project(conversation, project).await?;
        if let (Some(was), Some(computer)) = (was, computer) {
            self.books.move_work(conversation, was.device_id, computer.device_id).await?;
        }
        self.show_conversation(conversation).await
    }

    pub async fn things_of(&self, project: Uuid) -> Result<Vec<ProjectThing>> {
        let (projects, _) = self.whole(project).await?;
        Ok(projects.things(project).await?)
    }

    pub async fn add_to_project(&self, project: Uuid, things: &[Uuid]) -> Result<()> {
        /// A file that has just arrived is not in the databases yet.
        const TRIES: usize = 20;
        let (projects, whole) = self.whole(project).await?;
        let mut left = things.to_vec();
        for _ in 0..TRIES {
            left = projects.add(&whole.project, &left).await?;
            if left.is_empty() {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        Err(ProjectError::NoSuchThing)
    }

    pub async fn take_out_of_project(&self, project: Uuid, thing: Uuid) -> Result<()> {
        let (projects, _) = self.whole(project).await?;
        Ok(projects.take_out(project, thing).await?)
    }
}

fn named(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() { Err(ProjectError::NoName) } else { Ok(shortened(&name, LONGEST_NAME)) }
}

fn topic(project: Uuid) -> Topic {
    Topic::project(project)
}

/// What the page about it is called, so that it is not taken for one that says what is known.
fn page_name(project: &str) -> String {
    format!("Project {project}")
}

/// People can give instructions for each of their projects.
impl Topics for Agents {
    fn topics(&self, user: Uuid, person: Uuid) -> BoxFuture<'_, anyhow::Result<Vec<WikiTopic>>> {
        Box::pin(async move {
            let projects = self.account(user, person).await?.projects().await?;
            let topics = projects.into_iter().filter(|project| !project.archived).map(|project| WikiTopic {
                applies_to: topic(project.id).into(),
                name: page_name(&project.name),
                audience: project.audience,
            });
            Ok(topics.collect())
        })
    }
}

fn emoji(icon: &str) -> Result<Option<&'static Emoji>> {
    if icon.is_empty() { Ok(None) } else { hub_emoji::find(icon).map(Some).ok_or(ProjectError::NoIcon) }
}

impl Books {
    async fn own_projects(&self, ids: &[Uuid]) -> sqlx::Result<Vec<Own>> {
        sqlx::query_as("select * from projects where id = any($1)").bind(ids).fetch_all(&self.pool).await
    }

    async fn own_project(&self, id: Uuid) -> sqlx::Result<Own> {
        let own = sqlx::query_as("select * from projects where id = $1").bind(id).fetch_optional(&self.pool).await?;
        Ok(own.unwrap_or_default())
    }

    async fn keep_project(&self, own: &Own) -> sqlx::Result<()> {
        sqlx::query(
            "insert into projects (id, computer, also_on, archived, open_name) values ($1, $2, $3, $4, $5)
             on conflict (id) do update set computer = excluded.computer, also_on = excluded.also_on,
                 archived = excluded.archived, open_name = excluded.open_name",
        )
        .bind(own.id)
        .bind(&own.computer)
        .bind(&own.also_on)
        .bind(own.archived)
        .bind(&own.open_name)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn set_project(&self, conversation: Uuid, project: Option<Uuid>) -> sqlx::Result<()> {
        // Helpers work where whoever asked them does.
        sqlx::query(
            "update conversations set project_id = $2 where id = $1 or parent_id = $1 and project_id is not null",
        )
        .bind(conversation)
        .bind(project)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn talks_of(&self, project: Uuid) -> sqlx::Result<Vec<Uuid>> {
        let query = "select id from conversations where project_id = $1";
        sqlx::query_scalar(query).bind(project).fetch_all(&self.pool).await
    }

    /// Conversations with people in a project, newest first.
    pub async fn latest_of(&self, project: Uuid, most: i64) -> sqlx::Result<Vec<(Uuid, String, jiff_sqlx::Timestamp)>> {
        sqlx::query_as(
            "select id, title, updated_at from conversations
             where project_id = $1 and kind in ('chat', 'task') order by updated_at desc limit $2",
        )
        .bind(project)
        .bind(most)
        .fetch_all(&self.pool)
        .await
    }
}

// What the AI knows about the project that a conversation is in

/// The project of a conversation, for whoever works on that.
pub struct Here {
    project: Project,
    /// Who may know what the AI hears of it before the conversation begins: its name, and what a group wants in it.
    pub secrecy: Secrecy,
    /// Who has it, for the AI.
    whose: String,
    things: Vec<ProjectThing>,
}

impl Here {
    /// None if the conversation is in no project, or in one that is gone.
    pub async fn of(account: &Account, talk: &Conversation) -> anyhow::Result<Option<Self>> {
        let Some(id) = talk.project else { return Ok(None) };
        let (projects, whole) = match account.whole(id).await {
            Ok(found) => found,
            Err(ProjectError::NotFound) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let things = projects.things(id).await?;
        let audience = whole.project.audience;
        let secrecy = match audience {
            Audience::Private if whole.is_open() => Secrecy::Open,
            audience => audience.into(),
        };
        let whose = match audience {
            Audience::Private => String::new(),
            _ => account.groups.names().await?.who(audience),
        };
        Ok(Some(Self { secrecy, whose, project: whole.shown(), things }))
    }

    /// What the page about it applies to, and whose wiki that is in.
    pub fn page(&self) -> (AppliesTo, Audience) {
        (topic(self.project.id).into(), self.project.audience)
    }

    /// What it reads before the conversation begins, besides what people want in it.
    pub fn instructions(&self, person: &str) -> String {
        let Project { id, name, audience, .. } = &self.project;
        let whose = match audience {
            Audience::Private => format!("a project that only {person} has"),
            Audience::Home => "a project that everybody at home has, each with conversations of their own".into(),
            Audience::Circle(_) => {
                format!("a project that {person} shares with {}, each with conversations of their own", self.whose)
            }
        };
        format!(
            "# The project “{name}”\nThis conversation belongs to {whose}. Its instructions hold for all of its \
             conversations, and you have them with what people want from you, on the page “{}”. When {person} decides \
             something or says how they want it that the other conversations need as well, add it there: with remember \
             and applies_to “{}”, in as few words as possible. What will matter outside of this project goes into \
             remember without applies_to. When search gets the id of the project ({id}) in “with”, it finds only what \
             belongs to it.",
            page_name(name),
            topic(*id),
        )
    }

    /// What it should have in mind, by topic. The names of other conversations and of what not everybody sees join once the
    /// conversation is private anyway.
    pub async fn topics(
        &self,
        account: &Account,
        talk: &Talk,
        secrecy: &Secrecy,
    ) -> anyhow::Result<Vec<(String, String)>> {
        let (id, private) = (self.project.id, *secrecy == Secrecy::Own);
        let (open, own): (Vec<_>, Vec<_>) = self.things.iter().partition(|thing| secrecy.includes(thing.audience));
        let mut lines: Vec<String> = open.iter().take(MOST_THINGS).map(|thing| said(thing)).collect();
        if open.len() > MOST_THINGS {
            lines.push(format!("And {} more, which you see when you open the project.", open.len() - MOST_THINGS));
        }
        if !own.is_empty() {
            let count = own.len();
            lines.push(format!("{count} more that not everybody at home sees. Opening the project shows them, which makes this conversation private."));
        }
        if lines.is_empty() {
            lines.push("Nothing yet.".into());
        }
        let mut topics = vec![("What belongs to the project".to_owned(), lines.join("\n"))];
        let others = account.books.latest_of(id, MOST_TALKS + 1).await?;
        let others: Vec<_> = others.into_iter().filter(|(other, ..)| *other != talk.shown.id).collect();
        if private && !others.is_empty() {
            // Without the time of each, which would make this new all the time.
            let lines = others.iter().map(|(id, title, _)| format!("- “{title}” (id {id})"));
            let lines = lines.collect::<Vec<_>>().join("\n");
            let hint = "Open one when what was said there matters here.";
            topics.push(("Other conversations in the project".into(), format!("{hint}\n{lines}")));
        } else if !others.is_empty() {
            let hint = "There are some. Opening the project lists them, which makes this conversation private.";
            topics.push(("Other conversations in the project".into(), hint.into()));
        }
        Ok(topics)
    }
}

fn said(thing: &ProjectThing) -> String {
    let whose = match thing.audience {
        Audience::Home => "",
        Audience::Private => ", private",
        Audience::Circle(_) => ", in a group",
    };
    format!("- “{}” ({}{whose}, id {})", thing.name, thing.kind.replace('_', " "), thing.id)
}

/// Everything about one project, for the AI.
pub async fn in_full(account: &Account, id: Uuid) -> anyhow::Result<String> {
    let project = account.project(id).await?;
    let mut text = in_short(&project, &account.groups.names().await?);
    let wanted = account.wanted_in(&project).await?;
    let wanted = if wanted.is_empty() { "Nothing yet." } else { wanted.trim_end() };
    let topic = topic(id);
    text += &format!("\n\n## Its instructions (applies_to {topic})\n{wanted}\n\n## What belongs to it\n");
    let things = account.things_of(id).await?;
    let lines = things.iter().map(said).collect::<Vec<_>>();
    text += &if lines.is_empty() { "Nothing yet.".into() } else { lines.join("\n") };
    text += "\n\n## The conversations of this person in it\n";
    let zone = account.zone().await?;
    let talks = account.books.latest_of(id, 200).await?;
    let lines = talks
        .iter()
        .map(|(id, title, at)| format!("- “{title}” (last on {}, id {id})", clock::written(at.to_jiff(), &zone)));
    let lines = lines.collect::<Vec<_>>();
    text += &if lines.is_empty() { "None yet.".into() } else { lines.join("\n") };
    Ok(text)
}

/// One project on a line, for the AI.
pub fn in_short(project: &Project, groups: &Names) -> String {
    let whose = match project.audience {
        Audience::Private => "only this person".into(),
        audience => groups.who(audience),
    };
    let places = project.computer.iter().chain(&project.also_on);
    let places: Vec<_> = places.map(|place| format!("in {} on “{}”", place.folder, place.name)).collect();
    let folder = if places.is_empty() { String::new() } else { format!(", works {}", places.join(" and ")) };
    let put_away = if project.archived { ", put away" } else { "" };
    format!("“{}” (for {whose}{folder}{put_away}, id {})", project.name, project.id)
}

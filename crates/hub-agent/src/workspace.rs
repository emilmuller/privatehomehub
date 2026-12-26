//! Where a conversation works. One that has no folder from its project gets one of its own on one of the person's computers,
//! when it needs one for the first time, so nobody has to think of it. They can choose another folder at any time, on any of
//! their computers.
//!
//! It can use several computers, with one folder on each: the main place, and those that it is [also on](Conversation). The AI
//! names another computer when that suits a part of the work better, and gets a folder there in the same way. For a project
//! with a folder, that counts for all of its conversations, so that what was built there once is still there the next time.

use std::{collections::HashMap, sync::Arc};

use hub_protocol::ai::{
    Computer, Conversation, Freedom,
    computer::{Rules, Surroundings},
    computers::{AboutComputer, Ask, KnownComputer, THE_HUB},
};
use hub_protocol::projects::ProjectChange;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{account::Account, books::Talk, computers::NotDone, finds::CONVERSATIONS, folder, on_the_hub::ABOUT_IT};

/// The topic that says where a conversation works.
pub const PLACE: &str = "Where you work";
const COMPUTERS: &str = "Computers of this person";

impl Account {
    /// Gives a conversation a folder of its own, on that computer if one is named. Otherwise it is the one that somebody
    /// writes on, or one that all of their devices may use. If it has a place there already, it is that one.
    pub async fn give_folder(self: &Arc<Self>, talk: &Talk, on: Option<Uuid>) -> Result<Computer, NotDone> {
        self.give_folder_for(talk, on, true).await
    }

    /// The same for something that the hub itself may not be able to do.
    pub async fn give_folder_for(
        self: &Arc<Self>,
        talk: &Talk,
        on: Option<Uuid>,
        works_on_the_hub: bool,
    ) -> Result<Computer, NotDone> {
        // Helpers begin at the same moment, and share the folder of whoever has sent them.
        let _turn = self.computers.giving.lock().await;
        let first = self.first_of(talk).await?;
        let there = |talk: &Talk| match on {
            Some(on) => talk.shown.place_on(on).cloned(),
            None => talk.shown.computer.clone(),
        };
        if let Some(there) = there(talk) {
            return Ok(there);
        }
        let computer = match there(&first) {
            Some(computer) => computer,
            None => self.new_folder(&first, on, works_on_the_hub).await?,
        };
        // One that goes to another computer goes alone.
        if on.is_none() && first.shown.id != talk.shown.id && first.shown.computer.is_none() {
            self.work_there(first.shown.id, Some(&computer)).await?;
        }
        self.also_work_there(talk, &computer).await?;
        Ok(computer)
    }

    /// The conversation that this one is a part of.
    async fn first_of(&self, talk: &Talk) -> Result<Talk, NotDone> {
        let mut first = self.books.talk(talk.shown.id).await.map_err(anyhow::Error::from)?.unwrap_or(talk.clone());
        while let Some(parent) = first.shown.parent {
            match self.books.talk(parent).await.map_err(anyhow::Error::from)? {
                // What lies in the folder of a project is not for whatever else somebody needs on the way.
                Some(parent) if !parent.is_in_a_folder => first = parent,
                _ => break,
            }
        }
        Ok(first)
    }

    async fn new_folder(
        self: &Arc<Self>,
        talk: &Talk,
        on: Option<Uuid>,
        works_on_the_hub: bool,
    ) -> Result<Computer, NotDone> {
        let mut known = self.known_computers().await?;
        known.retain(|computer| works_on_the_hub || on.is_some() || computer.id != THE_HUB);
        let usable = match on {
            // It says itself what is wrong with it.
            Some(on) => known.iter().filter(|computer| computer.id == on).collect(),
            None => usable(&known, talk),
        };
        let mut trouble = None;
        for computer in usable {
            let project = match talk.shown.project.filter(|_| talk.is_in_a_folder) {
                Some(project) => Some(self.project(project).await.map_err(anyhow::Error::from)?),
                None => None,
            };
            let (conversation, name) = match project {
                Some(project) => (project.id, project.name),
                None => (talk.shown.id, talk.shown.title.clone()),
            };
            // Its owner sees what the folders there are called, and doesn't have to know what this is about.
            let name = if computer.lent_by.is_some() { String::new() } else { name };
            let ask = Ask::OwnFolder { conversation, name, is_from_here: is_from_here(computer, talk) };
            match self.ask_computer(computer.id, ask).await {
                Ok(folder) => {
                    return Ok(Computer {
                        device_id: computer.id,
                        name: computer.name.clone(),
                        folder: serde_json::from_value(folder).map_err(anyhow::Error::from)?,
                        platform: computer.platform.clone(),
                        freedom: Freedom::Files,
                        is_own: true,
                    });
                }
                Err(error) => trouble = Some(error),
            }
        }
        Err(trouble.unwrap_or_else(|| NotDone::NoneIsReady(what_is_missing(&known))))
    }

    /// From now on a conversation works mainly somewhere else, or nowhere until it needs a folder again.
    pub async fn work_there(self: &Arc<Self>, id: Uuid, computer: Option<&Computer>) -> anyhow::Result<()> {
        let Some(before) = self.books.talk(id).await? else { return Ok(()) };
        if before.is_in_a_folder {
            // The project says where that is, and the conversation which one comes first.
            if let Some(place) = computer.and_then(|computer| before.shown.place_on(computer.device_id)) {
                self.show(self.books.work_mainly_on(id, place.device_id).await?.shown);
            }
            return Ok(());
        }
        let Conversation { computer: was, mut also_on, .. } = before.shown;
        match computer {
            Some(computer) => also_on.retain(|place| place.device_id != computer.device_id),
            None => also_on.clear(),
        }
        if let (Some(was), Some(computer)) = (was, computer) {
            self.books.move_work(id, was.device_id, computer.device_id).await?;
        }
        self.places_are(id, computer, &also_on).await
    }

    /// From now on a conversation works there as well, or only there if it had no place yet. A place that it had on the same
    /// computer is replaced, and an empty folder ends the work there.
    pub async fn also_work_there(self: &Arc<Self>, talk: &Talk, computer: &Computer) -> anyhow::Result<()> {
        let Conversation { id, computer: main, mut also_on, project, .. } = talk.shown.clone();
        let is_main = main.as_ref().is_none_or(|main| main.device_id == computer.device_id);
        match project.filter(|_| talk.is_in_a_folder) {
            Some(project) => {
                let change = ProjectChange { also_on: Some(computer.clone()), ..ProjectChange::default() };
                self.change_project(project, change, true).await?;
                Ok(())
            }
            None if is_main => self.work_there(id, Some(computer).filter(|computer| !computer.folder.is_empty())).await,
            None => {
                computer.clone().put_among(&mut also_on);
                self.places_are(id, main.as_ref(), &also_on).await
            }
        }
    }

    pub(crate) async fn places_are(
        self: &Arc<Self>,
        id: Uuid,
        main: Option<&Computer>,
        also_on: &[Computer],
    ) -> anyhow::Result<()> {
        let talk = self.books.set_places(id, main, also_on).await?;
        self.changed(CONVERSATIONS, id);
        self.show(talk.shown);
        // What waits for a yes may be allowed now.
        self.nudge(id);
        Ok(())
    }

    /// Everything about the place where a conversation works that the AI should know before it begins there. One that has none
    /// yet gets it when it does something there, and not before.
    pub async fn place_for(self: &Arc<Self>, talk: &Talk) -> Result<Vec<(String, String)>, NotDone> {
        let first = self.first_of(talk).await?;
        let known = self.known_computers().await?;
        if let Some(computer) = talk.shown.computer.as_ref().or(first.shown.computer.as_ref()) {
            let around = self.look_around(talk.shown.id, computer).await;
            let lenders = self.lenders(&known).await?;
            let mut topics = topics(computer, around.as_ref(), &known, &lenders);
            topics.extend(all_computers(talk, &known, &lenders));
            return Ok(topics);
        }
        let usable = usable(&known, &first);
        let computer = usable.first().ok_or_else(|| NotDone::NoneIsReady(what_is_missing(&known)))?;
        let lenders = self.lenders(&known).await?;
        let place = format!(
            "On “{}”, in a new folder for this conversation. It is made automatically as soon as you use a tool there.{}",
            computer.name,
            belongs_to(computer, &lenders)
        );
        let about = &computer.about;
        let mut topics = vec![(PLACE.to_owned(), place)];
        if computer.id == THE_HUB {
            topics.push((folder::MAY.into(), ABOUT_IT.into()));
        } else {
            let system = format!("{}. Commands run in {}.", about.system, about.shell);
            topics.extend(folder::what_it_may(Freedom::Files, about));
            topics.push(("The computer".to_owned(), folder::system_and_programs(&system, &about.programs)));
        }
        topics.extend(all_computers(talk, &known, &lenders));
        Ok(topics)
    }

    /// The names of the people whose computers this person may use.
    pub async fn lenders(&self, known: &[KnownComputer]) -> anyhow::Result<HashMap<Uuid, String>> {
        let mut names = HashMap::new();
        for person in known.iter().filter_map(|computer| computer.lent_by) {
            if !names.contains_key(&person) {
                names.insert(person, self.name_of(person).await?);
            }
        }
        Ok(names)
    }

    /// What a computer has said about itself the last time.
    pub async fn about_computer(&self, computer: Uuid) -> sqlx::Result<AboutComputer> {
        let query = "select about from computers where device_id = $1";
        let about: Option<Json<AboutComputer>> =
            sqlx::query_scalar(query).bind(computer).fetch_optional(&self.books.pool).await?;
        Ok(about.unwrap_or_default().0)
    }
}

/// Whether somebody writes on this one.
fn is_from_here(computer: &KnownComputer, talk: &Talk) -> bool {
    talk.written_on == Some(computer.id)
}

/// Whether a conversation gets a folder on it. The person has said so on that computer.
fn is_allowed(computer: &KnownComputer, talk: &Talk) -> bool {
    let about = &computer.about;
    // Nothing of the person is within reach there.
    computer.id == THE_HUB || about.is_for_every_chat && (is_from_here(computer, talk) || about.is_shared)
}

/// The computers where a conversation can get a folder of its own right now, the best one first.
fn usable<'a>(known: &'a [KnownComputer], talk: &Talk) -> Vec<&'a KnownComputer> {
    let mut usable: Vec<_> = known.iter().filter(|computer| computer.is_on && is_allowed(computer, talk)).collect();
    // The hub does less than a computer, but nobody turns it off. So it comes first where nobody is there. Those of others
    // are only for when none of their own can do it, and neither can the hub.
    let is_hub = |computer: &KnownComputer| computer.id == THE_HUB;
    usable.sort_by_key(|computer| {
        (computer.lent_by.is_some(), !is_from_here(computer, talk), is_hub(computer) == talk.written_on.is_some())
    });
    usable
}

/// Why there is no computer to work on, for the AI, which tells the person what helps.
fn what_is_missing(known: &[KnownComputer]) -> String {
    let named = |computers: Vec<&KnownComputer>| {
        computers.iter().map(|computer| format!("“{}”", computer.name)).collect::<Vec<_>>().join(", ")
    };
    let (on, off): (Vec<_>, Vec<_>) = known.iter().partition(|computer| computer.is_on);
    let mut text = "This needs a computer of the person, and none is ready.".to_owned();
    if known.is_empty() {
        text += " It works as soon as they open the hub's app on a computer and sign in there.";
    }
    if !off.is_empty() {
        text += &format!(" Off, or the hub's app isn't open there: {}. It works as soon as it is.", named(off));
    }
    if !on.is_empty() {
        let on = named(on);
        text += &format!(" On, but not allowed for this chat: {on}. It can be allowed there, in Settings > Computers.");
    }
    text + " Tell the person what they can do, and that you go on then."
}

/// Whose computer it is, if it is somebody else's.
fn belongs_to(computer: &KnownComputer, lenders: &HashMap<Uuid, String>) -> String {
    let Some(owner) = computer.lent_by.and_then(|person| lenders.get(&person)) else { return String::new() };
    format!(
        " This computer belongs to {owner}, who lets the person use it and can open the files there. So put nothing private \
         there that the work doesn't need."
    )
}

/// What it should have in mind about the place where it works.
pub fn topics(
    computer: &Computer,
    around: Option<&Surroundings>,
    known: &[KnownComputer],
    lenders: &HashMap<Uuid, String>,
) -> Vec<(String, String)> {
    let whose = match computer.is_own {
        true => "a folder that was made for this conversation",
        false => "a folder that the person has chosen",
    };
    let mut place = format!("You work in {} on “{}”, {whose}.", computer.folder, computer.name);
    if around.is_none() {
        place += " That computer doesn't answer at the moment. What you ask it for is done when it is back.";
    }
    let known = known.iter().find(|known| known.id == computer.device_id);
    place += &known.map(|known| belongs_to(known, lenders)).unwrap_or_default();
    let mut topics = vec![(PLACE.to_owned(), place)];
    if computer.device_id == THE_HUB {
        topics.push((folder::MAY.into(), ABOUT_IT.into()));
        topics.extend(around.map(|around| (folder::FILES.into(), folder::files_in(around))));
        return topics;
    }
    let about = known.map(|known| &known.about);
    topics.extend(folder::topics(computer, about.unwrap_or(&AboutComputer::default()), around));
    topics
}

/// How a topic is called that is about another place than the main one.
pub fn on(computer: &str, topic: &str) -> String {
    format!("On “{computer}”: {topic}")
}

/// Each computer once. Of one that is there twice, the one where the conversation works counts.
pub fn each_once<'a>(known: &'a [KnownComputer], talk: &Talk) -> Vec<&'a KnownComputer> {
    KnownComputer::each_once(known, |computer| talk.shown.place_on(computer).is_some())
}

/// The topic about rules that lie in a place of a conversation.
pub fn rules(talk: &Conversation, place: Option<&Computer>, rules: &Rules) -> (String, String) {
    let (topic, text) = folder::rules_of_a_project(rules);
    let is_main = |place: &&Computer| talk.computer.as_ref().is_some_and(|main| main.device_id == place.device_id);
    (place.filter(|place| !is_main(place)).map_or(topic.clone(), |place| on(&place.name, &topic)), text)
}

/// What it is good for, among the computers.
const HUB: &str = "the hub itself, always on. Only files and Python, for when no other computer is there";

const CHOOSING: &str = "\
Name one in `computer` to do a part of the work there. Where you have no folder yet, you get one the first time. Stay where \
you are unless another one is clearly better for a part: it has a program that the part needs, such as Xcode for an iPhone \
app, or the part takes long and it is much stronger. Say in a few words where you go and why. Several can work at the same \
time. Files don't come along by themselves: copy_files brings them, also what isn't committed yet.";

const OF_OTHERS: &str = " Take one that belongs to someone else only if none of the person's own can do it, or if they ask \
for it: its owner can open the files there.";

/// What the AI can choose from. Nothing if there is only one.
pub fn all_computers(
    talk: &Talk,
    known: &[KnownComputer],
    lenders: &HashMap<Uuid, String>,
) -> Option<(String, String)> {
    let all = each_once(known, talk);
    let line = |computer: &&KnownComputer| {
        let is_main = talk.shown.computer.as_ref().is_some_and(|main| main.device_id == computer.id);
        let has_place = talk.shown.place_on(computer.id).is_some();
        let state = match computer.is_on {
            false => "off, or the hub's app isn't open there",
            true if !has_place && !is_allowed(computer, talk) => {
                "on, but the person has to allow it there first, in Settings > Computers"
            }
            true => "on",
        };
        let place = match (is_main, has_place) {
            (true, _) => ", where you work",
            (_, true) => ", with a folder for you",
            _ => "",
        };
        let writes = if is_from_here(computer, talk) { ", where the person writes" } else { "" };
        let owner = computer.lent_by.and_then(|person| lenders.get(&person));
        let owner = owner.map(|owner| format!(", belongs to {owner}")).unwrap_or_default();
        let AboutComputer { system, programs, .. } = &computer.about;
        let has = [system.clone(), computer.about.strength().unwrap_or_default(), programs.join(", ")];
        let has = if computer.id == THE_HUB { [HUB.into(), String::new(), String::new()] } else { has };
        let has: Vec<_> = has.into_iter().filter(|one| !one.is_empty()).collect();
        format!("- “{}” ({state}{place}{writes}{owner}): {}", computer.name, has.join(". "))
    };
    let lines: Vec<_> = all.iter().map(line).collect();
    let others = if all.iter().any(|computer| computer.lent_by.is_some()) { OF_OTHERS } else { "" };
    (lines.len() > 1).then(|| (COMPUTERS.to_owned(), format!("{CHOOSING}{others}\n{}", lines.join("\n"))))
}

//! Skills and instructions that others wrote for AI assistants, and how they get into the hub.
//!
//! - Somebody gives the hub a link, a command from some instructions, a file or a text. The hub opens it and shows
//!   everything that is in there. Nothing gets into the wiki before a person has picked it, and never by an assistant.
//! - What was found stays in memory for a while and is written nowhere.
//! - Words of a stranger give the assistant no rights. A skill can only ask for what the person could do anyway, and
//!   whatever leaves the hub asks as always.
//!
//! [`link`] understands what people paste, [`fetch`] downloads it, [`unpack`] opens archives, [`read`] finds out what is in
//! there, and [`picked`] makes pages of it. [`folder`] is the way back, for another program.

mod fetch;
mod folder;
mod included;
mod leads;
mod link;
mod picked;
mod read;
mod routes;
#[cfg(test)]
mod tests;
mod unpack;

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use hub_agent_files::rules;
use hub_connectors::{Connectors, Who, words};
use hub_internet::{Internet, is_at_home, owner_of};
use hub_protocol::skills::{FoundSkills, InstructionsOffer, Package};
use hub_wiki::Brought;
use parking_lot::{Mutex, MutexGuard};
use url::Url;
use uuid::Uuid;

use leads::Leads;
use link::{Place, Repository};
use read::Contents;
pub use routes::router;
use unpack::{Archive, Folder};

/// How long somebody can take to read what they have found.
const KEPT: Duration = Duration::from_secs(2 * 60 * 60);
const MOST_KEPT: usize = 8;
const MOST_BYTES: usize = 256 * 1024 * 1024;
/// More than this is no text that somebody has pasted for an assistant.
const LONGEST_TEXT: usize = 512 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// All of them have words for people.
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
    /// It may work the next time.
    #[error("{0}")]
    Later(String),
}

#[derive(Clone)]
pub struct Skills(Arc<Inner>);

struct Inner {
    /// Never leads to a device at home.
    internet: Internet,
    /// Also leads there, for administrators.
    at_home: Internet,
    connectors: Connectors,
    opened: Mutex<HashMap<Uuid, Arc<Opened>>>,
    leads: Leads,
}

/// Something that somebody looks at.
struct Opened {
    /// Whose it is. Nobody else hears what somebody is looking at.
    user: Uuid,
    at: Instant,
    package: Package,
    placed: Option<Placed>,
    /// What the file is called that somebody has chosen.
    file: Option<String>,
    files: Folder,
}

/// Where in a repository the paths of a package begin.
struct Placed {
    at: Repository,
    branch: Option<String>,
    folder: String,
}

impl Opened {
    fn size(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }
}

/// Where a package is from.
#[derive(Default)]
struct From {
    link: Option<String>,
    publisher: Option<String>,
    version: Option<String>,
    placed: Option<Placed>,
}

impl Skills {
    pub fn new(internet: Internet, connectors: Connectors) -> reqwest::Result<Self> {
        let at_home = Internet::new(false)?;
        Ok(Self(Arc::new(Inner { internet, at_home, connectors, opened: Mutex::default(), leads: Leads::default() })))
    }

    /// What is behind a link or in a text, or what has this word in it.
    pub async fn look(&self, who: Who, text: &str) -> Result<FoundSkills, Error> {
        if text.len() > LONGEST_TEXT {
            return Err(Error::Invalid("This text is too long".into()));
        }
        // Whoever copies a whole file begins with its first line.
        let found = if text.trim_start().starts_with("---") {
            Some((From::default(), read::text("", text)?))
        } else if let Some(included) = included::at(text) {
            Some(included?)
        } else {
            match link::read(text) {
                Some(Place::Repository(at)) => Some(self.repository(&at).await?),
                Some(Place::Web(url)) => fetch::web(self.reach(who, &url)?, &url).await?.map(|(link, contents)| {
                    let publisher = owner_of(&link);
                    (From { link: Some(link), publisher, ..From::default() }, contents)
                }),
                None => {
                    let leads = self.0.leads.find(&self.0.internet, text).await;
                    return Ok(FoundSkills { package: None, leads });
                }
            }
        };
        let package = found.map(|(from, contents)| self.keep(who, "", from, contents)).transpose()?;
        Ok(FoundSkills { package, leads: Vec::new() })
    }

    /// What may open this address for somebody.
    fn reach(&self, who: Who, url: &Url) -> Result<&Internet, Error> {
        match is_at_home(url.as_str()) {
            false => Ok(&self.0.internet),
            true if who.is_in_charge => Ok(&self.0.at_home),
            true => Err(Error::Invalid("Only administrators can open addresses at home".into())),
        }
    }

    async fn repository(&self, at: &Repository) -> Result<(From, Contents), Error> {
        let mut fetched = fetch::repository(&self.0.internet, at).await?;
        only(&mut fetched.contents, at)?;
        let link = at.link(fetched.branch.as_deref(), &fetched.within);
        let publisher = format!("{} on {}", at.owner(), at.site.name());
        let version = fetched.contents.version.take().or(fetched.commit.map(|commit| commit.chars().take(7).collect()));
        let folder = read::begins(&fetched.within, &fetched.contents).to_owned();
        let placed = Some(Placed { at: at.clone(), branch: fetched.branch, folder });
        Ok((From { link: Some(link), publisher: Some(publisher), version, placed }, fetched.contents))
    }

    /// Opens a file that somebody has chosen.
    pub async fn open(&self, who: Who, name: &str, bytes: Vec<u8>) -> Result<Package, Error> {
        let contents = match Archive::new(bytes) {
            Ok(archive) => fetch::unpacked(archive, String::new()).await?.0,
            Err(bytes) => {
                let text = String::from_utf8(bytes)
                    .map_err(|_| Error::Invalid("The hub can only open texts and zip files".into()))?;
                read::text(name, &text)?
            }
        };
        self.keep(who, name, From::default(), contents)
    }

    pub fn package(&self, who: Who, id: Uuid) -> Result<Package, Error> {
        Ok(self.opened(who, id)?.package.clone())
    }

    /// What is written in one of the files, for people. Nothing if it isn't a text.
    pub fn file(&self, who: Who, id: Uuid, path: &str) -> Result<Option<String>, Error> {
        let opened = self.opened(who, id)?;
        let bytes = opened.files.get(path).ok_or_else(|| Error::NotFound("This file isn't in there".into()))?;
        Ok(std::str::from_utf8(bytes).ok().filter(|text| !text.contains('\0')).map(str::to_owned))
    }

    /// Everything that somebody has picked, as pages of a wiki.
    fn picked(&self, who: Who, id: Uuid, paths: &[String]) -> Result<Vec<Brought>, Error> {
        picked::picked(&*self.opened(who, id)?, paths)
    }

    /// `file` is the name of the file that somebody has chosen.
    fn keep(&self, who: Who, file: &str, from: From, contents: Contents) -> Result<Package, Error> {
        let Contents { name, about, version, skills, mut instructions, servers, left_out, files } = contents;
        if let Some(placed) = &from.placed {
            let project = placed.at.name.rsplit('/').next().unwrap_or(&placed.at.name);
            let is_named_like_others = |one: &&mut InstructionsOffer| {
                rules::has_common_name(&one.path) && one.name == read::name_for_people(&one.path)
            };
            for one in instructions.iter_mut().filter(is_named_like_others) {
                one.name = format!("{} ({})", words(project), read::name_of(&one.path));
            }
        }
        if skills.is_empty() && instructions.is_empty() && servers.is_empty() {
            let nothing = "There are no skills or instructions in there";
            return Err(Error::Invalid(match left_out.is_empty() {
                true => nothing.into(),
                false => format!("{nothing} that the hub can use. It only has this: {}", left_out.join("; ")),
            }));
        }
        let last = |link: &String| {
            let end = link.trim_end_matches('/').rsplit('/').next().unwrap_or(link);
            let end = end.split(['?', '#']).next().unwrap_or(end);
            // The address of a website is its name.
            if end.contains('.') { end.trim_start_matches("www.").to_owned() } else { words(end) }
        };
        // One thing says best itself what it is.
        let of_one = match (&skills[..], &instructions[..]) {
            ([skill], []) => Some(skill.name.clone()),
            ([], [instructions]) => Some(instructions.name.clone()),
            _ => None,
        };
        let of_file = Some(file.split('.').next().unwrap_or(file).to_owned()).filter(|name| !name.is_empty());
        let name = name.or(of_one).or(of_file).map(|name| words(&name)).or_else(|| from.link.as_ref().map(last));
        let package = Package {
            id: Uuid::now_v7(),
            name: name.unwrap_or_default(),
            about,
            link: from.link,
            publisher: from.publisher,
            version: version.or(from.version),
            skills,
            instructions,
            servers: self.0.connectors.offers(who, servers),
            left_out,
        };
        let opened = Opened {
            user: who.user,
            at: Instant::now(),
            package: package.clone(),
            placed: from.placed,
            file: Some(file.to_owned()).filter(|file| !file.is_empty()),
            files,
        };
        let mut all = self.all();
        all.insert(package.id, Arc::new(opened));
        make_room(&mut all, package.id);
        Ok(package)
    }

    fn opened(&self, who: Who, id: Uuid) -> Result<Arc<Opened>, Error> {
        let all = self.all();
        let opened = all.get(&id).filter(|opened| opened.user == who.user && opened.at.elapsed() < KEPT);
        opened.cloned().ok_or_else(|| {
            Error::NotFound(
                "The hub has closed this again, because it was open for a while. Please open it again".into(),
            )
        })
    }

    fn all(&self) -> MutexGuard<'_, HashMap<Uuid, Arc<Opened>>> {
        self.0.opened.lock()
    }
}

/// Forgets what nobody looks at any more, the oldest first, and never the newest.
fn make_room(all: &mut HashMap<Uuid, Arc<Opened>>, newest: Uuid) {
    all.retain(|_, opened| opened.at.elapsed() < KEPT);
    while all.len() > MOST_KEPT || all.values().map(|opened| opened.size()).sum::<usize>() > MOST_BYTES {
        let oldest = all.iter().filter(|(id, _)| **id != newest).min_by_key(|(_, opened)| opened.at).map(|(id, _)| *id);
        let Some(oldest) = oldest else { break };
        all.remove(&oldest);
    }
}

/// Leaves only what a command asks for by its name.
fn only(contents: &mut Contents, at: &Repository) -> Result<(), Error> {
    if at.skills.is_empty() {
        return Ok(());
    }
    let is_wanted = |name: &str| at.skills.iter().any(|wanted| wanted.eq_ignore_ascii_case(name));
    contents.skills.retain(|skill| is_wanted(&skill.name) || is_wanted(read::name_of(read::home(&skill.path))));
    if contents.skills.is_empty() {
        let name = at.skills.join("”, “");
        return Err(Error::NotFound(format!("There's no skill “{name}” in the repository “{}”", at.name)));
    }
    contents.instructions.clear();
    contents.servers.clear();
    contents.left_out.clear();
    let homes: Vec<&str> = contents.skills.iter().map(|skill| read::home(&skill.path)).collect();
    contents.files.retain(|path, _| homes.iter().any(|home| read::is_in(path, home)));
    Ok(())
}

//! What somebody picked, the way a page of a wiki takes it.

use hub_connectors::words;
use hub_protocol::skills::{InstructionsOffer, Package, SkillOffer};

use crate::{
    Error, Opened, Placed,
    read::{at, digest, home, name_of},
    unpack::Folder,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Picked {
    pub name: String,
    /// What it is for. That is how the assistant knows when to read it.
    pub about: String,
    pub text: String,
    /// It applies to everything, and not only when it fits.
    pub is_always: bool,
    /// What belongs to it, by the path next to its text.
    pub files: Folder,
    /// Nothing if somebody pasted it or chose a file.
    pub from: Option<Origin>,
}

/// Where something is from, to see later whether there is a newer one.
#[derive(Debug, PartialEq, Eq)]
pub struct Origin {
    /// Leads there again, and to nothing else that was next to it.
    pub link: String,
    pub version: Option<String>,
    pub license: Option<String>,
    /// Different as soon as anything in it is.
    pub digest: String,
}

/// Everything that is at these paths, in the order of the package.
pub fn picked(opened: &Opened, paths: &[String]) -> Result<Vec<Picked>, Error> {
    let Package { skills, instructions, .. } = &opened.package;
    let is_picked = |path: &String| paths.contains(path);
    let skills = skills.iter().filter(|one| is_picked(&one.path)).map(|one| skill(opened, one));
    let instructions = instructions.iter().filter(|one| is_picked(&one.path)).map(|one| written(opened, one));
    let picked: Vec<_> = skills.chain(instructions).collect();
    match picked.len() == paths.len() && !paths.is_empty() {
        true => Ok(picked),
        false => Err(Error::NotFound("Some of this isn't in there".into())),
    }
}

fn skill(opened: &Opened, skill: &SkillOffer) -> Picked {
    let home = home(&skill.path);
    let file = |path: &String| opened.files.get(&at(home, path)).map(|bytes| (path.clone(), bytes.clone()));
    let mut about = skill.about.trim().to_owned();
    if skill.is_only_on_request {
        about = format!("Only when somebody asks for it: {about}");
    }
    let mut text = skill.text.trim().to_owned();
    if let Some(needs) = &skill.needs {
        text = format!("{text}\n\nThis skill needs: {}", needs.trim());
    }
    Picked {
        name: words(&skill.name),
        about,
        text,
        is_always: false,
        files: skill.files.iter().filter_map(|one| file(&one.path)).collect(),
        from: link(opened, home, &skill.name).map(|link| Origin {
            link,
            version: skill.version.clone().or(opened.package.version.clone()),
            license: skill.license.clone(),
            digest: digest(&opened.files, home),
        }),
    }
}

fn written(opened: &Opened, one: &InstructionsOffer) -> Picked {
    let whole = Folder::from([(one.path.clone(), one.text.as_bytes().to_vec())]);
    Picked {
        name: one.name.clone(),
        about: one.when.clone().unwrap_or_default(),
        text: one.text.trim().to_owned(),
        is_always: one.when.is_none(),
        files: Folder::new(),
        from: link(opened, &one.path, name_of(&one.path)).map(|link| Origin {
            link,
            version: opened.package.version.clone(),
            license: None,
            digest: digest(&whole, &one.path),
        }),
    }
}

/// Leads to one of the things in a package.
fn link(opened: &Opened, path: &str, name: &str) -> Option<String> {
    if let Some(Placed { at: repository, branch, folder }) = &opened.placed {
        return Some(repository.link(branch.as_deref(), &at(folder, path)));
    }
    let link = opened.package.link.clone()?;
    // A website says itself which ones it has. The browser ignores the name, and so does the hub when it looks again.
    match opened.package.skills.len() + opened.package.instructions.len() {
        1 => Some(link),
        _ => Some(format!("{}#{name}", link.split('#').next().unwrap_or(&link))),
    }
}

//! What somebody picked, the way a page of a wiki takes it, and how it gets there.

use hub_connectors::words;
use hub_protocol::{
    skills::{AddedSkill, Adding, InstructionsOffer, Package, SkillOffer},
    wiki::{AppliesTo, WikiOrigin},
};
use hub_wiki::{Brought, PageFile, Person, Wiki, WikiError};

use crate::{
    Error, Opened, Placed, link,
    read::{at, digest, home, name_of},
    unpack::Folder,
};

/// Makes a page of it. If there is one already from the same place, it becomes the newer one.
pub async fn add(wiki: &Wiki, who: &Person, what: Brought) -> Result<AddedSkill, WikiError> {
    let known = match &what.origin {
        Some(origin) => {
            let all = wiki.brought().await?.into_iter();
            all.filter(|known| link::is_same(&known.origin.from, &origin.from)).collect()
        }
        None => Vec::new(),
    };
    // A link leads to one thing only. Many files have the same name, such as `SKILL.md`.
    let is_it = |name: &str, from: &str| from.contains("://") || name.to_lowercase() == what.name.to_lowercase();
    let Some(known) = known.into_iter().find(|known| is_it(&known.name, &known.origin.from)) else {
        let name = wiki.free_name(&what.name).await?;
        let page = wiki.bring(who, Brought { name: name.clone(), ..what }).await?;
        return Ok(AddedSkill { page, name, how: Adding::New });
    };
    let is_same = what.origin.as_ref().is_some_and(|origin| origin.digest == known.origin.digest);
    if !is_same {
        wiki.bring(who, Brought { page: Some(known.page), ..what }).await?;
    }
    let how = if is_same { Adding::Same } else { Adding::Updated };
    Ok(AddedSkill { page: known.page, name: known.name, how })
}

/// Everything that is at these paths, in the order of the package.
pub fn picked(opened: &Opened, paths: &[String]) -> Result<Vec<Brought>, Error> {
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

fn skill(opened: &Opened, skill: &SkillOffer) -> Brought {
    let home = home(&skill.path);
    let file = |path: &String| {
        let bytes = opened.files.get(&at(home, path))?.clone();
        Some(PageFile { path: path.clone(), bytes })
    };
    let mut about = skill.about.trim().to_owned();
    if skill.is_only_on_request {
        about = format!("Only when someone asks for it: {about}");
    }
    let mut text = skill.text.trim().to_owned();
    if let Some(needs) = &skill.needs {
        text = format!("{text}\n\nThis skill needs: {}", needs.trim());
    }
    Brought {
        page: None,
        name: words(&skill.name),
        about,
        text,
        applies_to: AppliesTo::WhenItFits,
        files: skill.files.iter().filter_map(|one| file(&one.path)).collect(),
        origin: from(opened, home, &skill.name).map(|from| WikiOrigin {
            from,
            version: skill.version.clone().or(opened.package.version.clone()).unwrap_or_default(),
            digest: digest(&opened.files, home),
            license: skill.license.clone(),
        }),
    }
}

fn written(opened: &Opened, one: &InstructionsOffer) -> Brought {
    let whole = Folder::from([(one.path.clone(), one.text.as_bytes().to_vec())]);
    Brought {
        page: None,
        name: one.name.clone(),
        about: one.when.clone().unwrap_or_default(),
        text: one.text.trim().to_owned(),
        applies_to: if one.when.is_none() { AppliesTo::Everything } else { AppliesTo::WhenItFits },
        files: Vec::new(),
        origin: from(opened, &one.path, name_of(&one.path)).map(|from| WikiOrigin {
            from,
            version: opened.package.version.clone().unwrap_or_default(),
            digest: digest(&whole, &one.path),
            license: None,
        }),
    }
}

/// Leads to one of the things in a package, or is the name of the file that somebody has chosen. Nothing for a text that
/// they have pasted.
fn from(opened: &Opened, path: &str, name: &str) -> Option<String> {
    if let Some(Placed { at: repository, branch, folder }) = &opened.placed {
        return Some(repository.link(branch.as_deref(), &at(folder, path)));
    }
    let Some(link) = opened.package.link.clone() else { return opened.file.clone() };
    // A website says itself which ones it has. The browser ignores the name, and so does the hub when it looks again.
    match opened.package.skills.len() + opened.package.instructions.len() {
        1 => Some(link),
        _ => Some(format!("{}#{name}", link.split('#').next().unwrap_or(&link))),
    }
}

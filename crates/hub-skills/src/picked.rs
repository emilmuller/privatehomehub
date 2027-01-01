//! What somebody picked, the way a page of a wiki takes it, and how it gets there.

use hub_connectors::words;
use hub_protocol::{
    skills::{AddedSkill, Adding, InstructionsOffer, Package, SkillOffer},
    wiki::{AppliesTo, WikiOrigin},
};
use hub_wiki::{Brought, Known, PageFile, Person, Wiki, WikiError};
use serde_json::Map;

use crate::{
    Error, Opened, Placed, link,
    read::{at, digest, home, name_of},
    unpack::Folder,
};

/// Makes a page of it. If there is one already from the same place, it becomes the newer one.
pub async fn add(wiki: &Wiki, who: &Person, what: Brought) -> Result<AddedSkill, WikiError> {
    let all = if what.origin.is_some() { wiki.brought().await? } else { Vec::new() };
    let is_it = |known: &Known| {
        let is_named_the_same = known.name.to_lowercase() == what.name.to_lowercase();
        what.origin.as_ref().is_some_and(|origin| match origin.from.as_str() {
            "" => is_named_the_same && known.origin.digest == origin.digest,
            // A link leads to one thing only. Many files have the same name, such as `SKILL.md`.
            from => link::is_same(&known.origin.from, from) && (from.contains("://") || is_named_the_same),
        })
    };
    let Some(known) = all.into_iter().find(is_it) else {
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
    let origin = WikiOrigin {
        // A text that they have pasted is from nowhere, and what stands at its top belongs to it all the same.
        from: from(opened, home, &skill.name).unwrap_or_default(),
        version: skill.version.clone().or(opened.package.version.clone()).unwrap_or_default(),
        digest: digest(&opened.files, home),
        license: skill.license.clone(),
        head: skill.head.clone(),
    };
    Brought {
        page: None,
        name: words(&skill.name),
        about: skill.about.trim().to_owned(),
        text: skill.text.trim().to_owned(),
        applies_to: if skill.is_only_on_request { AppliesTo::WhenAsked } else { AppliesTo::WhenItFits },
        files: skill.files.iter().filter_map(|one| file(&one.path)).collect(),
        origin: Some(origin),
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
            head: Map::new(),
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

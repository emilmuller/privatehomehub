//! What has come to the test home since the first families moved in. A home that exists already gets it once, at its
//! next start, so that nobody has to start over to see it.

use std::{fs, net::SocketAddr, path::Path};

use hub_pretend_mail::PretendMail;

use crate::{
    attachments, children, connectors, contacts, details,
    family::{Family, sign_in},
    files, groups, house, keepsakes, mail, places, posts, pretend_ai, to_do, wiki,
};

// These say that a home has it, also when somebody has removed it since.
const HOUSE: &str = "has-a-house";
const POSTS: &str = "has-posts";
const STORY: &str = "has-a-story";
const MAIL: &str = "has-mail";
const PLACES: &str = "has-places";
const KEEPSAKES: &str = "has-keepsakes";
const WIKI: &str = "has-a-wiki";
const CHANGES: &str = "has-changes";
const ONE_SHOPPING_LIST: &str = "has-one-shopping-list";
const CONTACTS: &str = "has-contacts";
const DETAILS: &str = "has-details";
const GROUP: &str = "has-a-group";
const CONNECTORS: &str = "has-connectors";
const ATTACHMENTS: &str = "has-attachments";
/// Only next to a simulated smart home.
const AUTOMATIONS: &str = "has-automations";
/// Emma's requests, together with the friends.
const REQUESTS: &str = "has-requests";
/// Only the friends lack one. The family gets it before everything else.
const ASSISTANT: &str = "has-an-assistant";

/// For a new family, which gets all of it while it moves in.
pub fn has_everything(data: &Path) -> anyhow::Result<()> {
    [
        HOUSE,
        POSTS,
        STORY,
        MAIL,
        PLACES,
        KEEPSAKES,
        WIKI,
        CHANGES,
        ONE_SHOPPING_LIST,
        CONTACTS,
        DETAILS,
        GROUP,
        ASSISTANT,
        CONNECTORS,
        ATTACHMENTS,
        REQUESTS,
    ]
    .into_iter()
    .try_for_each(|name| Ok(fs::write(data.join(name), "")?))
}

/// Whether a home lacks it. From now on it counts as there, because half of it twice would be worse than half of it.
fn lacks(data: &Path, name: &str) -> anyhow::Result<bool> {
    let mark = data.join(name);
    let lacks = !mark.exists();
    if lacks {
        fs::write(mark, "")?;
    }
    Ok(lacks)
}

/// Once the simulated smart home runs next to a home, it does something automatically.
pub async fn automate(hub: SocketAddr, data: &Path) -> anyhow::Result<()> {
    if std::env::var_os("HOMEHUB_HAS_SMART_HOME").is_none() || data.join(AUTOMATIONS).exists() {
        return Ok(());
    }
    let family = Family::come_home(hub).await?;
    if house::has_smart_home(&family.bob).await && lacks(data, AUTOMATIONS)? {
        house::arrange(&family.bob).await?;
        house::automate(&family).await?;
        house::add_lamps(&family.bob).await?;
    }
    Ok(family.leave().await?)
}

pub async fn bring(hub: SocketAddr, data: &Path, post: &PretendMail) -> anyhow::Result<()> {
    let (house, posts, story) = (lacks(data, HOUSE)?, lacks(data, POSTS)?, lacks(data, STORY)?);
    let places = lacks(data, PLACES)?;
    let (mail, keepsakes) = (!data.join(MAIL).exists(), lacks(data, KEEPSAKES)?);
    let (wiki, changes) = (!data.join(WIKI).exists(), !data.join(CHANGES).exists());
    let (shopping, contacts) = (lacks(data, ONE_SHOPPING_LIST)?, lacks(data, CONTACTS)?);
    let (details, group) = (lacks(data, DETAILS)?, lacks(data, GROUP)?);
    let (connectors, attachments) = (lacks(data, CONNECTORS)?, lacks(data, ATTACHMENTS)?);
    let is_new = [
        house,
        posts,
        story,
        places,
        mail,
        keepsakes,
        wiki,
        changes,
        shopping,
        contacts,
        details,
        group,
        connectors,
        attachments,
    ];
    if is_new.contains(&true) {
        let family = Family::come_home(hub).await?;
        if house {
            house::build(&family.bob).await?;
        }
        if posts {
            posts::write_all(&family).await?;
        }
        if story {
            files::tell_story(&family.bob, data).await?;
        }
        if places {
            // One of them is her secret.
            places::save(&family.alice).await?;
        }
        if shopping {
            to_do::move_shopping(&family.bob).await?;
        }
        if contacts {
            contacts::save(&family).await?;
        }
        if details {
            let parents = details::save(&family).await?;
            to_do::for_a_surprise(&family.bob, parents).await?;
        }
        if connectors {
            connectors::connect(&family.bob).await?;
        }
        if attachments {
            attachments::add(&family).await?;
        }
        if group {
            groups::plan_a_party(&family, data).await?;
        }
        // A real one would sort all of it, which costs money that nobody has agreed to. Mail and the wiki come when the
        // pretend one is back, or with a new family.
        let is_free = pretend_ai::is_used(&family.bob).await?;
        if is_free && mail && lacks(data, MAIL)? {
            mail::fill(&family, post, &data.join("samples")).await?;
        }
        if keepsakes {
            keepsakes::keep(&family, &data.join("papers")).await?;
        }
        if is_free && wiki && lacks(data, WIKI)? {
            wiki::fill(&family).await?;
        }
        // What it adds to the app.
        if is_free && changes && lacks(data, CHANGES)? {
            pretend_ai::change_the_app(&family.bob).await?;
        }
        family.leave().await?;
    }
    Ok(())
}

/// The same for the friends next door, who have posts together with the family.
pub async fn bring_friends(friends: SocketAddr, family: SocketAddr, data: &Path) -> anyhow::Result<()> {
    if lacks(data, POSTS)? {
        let (bob, kari, nils) =
            (sign_in(family, "bob").await?, sign_in(friends, "kari").await?, sign_in(friends, "nils").await?);
        posts::between_friends(&bob, &kari, &nils).await?;
        for session in [bob, kari, nils] {
            session.sign_out().await?;
        }
    }
    if lacks(data, REQUESTS)? {
        let (bob, emma, rose, nils) = (
            sign_in(family, "bob").await?,
            sign_in(family, "emma").await?,
            sign_in(family, "rose").await?,
            sign_in(friends, "nils").await?,
        );
        children::ask(&emma, &bob, &rose, &nils, data.parent().unwrap_or(data)).await?;
        for session in [bob, emma, rose, nils] {
            session.sign_out().await?;
        }
    }
    if lacks(data, ASSISTANT)? {
        let kari = sign_in(friends, "kari").await?;
        pretend_ai::connect(&kari, family).await?;
        kari.sign_out().await?;
    }
    Ok(())
}

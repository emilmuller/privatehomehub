//! What has come to the test home since the first families moved in. A home that exists already gets it once, at its
//! next start, so that nobody has to start over to see it.

use std::{fs, net::SocketAddr, path::Path};

use crate::{
    family::{Family, sign_in},
    files, house, posts,
};

// These say that a home has it, also when somebody has removed it since.
const HOUSE: &str = "has-a-house";
const POSTS: &str = "has-posts";
const STORY: &str = "has-a-story";

/// For a new family, which gets all of it while it moves in.
pub fn has_everything(data: &Path) -> anyhow::Result<()> {
    [HOUSE, POSTS, STORY].into_iter().try_for_each(|name| Ok(fs::write(data.join(name), "")?))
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

pub async fn bring(hub: SocketAddr, data: &Path) -> anyhow::Result<()> {
    let (house, posts, story) = (lacks(data, HOUSE)?, lacks(data, POSTS)?, lacks(data, STORY)?);
    if house || posts || story {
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
    Ok(())
}

//! What pages need from the assistant of whoever looks: what it can do for them, see [`Uses`], and what it keeps about the
//! page for this person alone.
//!
//! - What they allow for good: that an element may save what a page or an answer hands it, where more people can see it.
//!   The assistant keeps these permissions with all others that people gave it, so they stand in the settings and can be
//!   taken back there. Neither the assistant nor a program can give one, because their databases have nothing to do with
//!   that. Each is only for one version of the element in one version of the page.
//! - What programs on their devices want to find again, such as the high score of a game.

use std::collections::HashMap;

use futures::future::BoxFuture;
use hub_protocol::{
    Audience,
    screens::{Agreed, Keep, Look, OnDevice},
};
use uuid::Uuid;

use crate::{Asking, ScreenError, Uses, check::each_on_device};

const BEGINS: &str = "share:";

/// The page that somebody uses.
pub struct OnThePage {
    /// Tells this version from every other one: its id, or its whole code. What they allow is not for what it does later.
    pub version: String,
    pub name: String,
    /// Who has it.
    pub audience: Audience,
    /// What they have said yes to.
    pub agreed: Option<Agreed>,
    /// They try it out before it is there, so nothing happens for real.
    pub is_preview: bool,
}

/// The assistant of somebody, as far as pages go.
pub trait Personal: Send + Sync {
    /// The keys of everything that this account allows for good and that begins like this.
    fn beginning_with<'a>(
        &'a self,
        user: Uuid,
        person: Uuid,
        start: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Vec<String>>>;

    fn allow(&self, user: Uuid, person: Uuid, key: String) -> BoxFuture<'_, anyhow::Result<()>>;

    /// What the programs of a page or an answer want to find again, by the names of the programs.
    fn kept<'a>(&'a self, user: Uuid, person: Uuid, on: &'a str) -> BoxFuture<'a, anyhow::Result<Programs>>;

    fn keep(&self, user: Uuid, person: Uuid, on: String, keep: Keep) -> BoxFuture<'_, anyhow::Result<()>>;

    /// What a page can do with the app for whoever looks. Nobody does while the hub reads it as text.
    fn uses(&self, asking: Option<Asking>, page: OnThePage) -> Box<dyn Uses>;
}

/// What each program wants to find again, by its name.
pub type Programs = HashMap<String, String>;

/// More than this is nothing that a program has to remember. What people make belongs in the database.
const MOST_KEPT: usize = 256 * 1024;

pub fn is_short_enough(keep: &Keep) -> Result<(), ScreenError> {
    if keep.value.len() + keep.program.len() <= MOST_KEPT {
        return Ok(());
    }
    Err(ScreenError::Refused("This is too much to remember".into()))
}

/// Whether something in it runs on the device, and may want to find something again.
pub fn has_programs(look: &mut Look) -> bool {
    each_on_device(&mut look.parts, &mut |_| Err(())).is_err()
}

/// All programs in it that run on the device.
pub fn programs(look: &Look) -> Vec<OnDevice> {
    let (mut all, mut parts) = (vec![], look.parts.clone());
    let _ = each_on_device(&mut parts, &mut |program| {
        all.push(program.clone());
        Ok::<_, ()>(())
    });
    all
}

/// Gives every program what it wanted to find again.
pub fn hand_back(look: &mut Look, mut kept: Programs) {
    let _ = each_on_device(&mut look.parts, &mut |program| {
        program.kept = kept.remove(&program.id).unwrap_or_default();
        Ok::<_, ()>(())
    });
}

/// What the permission for this version of an element is kept as. `on` is the version of the page, or the answer, and
/// `words` are for the settings.
pub fn key(on: &str, element: Uuid, words: &str) -> String {
    format!("{}{element}:{words}", start(on))
}

/// How the keys of all permissions for a page or an answer begin.
pub fn start(on: &str) -> String {
    format!("{BEGINS}{}:", on.replace(':', "-"))
}

/// The versions of elements in these keys.
pub fn elements(keys: &[String]) -> Vec<Uuid> {
    keys.iter().filter_map(|key| key.strip_prefix(BEGINS)?.split(':').nth(1)?.parse().ok()).collect()
}

/// What the settings say about such a permission.
pub fn words(key: &str) -> Option<&str> {
    key.strip_prefix(BEGINS)?.splitn(3, ':').nth(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_says_what_it_is_for() {
        let element = Uuid::now_v7();
        let kept = key("functions.show:0", element, "Share: all of it");
        assert!(kept.starts_with(&start("functions.show:0")) && !kept.starts_with(&start("functions.show")));
        assert_eq!((elements(std::slice::from_ref(&kept)), words(&kept)), (vec![element], Some("Share: all of it")));
        assert_eq!((elements(&["web:a".into()]), words("web:a")), (vec![], None));
    }
}

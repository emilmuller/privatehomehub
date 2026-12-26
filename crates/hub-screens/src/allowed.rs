//! What somebody allows for good: that an element may save what a page or an answer hands it, where more people can see it.
//!
//! The assistant keeps these permissions with all others that people gave it, so they stand in the settings and can be
//! taken back there. Neither the assistant nor a program can give one, because their databases have nothing to do with
//! that. Each is only for one version of the element in one version of the page.

use futures::future::BoxFuture;
use uuid::Uuid;

const BEGINS: &str = "share:";

/// Where permissions are kept.
pub trait Permissions: Send + Sync {
    /// The keys of everything that this account allows for good and that begins like this.
    fn beginning_with<'a>(
        &'a self,
        user: Uuid,
        person: Uuid,
        start: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Vec<String>>>;

    fn allow(&self, user: Uuid, person: Uuid, key: String) -> BoxFuture<'_, anyhow::Result<()>>;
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

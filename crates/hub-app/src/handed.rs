//! What other programs hand to the app: links such as `mailto:`, and files such as `.ics` that somebody opens. A section
//! says what of it is for it, see [`Section::handles`](crate::Section::handles). The app tells the system about all of
//! that, so people can choose it as the program for such things.

use std::path::{self, PathBuf};

use gpui_kit::{App, Global};
use hub_ui::Icon;

/// Something that somebody opened in another program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handed {
    Link(String),
    File(PathBuf),
}

/// A kind of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HandedKind {
    /// What such a link begins with, without the colon.
    Link(&'static str),
    /// What the name of such a file ends with, without the dot, and what kind of file that is.
    File(&'static str, &'static str),
}

/// What a section can open. Links and files can come from anywhere, so nothing is sent, added or changed before somebody
/// has seen it and said so.
#[derive(Clone, Copy)]
pub struct Handles {
    pub kinds: &'static [HandedKind],
    pub icon: Icon,
    /// What people call them, such as "Email links".
    pub name: &'static str,
    /// What happens with them here.
    pub about: &'static str,
    pub open: fn(Handed, &mut App),
    /// Whether it can do so now. Without a mailbox, for example, nobody can write an email here.
    pub is_ready: fn(&mut App) -> bool,
}

/// Asks the sections which of them opens something. The app knows all sections and sets this.
pub struct Openers(pub fn(&Handed) -> Option<&'static Handles>);

impl Global for Openers {}

/// Opens a link that somebody clicked in the app. What a section handles stays in the app, such as a new email to an
/// address in a message. The rest is for the browser, or for the program that they chose for it.
pub fn open_address(address: &str, cx: &mut App) {
    let handed = Handed::Link(address.to_owned());
    let own = cx.try_global::<Openers>().and_then(|openers| (openers.0)(&handed));
    match own.filter(|handles| (handles.is_ready)(cx)) {
        Some(handles) => (handles.open)(handed, cx),
        None => cx.open_url(address),
    }
}

impl Handed {
    /// What another program has said, which is a link or a path.
    pub fn from_words(words: &str) -> Option<Self> {
        let words = words.trim();
        // `C:` is a drive.
        let scheme = words.split_once(':').map(|(scheme, _)| scheme).filter(|scheme| scheme.len() > 1);
        let is_link =
            scheme.is_some_and(|scheme| scheme.bytes().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c)));
        match words {
            "" => None,
            _ if is_link => Some(Self::Link(words.to_owned())),
            _ => Some(Self::File(path::absolute(words).ok()?)),
        }
    }

    pub fn is(&self, kind: HandedKind) -> bool {
        match (self, kind) {
            (Self::Link(link), HandedKind::Link(scheme)) => {
                link.split_once(':').is_some_and(|(this, _)| this.eq_ignore_ascii_case(scheme))
            }
            (Self::File(file), HandedKind::File(ending, _)) => {
                file.extension().is_some_and(|this| this.eq_ignore_ascii_case(ending))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_links_from_files() {
        let is = |words: &str, kind| Handed::from_words(words).is_some_and(|handed| handed.is(kind));
        assert!(is("mailto:kari@example.com?subject=Hello", HandedKind::Link("mailto")));
        assert!(is("WEBCAL://school.example/a.ics", HandedKind::Link("webcal")));
        assert!(!is("mailto:kari@example.com", HandedKind::Link("webcal")));
        assert!(is(r"C:\Users\kari\Match.ICS", HandedKind::File("ics", "")));
        assert!(is("Match 12:30.ics", HandedKind::File("ics", "")));
        assert_eq!(Handed::from_words("  "), None);
    }
}

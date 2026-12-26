//! Sending changes to the hub, and taking them back.

use hub_client::{
    Error, Session,
    protocol::wiki::{SaveWikiPage, WikiPage},
};
use uuid::Uuid;

/// A change of a page that changes nothing yet.
pub fn unchanged(page: &WikiPage) -> SaveWikiPage {
    SaveWikiPage {
        of: page.card.of,
        id: Some(page.card.id),
        folder: page.card.folder.clone(),
        name: page.card.name.clone(),
        about: page.card.about.clone(),
        always: page.card.always,
        applies_to: page.card.applies_to.clone(),
        private: false,
        text: page.text.clone(),
        version: page.version,
        shown: page.lines.iter().map(|line| line.number).collect(),
        sources: page.sources.iter().map(|source| source.id).collect(),
    }
}

/// The number of the footnote for this source. If the page does not have it yet, it does from now on.
pub fn note(sources: &mut Vec<Uuid>, source: Uuid) -> u32 {
    let known = sources.iter().position(|known| *known == source);
    let at = known.unwrap_or_else(|| {
        sources.push(source);
        sources.len() - 1
    });
    at as u32 + 1
}

/// Makes the page what it was `before`. What others have changed since then stays.
pub async fn undo(session: Session, before: SaveWikiPage, after: SaveWikiPage) -> Result<(), Error> {
    let Some(id) = after.id else { return Ok(()) };
    if session.wiki_page(after.of, id).await?.version == after.version {
        return session.go_back_in_wiki(after.of, id, before.version).await.map(drop);
    }
    // For whoever had the page in front of them as it was after the change, the earlier text is a change of its own.
    let back = SaveWikiPage { version: after.version, shown: after.shown, ..before };
    session.save_wiki_page(&back).await.map(drop)
}

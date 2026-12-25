//! Sending changes to the hub, and taking them back.

use hub_client::{
    Error, Session,
    protocol::wiki::{SaveWikiPage, WikiPage},
};

/// A change of a page that changes nothing yet.
pub fn unchanged(page: &WikiPage) -> SaveWikiPage {
    SaveWikiPage {
        of: page.card.of,
        id: Some(page.card.id),
        folder: page.card.folder.clone(),
        name: page.card.name.clone(),
        about: page.card.about.clone(),
        always: page.card.always,
        private: false,
        text: page.text.clone(),
        version: page.version,
        shown: page.lines.iter().map(|line| line.number).collect(),
        sources: page.sources.iter().map(|source| source.id).collect(),
    }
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

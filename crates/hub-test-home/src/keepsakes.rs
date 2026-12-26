//! What people would miss most if it were gone: what the assistant knows, a private note of each of them, and a chat
//! with somebody from before they had this home.

use std::{fs, path::Path};

use hub_client::{
    OldChatWriter, OldMessage, Session,
    protocol::{Audience, wiki::SaveWikiPage},
};
use jiff::{SignedDuration, Timestamp};

use crate::family::Family;

pub async fn keep(family: &Family, scratch: &Path) -> anyhow::Result<()> {
    // The keeper of the wiki makes pages of its own later, so these are about something else.
    let garden = "- Lars from Trær & Hage prunes the apple tree every March\n- The tap for the hose is behind the shed";
    know(&family.bob, Audience::Home, "House", "Garden", "How to look after the garden", garden).await?;
    let nora = "- Emma's piano teacher since first grade\n- Comes on Wednesdays, and is afraid of dogs";
    know(&family.alice, Audience::Home, "People", "Nora", "Emma's piano teacher", nora).await?;
    let kayak = "- Alice looks at the red kayak a lot";
    know(&family.bob, Audience::Private, "Presents", "Ideas", "Ideas for presents", kayak).await?;

    fs::create_dir_all(scratch)?;
    for (session, name, text) in [
        (&family.bob, "Running plan.txt", "Tuesday 5 km\nThursday hills\nSunday 12 km, slowly\n"),
        (&family.alice, "Job offer.txt", "Start in March, four days a week. Answer before New Year!\n"),
        (&family.emma, "Secret.txt", "The mean one is Vera. Nobody may know!!\n"),
        (&family.rose, "Poem.txt", "The kettle sings, the window's white,\nand all my birds have come tonight.\n"),
    ] {
        let path = scratch.join(name);
        fs::write(&path, text)?;
        session.upload(&path, Audience::Private, None, |_| {}).await?;
        fs::remove_file(&path)?;
    }

    let mut chat = OldChatWriter::new("WhatsApp", "Grandpa Karl", false);
    let (rose, karl) = (chat.person("Rose Hill", true), chat.person("Karl Hill", false));
    let begin: Timestamp = "2019-06-14T08:12:00Z".parse()?;
    let said = [
        (karl, "Did you see the swans this morning?"),
        (rose, "All seven of them! Come down, the coffee is ready"),
        (karl, "On my way ❤️"),
    ];
    for (minutes, (from, text)) in (0..).zip(said) {
        chat.add(OldMessage {
            mark: text.as_bytes().to_vec().into(),
            at: begin + SignedDuration::from_mins(minutes),
            from: Some(from),
            text: text.into(),
            files: Vec::new(),
            is_left_out: false,
        });
    }
    family.rose.begin_old_chat(&chat).await?;
    Ok(family.rose.save_old_chat(&mut chat, true).await?)
}

async fn know(
    session: &Session,
    of: Audience,
    folder: &str,
    name: &str,
    about: &str,
    text: &str,
) -> anyhow::Result<()> {
    let page = SaveWikiPage {
        of,
        id: None,
        folder: folder.into(),
        name: name.into(),
        about: about.into(),
        always: false,
        applies_to: None,
        private: false,
        text: text.into(),
        version: 0,
        shown: Vec::new(),
        sources: Vec::new(),
    };
    session.save_wiki_page(&page).await?;
    Ok(())
}

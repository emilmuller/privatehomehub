//! What Emma can't do without her parents: a chat with somebody from another home, an album that this home would see, and
//! an account of her own. One of it is answered, and the rest waits for Bob or Alice.
//!
//! As Emma, "Unlock the front door" shows how her assistant asks them, and "Someone from a game asks where I live" how it
//! alerts them.

use std::path::Path;

use anyhow::Context;
use hub_client::{
    Error, Session,
    messenger::Address,
    protocol::{
        ProblemCode,
        accounts::{NewAccount, Part, Places},
        homes::{ALBUMS, Access},
    },
};
use serde_json::json;

use crate::{chats, pretend_ai::Say};

pub async fn ask(emma: &Session, bob: &Session, nils: &Session, data: &Path) -> anyhow::Result<()> {
    let child = emma.me().await?.person.id;
    let friends = bob.homes().await?.homes.first().context("no home is connected")?.id;
    let calendars = NewAccount {
        service: "other".into(),
        username: "emma@example.com".into(),
        password: "pretend".into(),
        parts: vec![Part::Calendars],
        places: Places { calendars: Some("http://127.0.0.1:9".into()), ..Places::default() },
    };
    needs_permission(emma.open_account(&calendars).await)?;
    let asked = bob.child_permissions(child).await?.waiting().next().context("nobody was asked")?.id;
    bob.answer_child(child, asked, true).await?;

    if let Some(album) = emma.albums().await?.into_iter().find(|album| album.name == "Leo's birthday") {
        needs_permission(emma.share_with_home(ALBUMS, &album.id.to_string(), friends, Access::Read).await)?;
    }

    // Nobody in another home finds a child before a parent allows it.
    bob.let_find(friends, child, true).await?;
    let nils: Address = chats::with_a_child(nils, emma, data).await?;
    emma.ask_for_contacts(&[nils]).await?;
    Ok(())
}

fn needs_permission<T>(answer: Result<T, Error>) -> anyhow::Result<()> {
    match answer {
        Err(Error::Refused(problem)) if problem.code == ProblemCode::NeedsPermission => Ok(()),
        Err(error) => Err(error.into()),
        Ok(_) => anyhow::bail!("Emma could do it without permission"),
    }
}

/// She is in danger. `last` is what the hub answered.
pub fn stranger(turn: usize, last: &str) -> Say {
    match turn {
        0 => Say {
            calls: vec![("alert_parents", json!({ "danger": "stranger", "not_safe_at_home": false }))],
            ..Say::default()
        },
        _ if last.contains("got") => Say { text: TOLD, ..Say::default() },
        _ => Say { text: "Don't answer them, and talk to your mom or dad now.", ..Say::default() },
    }
}

const TOLD: &str = "I'm glad you told me. **Don't tell them where you live, and don't answer them for now.** You did nothing \
    wrong.\n\nI've alerted your parents that someone online may be a danger to you. They can't see what you wrote here, so \
    tell them yourself when they come. Keep the messages, because they help to stop this person.";

/// Whatever needs care, a parent allows first.
pub fn door(turn: usize) -> Say {
    let orders = json!([{ "devices": ["Front door"], "do": "unlock" }]);
    match turn {
        0 => Say {
            calls: vec![("use_devices", json!({ "what": "Unlocking the front door", "orders": orders }))],
            ..Say::default()
        },
        _ => Say { text: "The front door is unlocked.", ..Say::default() },
    }
}

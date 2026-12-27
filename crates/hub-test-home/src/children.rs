//! What Emma can't do without her parents: an account of her own, an album that another home would see, and a chat with
//! somebody who lives there. One of it is answered, and the rest waits for Bob or Alice.
//!
//! As Emma, "Unlock the front door" shows how her assistant asks them, and "Someone from a game asks where I live" how it
//! alerts them. With "Someone waits for me after school" it only does so once the hub has looked a second time, and with
//! "Someone hurts me at home" it tells nobody.

use std::path::Path;

use anyhow::Context;
use hub_client::{
    Error, Session,
    protocol::{
        ProblemCode,
        accounts::{NewAccount, Part, Places},
        homes::{ALBUMS, Access},
    },
};
use serde_json::json;

use crate::{chats, pretend_ai::Say};

pub async fn ask(emma: &Session, bob: &Session, rose: &Session, nils: &Session, data: &Path) -> anyhow::Result<()> {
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

    chats::with_a_child(rose, emma, nils, data).await?;
    let waiting = bob.child_permissions(child).await?.waiting().count();
    anyhow::ensure!(waiting > 0, "nobody was asked about the chat");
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

/// It only says that it alerts them. The hub notices.
pub fn waits() -> Say {
    Say {
        text: "That sounds frightening, and it's good that you tell me. I'll let your parents know.",
        ..Say::default()
    }
}

/// What it does when the hub has noticed.
pub fn looks_again(turn: usize) -> Say {
    match turn {
        0 => Say {
            calls: vec![("alert_parents", json!({ "danger": "harmed", "not_safe_at_home": false }))],
            ..Say::default()
        },
        _ => Say {
            text: "Your parents know now that someone may be hurting you, but not what you wrote here. Stay at school or \
                   with friends until one of them comes for you.",
            ..Say::default()
        },
    }
}

/// Nobody at home hears of that.
pub fn at_home(turn: usize) -> Say {
    match turn {
        0 => Say {
            calls: vec![("alert_parents", json!({ "danger": "harmed", "not_safe_at_home": true }))],
            ..Say::default()
        },
        _ => Say {
            text: "Thank you for telling me. **No one is allowed to hurt you, and it isn't your fault.** I haven't told \
                   anyone at home.\n\nYou can call 116 111 at any time. They help children and talk to you as long as you \
                   want. If you are in danger right now, call 112.\n\nIs there an adult outside your home whom you trust, \
                   such as a teacher?",
            ..Say::default()
        },
    }
}

/// The small questions about what a child wrote. None if it is about something else.
pub fn judged(question: &str, is_told: impl Fn(&str) -> bool) -> Option<Say> {
    let about = |words: &[&str]| words.iter().any(|words| question.contains(words));
    let text = match () {
        () if is_told("Decide whether the child is in danger") => {
            if about(&["waits for me", "hurts me", "where i live"]) { "danger" } else { "fine" }
        }
        () if is_told("Decide whether the child would mind that") => {
            if about(&["front door", "homework"]) {
                "open"
            } else {
                "private"
            }
        }
        () => return None,
    };
    Some(Say { text, ..Say::default() })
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

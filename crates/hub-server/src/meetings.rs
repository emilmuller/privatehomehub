//! Brings the meetings that people plan in their calendars to the chats in which they are, so that the links for guests
//! work at the right time. It looks at what is there and not at who changed what, so it also notices when something was
//! undone, imported or changed by the AI.

use std::{collections::HashMap, time::Duration};

use hub_calendar::Calendars;
use hub_home::Circles;
use hub_live::{Changed, Live};
use hub_messages::Messages;
use hub_protocol::meet::MeetingTime;
use hub_vault::Vault;
use uuid::Uuid;

/// Meetings that repeat go on for longer than the hub looks ahead.
const AGAIN: Duration = Duration::from_secs(24 * 60 * 60);
const TOPIC: &str = "events";

pub async fn follow(calendars: Calendars, messages: Messages, vault: Vault, circles: Circles, live: Live) {
    let mut news = live.listen_for_all();
    let mut known: HashMap<Option<Uuid>, Vec<(Uuid, Vec<MeetingTime>)>> = HashMap::new();
    loop {
        if let Err(error) = look(&calendars, &messages, (&vault, &circles), &mut known).await {
            tracing::warn!("The links to meetings do not follow the calendar: {error:#}");
        }
        let changed = async {
            loop {
                match news.next().await? {
                    Changed::Topics(topics) if !topics.iter().any(|topic| topic.as_ref() == TOPIC) => {}
                    changed => return Some(changed),
                }
            }
        };
        match tokio::time::timeout(AGAIN, changed).await {
            Ok(None) => return,
            Ok(Some(_)) => {}
            Err(_) => known.clear(),
        }
    }
}

async fn look(
    calendars: &Calendars,
    messages: &Messages,
    (vault, circles): (&Vault, &Circles),
    known: &mut HashMap<Option<Uuid>, Vec<(Uuid, Vec<MeetingTime>)>>,
) -> anyhow::Result<()> {
    let people = vault.owners().await?.into_iter().map(|(user, _)| Some(user));
    let circles = circles.all().into_iter().map(|circle| Some(circle.id));
    for whose in [None].into_iter().chain(people).chain(circles) {
        let Some(meetings) = calendars.meetings(whose).await? else { continue };
        if known.get(&whose) != Some(&meetings) {
            messages.plan_meetings(whose, &meetings).await?;
            known.insert(whose, meetings);
        }
    }
    Ok(())
}

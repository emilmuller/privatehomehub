//! What there is for Home: the notes on the wall. Whoever comes by reads them there, as they would on the fridge, which is
//! what people write them for. Posts are not on Home, because those are for the family and not for guests.

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::{
    Post,
    front::{HomeKind, HomeSize},
    notices::{Thing, ThingKind},
};
use hub_talk::Me;
use jiff::SignedDuration;

use crate::{Posts, title};

use HomeSize::{Large, Medium, Small};

/// For so long, somebody at home may not have seen a note.
const NEW: SignedDuration = SignedDuration::from_hours(3);
/// So many are told.
const TOLD: usize = 6;

impl Offers for Posts {
    fn name(&self) -> &'static str {
        "wall"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async {
            let me = Me { user: asked.user, person: asked.person, is_owner: false };
            let wall = self.wall(&me).await.map_err(|error| error.to_string())?;
            Ok(vec![offer(asked, &wall.notes)])
        })
    }
}

fn offer(asked: &Asked, notes: &[Post]) -> Offer {
    let offer = Offer::new(HomeKind::Wall, "Wall", &[Medium, Small, Large]);
    let Some(newest) = notes.first() else {
        return offer.facts("No notes").worth(Worth::Little, "There are no notes on the wall");
    };
    let facts: Vec<String> = notes.iter().take(TOLD).map(|note| says(asked, note)).collect();
    let by = newest.author.first_name();
    // What somebody wrote themselves is not new to them, but the others in the room read it too.
    let (worth, why) = match asked.now.duration_since(newest.at) {
        age if age < NEW => (Worth::Useful, format!("{by} added a note at {}", asked.clock(newest.at))),
        _ if notes.len() == 1 => (Worth::Usual, "There is a note on the wall".into()),
        _ => (Worth::Usual, format!("There are {} notes on the wall", notes.len())),
    };
    offer.facts(facts.join("; ")).worth(worth, why).tells([Thing::new(ThingKind::Post, newest.id)])
}

fn says(asked: &Asked, note: &Post) -> String {
    let until = note.note.as_ref().and_then(|note| note.until);
    let until = until.map(|until| format!(" (until {})", asked.end(until, asked.today()))).unwrap_or_default();
    format!("{}: {}{until}", note.author.first_name(), title(&note.text))
}

#[cfg(test)]
mod tests {
    use hub_protocol::{Audience, Note, NoteEnd, Talk, Who};
    use jiff::{Timestamp, tz::TimeZone};
    use uuid::Uuid;

    use super::*;

    fn note(text: &str, at: &str, until: Option<&str>) -> Post {
        Post {
            id: Uuid::nil(),
            author: Who { id: Uuid::nil(), name: "Kari Nordmann".into(), home: None },
            text: text.into(),
            photos: vec![],
            at: at.parse().unwrap(),
            edited: false,
            audience: Audience::Home,
            homes: vec![],
            is_mine: false,
            is_new: false,
            talk: Talk::default(),
            extras: vec![],
            note: Some(Note {
                color: "#FFCC00".into(),
                until: until.map(|until| until.parse().unwrap()),
                chosen_by: NoteEnd::Assistant,
                why: String::new(),
                removed_at: None,
                removed_by: None,
            }),
        }
    }

    #[test]
    fn a_new_note_is_worth_more() {
        let now: Timestamp = "2026-12-26T14:20:00Z".parse().unwrap();
        let asked = Asked { user: Uuid::nil(), person: Uuid::nil(), now, zone: TimeZone::UTC, clock_24: true };
        let shop = note("At the store, back soon", "2026-12-26T14:00:00Z", Some("2026-12-26T16:00:00Z"));
        let key = note("The spare key is at Rose's place", "2026-12-20T10:00:00Z", None);

        let offered = offer(&asked, &[shop, key.clone()]);
        assert_eq!(
            offered.facts,
            "Kari: At the store, back soon (until 16:00); Kari: The spare key is at Rose's place"
        );
        assert_eq!((offered.worth, offered.why.as_str()), (Worth::Useful, "Kari added a note at 14:00"));
        let offered = offer(&asked, &[key]);
        assert_eq!((offered.worth, offered.why.as_str()), (Worth::Usual, "There is a note on the wall"));
        assert_eq!(offer(&asked, &[]).worth, Worth::Little);
    }
}

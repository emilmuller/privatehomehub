//! What the family and their friends tell each other.

use std::time::Duration;

use anyhow::Context;
use hub_client::{
    Session, Topic,
    protocol::{NewNote, NewPost, NoteStays, Post},
};
use jiff::{SignedDuration, Timestamp, ToSpan, ZonedDateTime};
use uuid::Uuid;

use crate::family::Family;

const CHRISTMAS: &str = "So this is the plan for *Christmas Eve*, please shout if anything is missing:

- 11:00 porridge, and whoever finds the almond gets the marzipan pig
- 14:00 church, for those who want to
- 17:00 dinner at our place
- 19:00 presents 🎁

Rose brings the cloudberry cream. Everyone else brings a good appetite!";

/// What the pretend assistant says about how long a note stays on the wall, and when it is over after that. `note` is what
/// the hub asked, in small letters.
pub fn ends(note: &str) -> String {
    let now = ZonedDateTime::now();
    let (until, why) = match () {
        () if note.contains("soon") => (now.saturating_add(90.minutes()), "Short trips are over by then"),
        () if note.contains("tonight") => (
            now.date().saturating_add(1.day()).to_zoned_datetime(now.time_zone().clone()).unwrap_or(now),
            "It is about tonight",
        ),
        () => return "always".into(),
    };
    if note.contains("does the note name a time") {
        return "hours".into();
    }
    format!("{}: {why}", until.strftime("%Y-%m-%d %H:%M"))
}

/// Writes something as if it was some time ago.
async fn write(who: &Session, hours: i64, text: &str, photos: Vec<Uuid>, homes: Vec<Uuid>) -> anyhow::Result<Topic> {
    let at = Timestamp::now().checked_sub(SignedDuration::from_hours(hours))?;
    let new = NewPost { text: text.into(), photos, homes, at: Some(at), ..NewPost::default() };
    Ok(Topic::Post(who.write_post(&new).await?.id))
}

/// Some photos and videos of an album. Without internet there are none, and the words are there all the same.
async fn from(who: &Session, album: &str, which: &[usize]) -> anyhow::Result<Vec<Uuid>> {
    let Some(album) = who.albums().await?.into_iter().find(|other| other.name == album) else { return Ok(Vec::new()) };
    let files = who.album(album.id, 0).await?;
    Ok(which.iter().filter_map(|n| files.get(*n)).map(|file| file.id).collect())
}

pub async fn write_all(family: &Family) -> anyhow::Result<()> {
    let Family { bob, alice, emma, rose, .. } = family;

    let garden = from(rose, "Our garden", &[4]).await?;
    let words = "Look what came back from the garden photos of this summer. I already have seeds for the next one.";
    let post = write(rose, 24 * 12 + 3, words, garden, vec![]).await?;
    alice.set_heart(post, true).await?;
    emma.set_heart(post, true).await?;

    let words = "The first snow! Leo was outside before breakfast, in his pyjamas ❄️";
    let post = write(alice, 24 * 5, words, from(alice, "First snow", &[0, 1, 2, 3, 4]).await?, vec![]).await?;
    for who in [bob, emma, rose] {
        who.set_heart(post, true).await?;
    }
    rose.add_comment(post, "I hope he had boots on at least").await?;
    emma.add_comment(post, "He had MY boots on 🙄").await?;
    alice.add_comment(post, "Both of them on the wrong foot").await?;

    let post = write(emma, 52, "Handball final on Saturday at 14:00! Who is coming? 🤾‍♀️", vec![], vec![]).await?;
    alice.set_heart(post, true).await?;
    rose.add_comment(post, "I would not miss it for the world").await?;

    let post = write(bob, 26, CHRISTMAS, vec![], vec![]).await?;
    for who in [alice, rose] {
        who.set_heart(post, true).await?;
    }
    emma.add_comment(post, "Can we open *one* before dinner?").await?;
    bob.add_comment(post, "Ask your mother").await?;
    alice.add_comment(post, "Nice try, both of you").await?;
    rose.add_comment(post, "I also bring the good candles").await?;
    emma.add_comment(post, "So that is a yes?").await?;

    let words = "Found these from the birthday of Leo. He ate three pieces and denied it with chocolate on his nose.";
    write(emma, 20, words, from(emma, "Leo's birthday", &[0, 1, 2]).await?, vec![]).await?;
    wall(family).await
}

/// What is on the wall at home.
async fn wall(family: &Family) -> anyhow::Result<()> {
    let Family { bob, alice, emma, rose, .. } = family;
    let note = async |who: &Session, text: &str, stays: NoteStays| {
        let new = NewNote { text: text.into(), stays, ..NewNote::default() };
        anyhow::Ok(who.write_note(&new).await?.id)
    };
    let ahead = |hours: i64| anyhow::Ok(Timestamp::now().checked_add(SignedDuration::from_hours(hours))?);

    let milk = note(alice, "We are out of milk 🥛", NoteStays::UntilRemoved).await?;
    bob.remove_note(milk).await?;
    let guests = "Wi-Fi for guests\n**Snowman-42**";
    note(bob, guests, NoteStays::UntilRemoved).await?;
    let parcel = "A parcel for Rose is behind the door. It's heavy, please don't carry it alone!";
    let parcel = Topic::Post(note(emma, parcel, NoteStays::UntilRemoved).await?);
    rose.add_comment(parcel, "Those are the new skis for Leo, shh").await?;
    note(rose, "Soup is on the stove 🍲", NoteStays::Until(ahead(5)?)).await?;
    note(alice, "The dishwasher is clean", NoteStays::UntilRemoved).await?;
    // The assistant has something to say about this one.
    note(emma, "The oat milk is gone", NoteStays::UntilRemoved).await?;
    let shop = note(alice, "I'm at the store, back soon", NoteStays::Until(ahead(1)?)).await?;
    emma.add_comment(Topic::Post(shop), "Can you bring oat milk?").await?;
    emma.set_heart(parcel, true).await?;
    Ok(())
}

/// Posts that both homes see, with comments that go back and forth.
pub async fn between_friends(bob: &Session, kari: &Session, nils: &Session) -> anyhow::Result<()> {
    let homes =
        async |who: &Session| anyhow::Ok(who.homes().await?.homes.iter().map(|home| home.id).collect::<Vec<_>>());

    let trip = from(bob, "Road trip to the mountains", &[1, 3, 5, 6, 8, 9, 11]).await?;
    let words = "Going through the photos of the road trip. We have to do this again next summer, with you this time!";
    let ours = write(bob, 7, words, trip, homes(bob).await?).await?;
    kari.set_heart(arrives(kari, words).await?, true).await?;
    nils.set_heart(arrives(nils, words).await?, true).await?;
    nils.add_comment(arrives(nils, words).await?, "Count us in. I know a cabin right around that corner").await?;
    bob.add_comment(ours, "You always know a cabin 😄").await?;

    let cabin = from(kari, "At the cabin", &[0, 1, 2, 3, 4, 5]).await?;
    let words =
        "Found these from our autumn week at the cabin. No signal, no meetings, only colours and a lot of cocoa.";
    write(kari, 2, words, cabin, homes(kari).await?).await?;
    bob.add_comment(arrives(bob, words).await?, "Next year we are coming along").await?;
    Ok(())
}

/// Waits until a post is there, too.
async fn arrives(who: &Session, words: &str) -> anyhow::Result<Topic> {
    let is_it = |post: &Post| post.text == words;
    for _ in 0..100 {
        if let Some(post) = who.posts(20).await?.posts.into_iter().find(is_it) {
            return Ok(Topic::Post(post.id));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    None.context("a post did not arrive in the other home")
}

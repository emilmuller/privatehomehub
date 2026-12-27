//! Posts for the family and for the homes of friends.

mod common;

use common::{
    TestHub, family, family_with_leo, form,
    friends::{Friends, friends, is_here, until, upload},
    hears, refusal,
};
use futures::StreamExt;
use hub_client::{
    Hub as FoundHub, Session, SignUp, Topic, Topics,
    protocol::{
        Audience, ChangeFile, ChangeNote, ChangePost, Changed, Destination, NewNote, NewPost, Note, NoteEnd, NoteStays,
        Post, PreviewSize, ProblemCode,
        search::{Find, Found, Named},
    },
};
use uuid::Uuid;

const PHOTO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.jpg");
const VIDEO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.mov");

fn new(text: &str, photos: &[Uuid], homes: &[Uuid]) -> NewPost {
    NewPost {
        id: Some(Uuid::now_v7()),
        text: text.into(),
        photos: photos.into(),
        homes: homes.into(),
        ..NewPost::default()
    }
}

/// The posts that somebody finds, each with the part that fits.
async fn find(session: &Session, text: &str) -> Vec<Found> {
    let kinds = vec!["post".into(), "note".into()];
    let find = Find { text: text.into(), kinds, most: 10, ..Find::default() };
    session.find(&find).await.unwrap().finds
}

fn texts(posts: &[Post]) -> Vec<&str> {
    posts.iter().map(|post| post.text.as_str()).collect()
}

fn said(post: &Post) -> Vec<&str> {
    post.talk.comments.iter().map(|comment| comment.text.as_str()).collect()
}

#[tokio::test]
async fn posts_at_home() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    // Whoever comes for the first time has missed nothing.
    let nothing = anna.posts(20).await.unwrap();
    assert_eq!((nothing.posts.len(), nothing.more, nothing.unseen), (0, false, 0));
    let start = anna.said_since(Topics::Posts, None).await.unwrap().now;

    // A photo that was only Emil's belongs to everybody once it is in a post.
    let photo = upload(&emil, Audience::Private, "beach.jpg", PHOTO).await;
    let video = upload(&emil, Audience::Home, "waves.mov", VIDEO).await;
    let mut news = Box::pin(anna.changes());
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    let first = new(" We are at the beach! ", &[video.id, photo.id], &[]);
    let post = emil.write_post(&first).await.unwrap();
    assert!(hears(&mut news, "posts").await);
    assert_eq!(
        (post.text.as_str(), post.is_mine, post.is_new, post.edited),
        ("We are at the beach!", true, false, false)
    );
    assert_eq!(emil.write_post(&first).await.unwrap().id, post.id);
    let seen = anna.posts(20).await.unwrap();
    assert_eq!((seen.posts.len(), seen.unseen), (1, 1));
    let there = &seen.posts[0];
    assert_eq!((there.author.name.as_str(), there.is_mine, there.is_new), ("Emil Müller", false, true));
    assert_eq!(there.photos.iter().map(|photo| photo.id).collect::<Vec<_>>(), [video.id, photo.id]);
    assert_eq!(anna.file(photo.id).await.unwrap().space, Audience::Home);
    anna.saw_posts().await.unwrap();
    let seen = anna.posts(20).await.unwrap();
    assert_eq!((seen.unseen, seen.posts[0].is_new), (0, false));

    // Everything can link to it.
    let mut home = hub.home().await;
    until("the post among all things", || async {
        let mut home = hub.home().await;
        let name: Option<String> = sqlx::query_scalar("select name from entities where id = $1 and kind = 'post'")
            .bind(post.id)
            .fetch_optional(&mut home)
            .await
            .unwrap();
        (name.as_deref() == Some("We are at the beach!")).then_some(())
    })
    .await;

    // People talk about it, and those concerned hear of it.
    let about = Topic::Post(post.id);
    let comment = anna.add_comment(about, "Lucky you").await.unwrap();
    anna.set_heart(about, true).await.unwrap();
    let heard = emil.said_since(Topics::Posts, Some(start)).await.unwrap().said;
    assert_eq!((heard.len(), heard[0].thing, heard[0].is_mine), (1, post.id, true));
    assert_eq!(heard[0].comment.text, "Lucky you");
    emil.add_comment(about, "Come over").await.unwrap();
    let heard = anna.said_since(Topics::Posts, Some(start)).await.unwrap().said;
    assert_eq!(
        heard.iter().map(|said| (said.comment.text.as_str(), said.is_mine)).collect::<Vec<_>>(),
        [("Come over", false)]
    );
    let post = anna.one_post(post.id).await.unwrap();
    assert_eq!((said(&post), post.talk.hearts.len()), (vec!["Lucky you", "Come over"], 1));
    assert_eq!(refusal(anna.add_comment(about, " ").await.unwrap_err()), ProblemCode::BadRequest);

    // It is found by its words, and by what people say about it.
    let hit = until("the post by a comment", || async { find(&emil, "lucky").await.into_iter().next() }).await;
    assert_eq!((hit.id, hit.title.as_str(), hit.text.as_str()), (post.id, "We are at the beach!", "Lucky you"));
    assert_eq!((hit.part.as_deref(), hit.within.as_str()), (Some(comment.author.name.as_str()), "Emil Müller"));
    assert_eq!(find(&anna, "beach").await.iter().map(|hit| hit.id).collect::<Vec<_>>(), [post.id]);

    let gone = emil.remove_comment(about, comment.id).await.unwrap().change;
    assert_eq!(said(&emil.one_post(post.id).await.unwrap()), ["Come over"]);
    // Whoever deleted it can restore it, and nobody else.
    assert_eq!(refusal(anna.undo_change(gone).await.unwrap_err()), ProblemCode::NotFound);
    emil.undo_change(gone).await.unwrap();
    assert_eq!(said(&anna.one_post(post.id).await.unwrap()), ["Lucky you", "Come over"]);
    emil.redo_change(gone).await.unwrap();
    assert_eq!(said(&anna.one_post(post.id).await.unwrap()), ["Come over"]);
    until("the comment forgotten", || async { find(&anna, "lucky").await.is_empty().then_some(()) }).await;

    // Only Emil changes it.
    let words = |text: &str| ChangePost { text: Some(text.into()), ..ChangePost::default() };
    assert_eq!(refusal(anna.change_post(post.id, &words("No")).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(refusal(anna.delete_post(post.id).await.unwrap_err()), ProblemCode::NotAllowed);
    let only = ChangePost { photos: Some(vec![photo.id]), ..words("We were at the beach") };
    let changed = emil.change_post(post.id, &only).await.unwrap();
    assert_eq!((changed.text.as_str(), changed.photos.len(), changed.edited), ("We were at the beach", 1, true));
    let nothing = ChangePost { photos: Some(vec![]), ..words("") };
    assert_eq!(refusal(emil.change_post(post.id, &nothing).await.unwrap_err()), ProblemCode::BadRequest);

    // Nobody puts a photo into a post that they do not see, and one that its owner takes back is gone from it.
    let secret = upload(&emil, Audience::Private, "gift.jpg", &[PHOTO, b"!"].concat()).await;
    let stolen = anna.write_post(&new("Look", &[secret.id], &[])).await.unwrap_err();
    assert_eq!(refusal(stolen), ProblemCode::NotFound);
    let quiet = emil.write_post(&new("", &[photo.id], &[])).await.unwrap();
    let mine = Destination { space: Audience::Private, parent: None };
    emil.change_file(photo.id, &ChangeFile { move_to: Some(mine), ..ChangeFile::default() }).await.unwrap();
    let seen = anna.posts(20).await.unwrap().posts;
    assert_eq!((texts(&seen), seen[0].photos.len()), (vec!["We were at the beach"], 0));
    assert_eq!(refusal(anna.one_post(quiet.id).await.unwrap_err()), ProblemCode::NotFound);
    emil.delete_post(quiet.id).await.unwrap();

    // The newest are first, and there are more of them.
    let birds = anna.write_post(&new("The birds are back.\nSo many of them", &[], &[])).await.unwrap();
    let page = emil.posts(1).await.unwrap();
    assert_eq!((texts(&page.posts), page.more), (vec!["The birds are back.\nSo many of them"], true));
    until("the birds", || async { find(&emil, "birds").await.into_iter().next() }).await;
    // Emil owns the hub. What people said about it comes back with it.
    emil.add_comment(Topic::Post(birds.id), "Geese").await.unwrap();
    let birds = anna.one_post(birds.id).await.unwrap();
    let gone = emil.delete_post(birds.id).await.unwrap().change;
    assert_eq!(refusal(anna.one_post(birds.id).await.unwrap_err()), ProblemCode::NotFound);
    let deleted = emil.change(gone).await.unwrap();
    assert_eq!((&*deleted.things[0].name, deleted.can_undo), ("The birds are back.", true));
    emil.undo_change(gone).await.unwrap();
    assert_eq!(anna.one_post(birds.id).await.unwrap(), birds);
    emil.redo_change(gone).await.unwrap();
    assert!(find(&emil, "birds").await.is_empty());
    assert_eq!(anna.posts(20).await.unwrap().posts.len(), 1);
    until("it gone among all things", || async {
        let left: i64 = sqlx::query_scalar("select count(*) from entities where kind = 'post'")
            .fetch_one(&mut hub.home().await)
            .await
            .unwrap();
        (left == 1).then_some(())
    })
    .await;

    // One that comes along from somewhere else stands where it belongs, and nobody has missed it.
    anna.saw_posts().await.unwrap();
    let old = NewPost { at: Some("2020-07-01T12:00:00Z".parse().unwrap()), ..new("Summer of 2020", &[], &[]) };
    emil.write_post(&old).await.unwrap();
    let all = anna.posts(20).await.unwrap();
    assert_eq!((texts(&all.posts), all.unseen), (vec!["We were at the beach", "Summer of 2020"], 0));
    sqlx::Connection::ping(&mut home).await.unwrap();
    drop(home);
    hub.running.stop().await.unwrap();
}

fn note(post: &Post) -> &Note {
    post.note.as_ref().unwrap()
}

#[tokio::test]
async fn a_post_for_a_group_is_for_nobody_else() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let mut people = Vec::new();
    for session in [&emil, &anna] {
        people.push(session.me().await.unwrap().person.id);
    }
    let parents = Audience::Circle(emil.add_group("Parents".into(), people).await.unwrap().id);
    for session in [&emil, &anna, &leo] {
        session.posts(20).await.unwrap();
    }
    let start = leo.said_since(Topics::Posts, None).await.unwrap().now;

    // Its photo is for the group from then on, as one in a post for everybody would be for everybody.
    let photo = upload(&emil, Audience::Private, "present.jpg", PHOTO).await;
    let secret = NewPost { audience: parents, ..new("The quokka is a present for Leo", &[photo.id], &[]) };
    // Nobody can write to a group that they are not in, or hear from the answer that there is one.
    assert_eq!(refusal(leo.write_post(&new_for(parents)).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(
        refusal(leo.write_post(&new_for(Audience::Circle(Uuid::now_v7()))).await.unwrap_err()),
        ProblemCode::NotFound
    );
    assert_eq!(refusal(emil.write_post(&new_for(Audience::Private)).await.unwrap_err()), ProblemCode::BadRequest);
    let post = emil.write_post(&secret).await.unwrap();
    let everyone = emil.write_post(&new("Dinner is ready", &[], &[])).await.unwrap();
    assert_eq!((post.audience, everyone.audience), (parents, Audience::Home));
    assert_eq!(emil.file(photo.id).await.unwrap().space, parents);

    let about = Topic::Post(post.id);
    emil.add_comment(about, "Hide the quokka well").await.unwrap();
    let seen = anna.posts(20).await.unwrap();
    assert_eq!((texts(&seen.posts), seen.unseen), (vec!["Dinner is ready", "The quokka is a present for Leo"], 2));
    assert_eq!(anna.one_post(post.id).await.unwrap().audience, parents);
    until("the photo for Anna", || async { anna.preview(photo.id, PreviewSize::Small).await.ok() }).await;
    until("Anna finds it", || async { find(&anna, "quokka").await.into_iter().next() }).await;

    // For Leo it isn't there, whichever way they ask.
    let seen = leo.posts(20).await.unwrap();
    assert_eq!((texts(&seen.posts), seen.unseen), (vec!["Dinner is ready"], 1));
    assert_eq!(refusal(leo.one_post(post.id).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(leo.add_comment(about, "?").await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(refusal(leo.set_heart(about, true).await.unwrap_err()), ProblemCode::NotFound);
    assert!(leo.said_since(Topics::Posts, Some(start)).await.unwrap().said.is_empty());
    assert!(leo.file(photo.id).await.is_err() && leo.preview(photo.id, PreviewSize::Small).await.is_err());
    assert!(find(&leo, "quokka").await.is_empty());
    let standing = leo.standing(&[Named::post(post.id)]).await.unwrap_or_default();
    assert!(standing.iter().all(|standing| standing.homes.is_empty()));
    let mut home = hub.home().await;
    let named: i64 = sqlx::query_scalar("select count(*) from entities where name like '%quokka%'")
        .fetch_one(&mut home)
        .await
        .unwrap();
    assert_eq!(named, 0, "the database of everyone at home doesn't know it");

    // Everybody at home sees the wall.
    assert_eq!(refusal(emil.put_on_wall(post.id).await.unwrap_err()), ProblemCode::NotAllowed);

    // Nobody but its author decides who sees it, and then everything about it follows.
    let for_all = ChangePost { audience: Some(Audience::Home), ..ChangePost::default() };
    assert!(anna.change_post(post.id, &for_all).await.is_err());
    assert!(leo.change_post(post.id, &for_all).await.is_err());
    assert_eq!(emil.change_post(post.id, &for_all).await.unwrap().audience, Audience::Home);
    assert_eq!(said(&leo.one_post(post.id).await.unwrap()), ["Hide the quokka well"]);
    assert_eq!(leo.file(photo.id).await.unwrap().space, Audience::Home);
    until("Leo finds it", || async { find(&leo, "quokka").await.into_iter().next() }).await;

    let for_parents = ChangePost { audience: Some(parents), ..ChangePost::default() };
    emil.change_post(everyone.id, &for_parents).await.unwrap();
    assert_eq!(refusal(leo.one_post(everyone.id).await.unwrap_err()), ProblemCode::NotFound);
    until("Leo doesn't find it anymore", || async { find(&leo, "dinner").await.is_empty().then_some(()) }).await;
    until("Anna still finds it", || async { find(&anna, "dinner").await.into_iter().next() }).await;

    // Deleted things of a group stay with the group as well.
    emil.delete_post(everyone.id).await.unwrap();
    assert!(anna.posts(20).await.unwrap().posts.iter().all(|post| post.id != everyone.id));
}

fn new_for(audience: Audience) -> NewPost {
    NewPost { audience, ..new("Hello", &[], &[]) }
}

#[tokio::test]
async fn a_wall_at_home() {
    let Friends { hub, other, emil, anna, kari, kari_home, .. } = friends().await;
    kari.posts(20).await.unwrap();
    anna.posts(20).await.unwrap();

    // A note is on the wall for everybody at home, and not among the posts.
    let mut news = Box::pin(anna.changes());
    assert_eq!(news.next().await, Some(Changed::EVERYTHING));
    let shop = NewNote { id: Some(Uuid::now_v7()), text: " I'm at the store, back soon ".into(), ..NewNote::default() };
    let shop = {
        let written = emil.write_note(&shop).await.unwrap();
        assert_eq!(emil.write_note(&shop).await.unwrap().id, written.id);
        written
    };
    assert!(hears(&mut news, "posts").await);
    let seen = anna.posts(20).await.unwrap();
    assert_eq!((seen.posts.len(), seen.unseen), (0, 1));
    let wall = anna.notes().await.unwrap();
    assert_eq!(texts(&wall.notes), ["I'm at the store, back soon"]);
    let there = &wall.notes[0];
    assert_eq!((there.author.first_name(), there.is_mine, there.is_new), ("Emil", false, true));
    // Without an assistant, it stays until somebody removes it.
    assert!(!wall.has_assistant);
    assert_eq!((note(there).chosen_by, note(there).until), (NoteEnd::Person, None));
    until("the note", || async { find(&anna, "store").await.into_iter().next() }).await;

    // People answer it, and only Emil changes it. The next one looks different.
    anna.add_comment(Topic::Post(shop.id), "Bring milk, please").await.unwrap();
    assert_eq!(said(&anna.notes().await.unwrap().notes[0]), ["Bring milk, please"]);
    let words = ChangeNote { text: Some("Back at five".into()), ..ChangeNote::default() };
    assert_eq!(refusal(anna.change_note(shop.id, &words).await.unwrap_err()), ProblemCode::NotAllowed);
    assert_eq!(emil.change_note(shop.id, &words).await.unwrap().text, "Back at five");
    let clean = NewNote { text: "The dishwasher is clean".into(), ..NewNote::default() };
    let clean = emil.write_note(&clean).await.unwrap();
    assert_ne!(note(&clean).color, note(&shop).color);
    let empty = emil.write_note(&NewNote::default()).await.unwrap_err();
    assert_eq!(refusal(empty), ProblemCode::BadRequest);

    // No other home ever sees one, whatever somebody tries.
    let homes = ChangePost { homes: Some(vec![kari_home]), ..ChangePost::default() };
    assert_eq!(refusal(emil.change_post(clean.id, &homes).await.unwrap_err()), ProblemCode::NotAllowed);

    // Everybody at home can remove it, and put it back.
    anna.remove_note(clean.id).await.unwrap();
    assert_eq!(texts(&emil.notes().await.unwrap().notes), ["Back at five"]);
    let gone = emil.removed_notes().await.unwrap();
    let by = note(&gone[0]).removed_by.as_ref().map(|who| who.first_name());
    assert_eq!((texts(&gone), by), (vec!["The dishwasher is clean"], Some("Anna")));
    until("the note forgotten", || async { find(&anna, "dishwasher").await.is_empty().then_some(()) }).await;
    let back = anna.put_on_wall(clean.id).await.unwrap();
    assert_eq!((note(&back).removed_at, emil.removed_notes().await.unwrap().len()), (None, 0));

    // It goes by itself when its time is over. Put back after that, it stays.
    let past = ChangeNote { stays: Some(NoteStays::Until("2020-01-01T12:00:00Z".parse().unwrap())), ..words.clone() };
    assert_eq!(refusal(emil.change_note(shop.id, &past).await.unwrap_err()), ProblemCode::BadRequest);
    let soon = jiff::Timestamp::now() + jiff::SignedDuration::from_millis(700);
    let soon = ChangeNote { stays: Some(NoteStays::Until(soon)), ..ChangeNote::default() };
    emil.change_note(shop.id, &soon).await.unwrap();
    until("its time over", || async {
        let gone = anna.removed_notes().await.unwrap();
        (texts(&gone) == ["Back at five"] && note(&gone[0]).removed_by.is_none()).then_some(())
    })
    .await;
    assert_eq!(note(&anna.put_on_wall(shop.id).await.unwrap()).until, None);

    // A post that friends got by mistake becomes a note, and is gone there.
    let post = emil.write_post(&new("The key is under the mat", &[], &[kari_home])).await.unwrap();
    until("the mistake", || async { kari.posts(20).await.unwrap().posts.into_iter().next() }).await;
    assert_eq!(refusal(anna.put_on_wall(post.id).await.unwrap_err()), ProblemCode::NotAllowed);
    anna.write_note(&NewNote { text: "Written after the post".into(), ..NewNote::default() }).await.unwrap();
    let saved = emil.put_on_wall(post.id).await.unwrap();
    assert!(saved.homes.is_empty() && saved.note.is_some());
    assert_eq!(anna.notes().await.unwrap().notes[0].id, post.id, "what somebody just added is on top");
    assert!(emil.posts(20).await.unwrap().posts.is_empty());
    until("it gone there", || async { kari.posts(20).await.unwrap().posts.is_empty().then_some(()) }).await;
    assert!(kari.notes().await.unwrap().notes.is_empty());

    tokio::join!(async { hub.running.stop().await.unwrap() }, other.stop());
}

/// Says that a note about the store is over tomorrow evening, and that all others stay.
fn reads_notes(asked: &str) -> &'static str {
    if !asked.contains("at the store") {
        return "always";
    }
    if asked.contains("Does the note name a time") {
        return "day";
    }
    let (_, days) = asked.split_once("The next days:").unwrap();
    let tomorrow = &days.split(": ").nth(1).unwrap()[.."2027-03-14".len()];
    format!("{tomorrow} 18:00: Emil will be back by then").leak()
}

#[tokio::test]
async fn the_assistant_reads_how_long_a_note_stays() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let asked = common::model::model(&emil, reads_notes).await;
    let write = async |text: &str| emil.write_note(&NewNote { text: text.into(), ..NewNote::default() }).await.unwrap();
    let read = async |id: Uuid| {
        until("the assistant to read it", || async {
            let post = anna.one_post(id).await.unwrap();
            (note(&post).chosen_by != NoteEnd::Undecided).then(|| note(&post).clone())
        })
        .await
    };

    let shop = write("I'm at the store").await;
    assert_eq!(note(&shop).chosen_by, NoteEnd::Undecided);
    let end = read(shop.id).await;
    assert_eq!((end.chosen_by, end.why.as_str()), (NoteEnd::Assistant, "Emil will be back by then"));
    assert!(end.until.unwrap() > jiff::Timestamp::now());
    let key = write("The spare key is at Rose's place").await;
    let end = read(key.id).await;
    assert_eq!((end.chosen_by, end.until, end.why.as_str()), (NoteEnd::Assistant, None, ""));
    assert!(asked.lock().iter().any(|asked| asked.contains("The spare key")));

    // Other words are read again, and what somebody decided counts.
    let words = ChangeNote { text: Some("I'm at the store again".into()), ..ChangeNote::default() };
    emil.change_note(key.id, &words).await.unwrap();
    assert!(read(key.id).await.until.is_some());
    let stays = ChangeNote { stays: Some(NoteStays::UntilRemoved), ..ChangeNote::default() };
    let end = emil.change_note(key.id, &stays).await.unwrap();
    assert_eq!((note(&end).chosen_by, note(&end).until, note(&end).why.as_str()), (NoteEnd::Person, None, ""));
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn posts_for_friends() {
    let Friends { hub, other, emil, anna, kari, kari_home, our_home } = friends().await;
    // A third home that Kari knows nothing about.
    let third = TestHub::start().await;
    let link = third.setup_link();
    let form = SignUp { hub_name: Some("The Nilsens".into()), ..form("nils", "Nils", "staple horse") };
    let nils = FoundHub::from_link(&link).await.unwrap().sign_up(&link, form).await.unwrap();
    let invitation = emil.invite_home(vec![]).await.unwrap();
    nils.connect_home(invitation.link, vec![]).await.unwrap();
    is_here(&nils).await;
    let nils_home = until("the third home", || async {
        let homes = emil.homes().await.unwrap().homes;
        homes.into_iter().find(|home| home.name == "The Nilsens").map(|home| home.id)
    })
    .await;

    kari.posts(20).await.unwrap();
    let start = kari.said_since(Topics::Posts, None).await.unwrap().now;
    let photo = upload(&emil, Audience::Home, "beach.jpg", PHOTO).await;
    emil.write_post(&new("Only for us", &[], &[])).await.unwrap();
    let post = emil.write_post(&new("For friends", &[photo.id], &[kari_home])).await.unwrap();
    assert_eq!((&post.homes, &post.talk.homes), (&vec![kari_home], &vec!["Kari's place".to_owned()]));
    let share = &emil.homes().await.unwrap().homes.into_iter().find(|home| home.id == kari_home).unwrap().shares[0];
    assert_eq!((share.area.as_str(), share.label.as_str()), ("posts", "For friends"));

    // Kari sees that one and no other, with a photo that says nothing about where it was.
    let there = until("the post with its photo", || async {
        let posts = kari.posts(20).await.unwrap();
        let post = posts.posts.first()?.clone();
        assert_eq!((posts.posts.len(), posts.unseen), (1, 1));
        post.photos.first().is_some_and(|photo| photo.glimpse.is_some()).then_some(post)
    })
    .await;
    assert_eq!((there.text.as_str(), there.author.name.as_str()), ("For friends", "Emil Müller"));
    assert_eq!((there.author.home.as_deref(), there.is_new, there.is_mine), (Some("The Müllers"), true, false));
    assert!(there.id != post.id && there.homes.is_empty() && there.talk.homes == ["The Müllers"]);
    let seen = &there.photos[0];
    assert!(seen.away && seen.id != photo.id);
    assert_eq!(
        kari.preview(seen.id, PreviewSize::Large).await.unwrap(),
        emil.preview(photo.id, PreviewSize::Large).await.unwrap()
    );
    let whole = kari.content(seen.id, 0..PHOTO.len() as u64).await.unwrap();
    assert!(whole.len() == PHOTO.len() && whole[..] != *PHOTO);
    // It is not among the albums that are shared.
    assert!(kari.albums().await.unwrap().is_empty());
    assert!(nils.posts(20).await.unwrap().posts.is_empty());

    // Everybody who sees it talks about it, and a photo in it has a talk of its own.
    let (ours, theirs) = (Topic::Post(post.id), Topic::Post(there.id));
    kari.add_comment(theirs, "Looks great").await.unwrap();
    kari.set_heart(theirs, true).await.unwrap();
    until("Kari's words", || async {
        let post = anna.one_post(post.id).await.unwrap();
        (said(&post) == ["Looks great"] && post.talk.hearts.len() == 1).then_some(())
    })
    .await;
    anna.add_comment(ours, "It was").await.unwrap();
    let heard = until("an answer", || async {
        kari.said_since(Topics::Posts, Some(start)).await.unwrap().said.into_iter().next()
    })
    .await;
    assert_eq!((heard.thing, heard.is_mine, heard.comment.text.as_str()), (there.id, false, "It was"));
    kari.add_comment(Topic::File(seen.id), "This one!").await.unwrap();
    until("words about the photo", || async {
        (emil.details(photo.id).await.unwrap().talk.comments.first()?.text == "This one!").then_some(())
    })
    .await;

    let hit =
        until("the post of friends by a comment", || async { find(&kari, "great").await.into_iter().next() }).await;
    assert_eq!(
        (hit.id, hit.title.as_str(), hit.within.as_str()),
        (there.id, "For friends", "Emil Müller, The Müllers")
    );

    // The third home joins later, and does not see what was said before. What it says, Kari hears from us.
    let both = ChangePost { homes: Some(vec![kari_home, nils_home]), ..ChangePost::default() };
    emil.change_post(post.id, &both).await.unwrap();
    let late = until("the post in the third home", || async { nils.posts(20).await.unwrap().posts.into_iter().next() });
    let late = late.await;
    // The sign on a post says the same as the post itself.
    let mut seen_in = emil.standing(&[Named::post(post.id)]).await.unwrap().remove(0).homes;
    seen_in.sort_by_key(|home| *home != kari_home);
    assert_eq!(seen_in, [kari_home, nils_home]);
    assert!(late.talk.comments.is_empty() && late.talk.hearts.is_empty());
    nils.add_comment(Topic::Post(late.id), "Hello from us").await.unwrap();
    let who = until("words of someone Kari does not know", || async {
        let talk = kari.one_post(there.id).await.unwrap().talk;
        talk.comments.into_iter().find(|comment| comment.text == "Hello from us").map(|comment| comment.author)
    })
    .await;
    assert_eq!((who.name.as_str(), who.home.as_deref()), ("Nils", Some("The Nilsens")));
    assert_eq!(said(&nils.one_post(late.id).await.unwrap()), ["Hello from us"]);

    // While our hub is off, everything is still there, and what Kari says arrives later.
    let hub = {
        let common::TestHub { config, running, folder } = hub;
        let mut config = config;
        config.listen = running.address;
        running.stop().await.unwrap();
        until("our hub gone", || async {
            let homes = kari.homes().await.unwrap().homes;
            (homes[0].state != hub_client::protocol::homes::HomeState::Here).then_some(())
        })
        .await;
        kari.add_comment(theirs, "Are you there?").await.unwrap();
        kari.set_heart(theirs, false).await.unwrap();
        let post = kari.one_post(there.id).await.unwrap();
        let last = post.talk.comments.last().unwrap();
        assert_eq!((last.text.as_str(), last.waits, post.talk.hearts.len()), ("Are you there?", true, 0));
        let running = hub_server::Hub::start(&config).await.unwrap();
        TestHub { config, running, folder }
    };
    until("what waited", || async {
        let post = emil.one_post(post.id).await.ok()?;
        (said(&post).contains(&"Are you there?") && post.talk.hearts.is_empty()).then_some(())
    })
    .await;
    until("that it has arrived", || async {
        let post = kari.one_post(there.id).await.unwrap();
        post.talk.comments.iter().all(|comment| !comment.waits).then_some(())
    })
    .await;

    // What Kari deletes and restores is so here too. A post that is restored is shared with the same homes again.
    let post = emil.one_post(post.id).await.unwrap();
    let comments = kari.one_post(there.id).await.unwrap().talk.comments;
    let great = comments.iter().find(|comment| comment.text == "Looks great").unwrap().id;
    let gone = kari.remove_comment(theirs, great).await.unwrap().change;
    let has = async |text: &str| said(&emil.one_post(post.id).await.unwrap()).contains(&text);
    until("Kari's words gone", || async { (!has("Looks great").await).then_some(()) }).await;
    kari.undo_change(gone).await.unwrap();
    until("Kari's words again", || async { has("Looks great").await.then_some(()) }).await;
    let gone = emil.delete_post(post.id).await.unwrap().change;
    until("it gone everywhere", || async { kari.posts(20).await.unwrap().posts.is_empty().then_some(()) }).await;
    emil.undo_change(gone).await.unwrap();
    let again = emil.one_post(post.id).await.unwrap();
    assert_eq!((again.homes.len(), again.photos.len(), said(&again)), (2, 1, said(&post)));
    let there = until("it there again", || async { kari.posts(20).await.unwrap().posts.into_iter().next() }).await;
    let late = until("it in the third home", || async { nils.posts(20).await.unwrap().posts.into_iter().next() }).await;

    // Other words get there, and nothing any more once it is taken back or the homes part.
    let words = ChangePost { text: Some("For good friends".into()), ..ChangePost::default() };
    emil.change_post(post.id, &words).await.unwrap();
    until("the new words", || async {
        let post = kari.one_post(there.id).await.unwrap();
        (post.text == "For good friends" && post.edited).then_some(())
    })
    .await;
    let without = ChangePost { homes: Some(vec![kari_home]), ..ChangePost::default() };
    emil.change_post(post.id, &without).await.unwrap();
    until("it gone in the third home", || async { nils.posts(20).await.unwrap().posts.is_empty().then_some(()) }).await;
    assert_eq!(refusal(nils.preview(late.photos[0].id, PreviewSize::Small).await.unwrap_err()), ProblemCode::NotFound);
    kari.end_home(our_home).await.unwrap();
    until("nothing left", || async { kari.posts(20).await.unwrap().posts.is_empty().then_some(()) }).await;
    until("nobody else", || async { emil.one_post(post.id).await.unwrap().homes.is_empty().then_some(()) }).await;
    for hub in [hub, third] {
        hub.running.stop().await.unwrap();
    }
    other.stop().await;
}

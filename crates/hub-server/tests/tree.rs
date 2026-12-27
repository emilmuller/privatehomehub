//! What a computer that keeps a copy of the files needs from the hub: exactly what changed, and never overwriting what
//! somebody else did.

mod common;

use common::{TestHub, family, refusal};
use futures::TryStreamExt;
use hub_client::{
    Error, Session, Topic, fingerprint,
    protocol::{
        Audience, ChangeFile, Destination, File, NewFolder, NewUpload, ProblemCode, Replaces, SameName, Seen, Tree,
        TreeItem,
    },
};

fn print(content: &[u8]) -> hub_client::protocol::Bytes {
    blake3::hash(content).as_bytes().to_vec().into()
}

async fn send(session: &Session, content: &[u8], new: NewUpload) -> Result<File, Error> {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("it");
    std::fs::write(&path, content).unwrap();
    let mut file = tokio::fs::File::open(&path).await.unwrap();
    assert_eq!(fingerprint(&mut file).await.unwrap().as_bytes().as_slice(), print(content).as_ref());
    session.send_file(&mut file, &new, |_| {}).await
}

fn new(name: &str, content: &[u8], replaces: Option<Replaces>) -> NewUpload {
    NewUpload {
        space: Audience::Home,
        parent: None,
        name: name.into(),
        mime: String::new(),
        size: content.len() as u64,
        content: print(content),
        modified_at: None,
        replaces,
        history: None,
        unsorted: false,
        same_name: SameName::Both,
    }
}

async fn names(session: &Session, tree: &Tree) -> (Vec<String>, usize) {
    let new = session.tree(Some(&tree.cursor)).await.unwrap();
    assert!(!new.complete);
    // While the hub does other things it may say something again, but then it is still the same.
    let is_new = |item: &TreeItem| !tree.items.iter().any(|old| (old.id, old.revision) == (item.id, item.revision));
    let mut names: Vec<_> = new.items.into_iter().filter(is_new).map(|item| item.name).collect();
    names.sort();
    (names, new.gone.len())
}

#[tokio::test]
async fn only_what_changed() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let folder = |space, parent, name: &str| NewFolder { space, parent, name: name.into(), keep_out_of_photos: false };
    let taxes = emil.create_folder(&folder(Audience::Home, None, "Taxes")).await.unwrap();
    let diary = emil.create_folder(&folder(Audience::Private, None, "Diary")).await.unwrap();
    let letter = send(&emil, b"Dear", NewUpload { parent: Some(taxes.id), ..new("letter.txt", b"Dear", None) });
    let letter = letter.await.unwrap();

    let emils = emil.tree(None).await.unwrap();
    let annas = anna.tree(None).await.unwrap();
    assert!(emils.complete && annas.complete);
    assert_eq!((emils.items.len(), annas.items.len()), (3, 2));
    let seen = annas.items.iter().find(|item| item.id == letter.id).unwrap();
    assert_eq!((seen.size, seen.parent, seen.content.clone()), (4, Some(taxes.id), Some(print(b"Dear"))));

    // Nothing is new, and hearts and comments don't change the tree. What is somebody's own is nobody else's news.
    anna.set_heart(Topic::File(letter.id), true).await.unwrap();
    anna.add_comment(Topic::File(letter.id), "Nice").await.unwrap();
    assert_eq!(names(&anna, &annas).await, (vec![], 0));
    let rename = ChangeFile { name: Some("Secrets".into()), ..Default::default() };
    emil.change_file(diary.id, &rename).await.unwrap();
    assert_eq!(names(&anna, &annas).await, (vec![], 0));
    assert_eq!(names(&emil, &emils).await, (vec!["Secrets".into()], 0));

    // What becomes private is gone for the others, with everything in it, and comes back when it is shared again.
    let to = |space, parent| ChangeFile { move_to: Some(Destination { space, parent }), ..Default::default() };
    emil.change_file(taxes.id, &to(Audience::Private, Some(diary.id))).await.unwrap();
    assert_eq!(names(&anna, &annas).await, (vec![], 2));
    assert_eq!(names(&emil, &emils).await, (vec!["Secrets".into(), "Taxes".into(), "letter.txt".into()], 0));
    emil.change_file(taxes.id, &to(Audience::Home, None)).await.unwrap();
    assert_eq!(names(&anna, &annas).await, (vec!["Taxes".into(), "letter.txt".into()], 0));

    // Trash and back, and gone for good.
    emil.move_to_trash(taxes.id).await.unwrap();
    assert_eq!(names(&anna, &annas).await, (vec![], 2));
    emil.bring_back(taxes.id).await.unwrap();
    assert_eq!(names(&anna, &annas).await, (vec!["Taxes".into(), "letter.txt".into()], 0));
    emil.move_to_trash(taxes.id).await.unwrap();
    emil.erase(taxes.id).await.unwrap();
    assert_eq!(names(&anna, &annas).await, (vec![], 2));

    // A cursor of another hub gets everything.
    assert!(anna.tree(Some("7-5.12")).await.unwrap().complete);
}

#[tokio::test]
async fn nobody_overwrites_somebody_else() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let first = send(&emil, b"one", new("list.txt", b"one", None)).await.unwrap();
    let from = |content: &[u8]| Some(Replaces { file: first.id, content: print(content) });

    // Emil writes, and somebody renames it at the same time. Both hold.
    let rename = ChangeFile { name: Some("shopping.txt".into()), ..Default::default() };
    anna.change_file(first.id, &rename).await.unwrap();
    let second = send(&emil, b"two!", new("list.txt", b"two!", from(b"one"))).await.unwrap();
    assert_eq!((second.id, second.name.as_str(), second.size), (first.id, "shopping.txt", 4));

    // Anna began with the first version, so hers does not replace the second. Neither does content the hub knows already.
    let late = send(&anna, b"three", new("list.txt", b"three", from(b"one"))).await.unwrap_err();
    assert_eq!(refusal(late), ProblemCode::Conflict);
    let late = send(&anna, b"one", new("list.txt", b"one", from(b"one"))).await.unwrap_err();
    assert_eq!(refusal(late), ProblemCode::Conflict);
    assert_eq!(anna.content(first.id, 0..4).await.unwrap(), "two!");
    // Going back to it on purpose works. The version history has the first version of the hour.
    send(&anna, b"one", new("list.txt", b"one", from(b"two!"))).await.unwrap();
    assert_eq!(emil.content(first.id, 0..3).await.unwrap(), "one");
    let sizes: Vec<_> =
        emil.details(first.id).await.unwrap().versions.into_iter().map(|version| version.size).collect();
    assert_eq!(sizes, [3]);

    // A file is never put together from two versions.
    let part: Vec<_> = emil.content_of(first.id, &print(b"one"), 1..3).await.unwrap().try_collect().await.unwrap();
    assert_eq!(part.concat(), b"ne");
    let old = emil.content_of(first.id, &print(b"two!"), 0..3).await.map(drop).unwrap_err();
    assert_eq!(refusal(old), ProblemCode::Conflict);

    // Deleting a folder only deletes what was seen in it.
    let folder = NewFolder { space: Audience::Home, parent: None, name: "Lists".into(), keep_out_of_photos: false };
    let folder = emil.create_folder(&folder).await.unwrap();
    let tree = emil.tree(None).await.unwrap();
    let latest = tree.items.iter().find(|item| item.id == folder.id).unwrap().revision;
    let inside = NewUpload { parent: Some(folder.id), ..new("new.txt", b"new", None) };
    let inside = send(&anna, b"new", inside).await.unwrap();
    let refused = emil.move_to_trash_if(folder.id, Seen { things: 1, latest }).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::Conflict);
    let tree = emil.tree(Some(&tree.cursor)).await.unwrap();
    let latest = tree.items.iter().find(|item| item.id == inside.id).unwrap().revision;
    emil.move_to_trash_if(folder.id, Seen { things: 2, latest }).await.unwrap();
    // New content for something in the trash is a conflict too.
    let replaces = Some(Replaces { file: inside.id, content: print(b"new") });
    let late = send(&anna, b"newer", new("new.txt", b"newer", replaces)).await.unwrap_err();
    assert_eq!(refusal(late), ProblemCode::Conflict);
}

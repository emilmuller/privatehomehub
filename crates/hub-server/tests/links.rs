//! Links that open something in any browser. The browser is the script of the page, which runs in Node here.

mod common;

use std::process::Command;

use common::{
    TestHub, family, form,
    friends::{until, upload},
    refusal,
};
use data_encoding::BASE64URL_NOPAD;
use hub_client::{
    Hub as FoundHub, Session,
    protocol::{
        Audience, ChangeFile, Destination, File, HubLink, NewAlbum, NewFolder, ProblemCode,
        homes::{ALBUMS, FILES, LinkState, MakeLink},
        web_address::AddressFrom,
    },
};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use uuid::Uuid;

const PHOTO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.jpg");
const VIDEO: &[u8] = include_bytes!("../../hub-media/tests/samples/placed.mov");
const FOREVER: MakeLink = MakeLink { until: None };

/// Somebody who has the address of a link, and no account.
struct Browser<'a> {
    hub: String,
    code: &'a str,
}

/// What the browser got: the status, and what was in the answer.
type Got = (u64, Vec<u8>);

impl<'a> Browser<'a> {
    fn open(hub: &TestHub, address: &'a str) -> Self {
        let (page, code) = address.split_once('#').unwrap();
        assert_eq!(page, "https://home.example.com/shared/");
        Self { hub: format!("http://127.0.0.1:{}", hub.running.apps_address.port()), code }
    }

    async fn get_part(&self, path: &str, range: &str) -> Got {
        let question = json!(["get", self.hub, self.code, path, range]).to_string();
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../hub-links/tests/page.mjs");
        let asked = tokio::task::spawn_blocking(move || Command::new("node").arg(script).arg(question).output());
        let said = asked.await.unwrap().expect("Node.js 22 or newer is needed to run the scripts of the page");
        let answer: Value = serde_json::from_slice(&said.stdout).expect("the page has an answer");
        let body = answer["body"].as_str().unwrap_or_default();
        (answer["status"].as_u64().unwrap_or_default(), BASE64URL_NOPAD.decode(body.as_bytes()).unwrap())
    }

    async fn get(&self, path: &str) -> Got {
        self.get_part(path, "").await
    }

    async fn says(&self, path: &str) -> Value {
        let (status, said) = self.get(path).await;
        assert_eq!(status, 200, "{path}");
        serde_json::from_slice(&said).unwrap()
    }

    async fn is_closed(&self) -> bool {
        self.get("").await.0 == 404
    }
}

async fn folder(session: &Session, parent: Option<Uuid>, name: &str) -> File {
    session
        .create_folder(&NewFolder { space: Audience::Home, parent, name: name.into(), keep_out_of_photos: false })
        .await
        .unwrap()
}

async fn state(session: &Session, area: &str, item: &str) -> LinkState {
    session.sharing(area, item).await.unwrap().link
}

async fn with_address(hub: &TestHub) -> (Session, Session) {
    let (emil, anna) = family(hub).await;
    let own = AddressFrom::Own { address: "home.example.com".into() };
    emil.choose_web_address(Some(own)).await.unwrap();
    (emil, anna)
}

#[tokio::test]
async fn an_album_for_everybody_with_the_link() {
    let hub = TestHub::start().await;
    let (emil, anna) = with_address(&hub).await;
    let (photo, video, secret) = tokio::join!(
        upload(&emil, Audience::Home, "beach.jpg", PHOTO),
        upload(&emil, Audience::Home, "waves.mov", VIDEO),
        upload(&emil, Audience::Home, "secret.jpg", b"not in the album"),
    );
    let album = emil.create_album(&NewAlbum { space: Audience::Home, name: "Summer".into() }).await.unwrap().id;
    for id in [photo.id, video.id] {
        emil.add_to_album(album, id).await.unwrap();
        until("a preview", || async { emil.file(id).await.unwrap().has_preview.then_some(()) }).await;
    }
    let item = album.to_string();
    assert_eq!(state(&emil, ALBUMS, &item).await, LinkState::Off);
    assert_eq!(refusal(emil.link_address(ALBUMS, &item).await.unwrap_err()), ProblemCode::NotFound);

    emil.choose_cover(album, photo.id).await.unwrap();

    // Everybody at home who sees the album gets the same link.
    let address = emil.make_link(ALBUMS, &item, &FOREVER).await.unwrap();
    assert_eq!(emil.link_address(ALBUMS, &item).await.unwrap(), address);
    assert_eq!(anna.link_address(ALBUMS, &item).await.unwrap(), address);
    assert_eq!(anna.make_link(ALBUMS, &item, &FOREVER).await.unwrap(), address);

    // It opens in a browser, with what is in the album.
    let browser = Browser::open(&hub, &address);
    let first = browser.says("").await;
    assert_eq!((&first["area"], &first["item"], &first["name"]), (&json!("photos"), &json!(item), &json!("Summer")));
    assert_eq!((&first["by"], &first["until"]), (&json!("Emil Müller"), &Value::Null));
    let inside = browser.says(&format!("lent/{item}")).await;
    let names: Vec<&str> = inside["items"].as_array().unwrap().iter().map(|it| it["name"].as_str().unwrap()).collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"beach.jpg") && names.contains(&"waves.mov"), "{names:?}");
    let covers = inside["items"].as_array().unwrap().iter().filter(|it| it["is_cover"] == true);
    assert_eq!(covers.map(|it| it["name"].as_str().unwrap()).collect::<Vec<_>>(), ["beach.jpg"]);
    let (status, small) = browser.get(&format!("lent/{item}/files/{}/preview/small", photo.id)).await;
    assert_eq!(status, 200);
    assert!(small.starts_with(&[0xff, 0xd8]));

    // The whole video or a part of it, but not where it was.
    let content = format!("lent/{item}/files/{}/content", video.id);
    let (status, whole) = browser.get(&content).await;
    assert_eq!((status, whole.len()), (200, VIDEO.len()));
    assert!(!whole.windows(7).any(|bytes| bytes == b"59.9139"));
    assert_eq!(browser.get_part(&content, "bytes=1000-2999").await, (206, whole[1000..3000].to_vec()));
    let said = inside.to_string();
    assert!(!said.contains("59.9139") && !said.contains("place"), "{said}");

    // And nothing else, whatever somebody asks for.
    let elsewhere = emil.create_album(&NewAlbum { space: Audience::Home, name: "Winter".into() }).await.unwrap().id;
    emil.add_to_album(elsewhere, photo.id).await.unwrap();
    for path in [
        format!("lent/{item}/files/{}/content", secret.id),
        format!("lent/{item}/files/{}", secret.id),
        format!("lent/{elsewhere}"),
        format!("lent/{elsewhere}/files/{}/preview/small", photo.id),
        format!("lent/{}/files/{}/content", photo.id, photo.id),
        format!("lent/{item}/../{elsewhere}"),
        "albums".into(),
        "v1/albums".into(),
        "../../v1/albums".into(),
    ] {
        let (status, said) = browser.get(&path).await;
        assert!((400..500).contains(&status) && said.is_empty(), "{path}: {status}");
    }

    // Nobody on the way can read it, or knows the link from what the browser asks for.
    let page = reqwest::get(format!("{}/shared/", browser.hub)).await.unwrap();
    assert_eq!(page.status(), 200);
    let asked = reqwest::get(format!("{}/shared/in/{}", browser.hub, "0".repeat(32))).await.unwrap();
    assert_eq!(asked.status(), 404);

    // The family sees that there is one, and how often somebody opened it.
    let LinkState::On(link) = state(&anna, ALBUMS, &item).await else { panic!("there is a link") };
    assert_eq!((link.opened, link.until, link.opened_at.is_some()), (1, None, true));
    assert_eq!(anna.homes().await.unwrap().links.len(), 1);

    // It works again after the album is back, and it is another one after somebody turned it off.
    emil.delete_album(album).await.unwrap();
    until("the link is off", || async { browser.is_closed().await.then_some(()) }).await;
    assert_eq!(browser.get(&content).await.0, 404);
    assert_eq!(anna.homes().await.unwrap().links, []);
}

#[tokio::test]
async fn a_link_ends_when_somebody_wants_it_to() {
    let hub = TestHub::start().await;
    let (emil, anna) = with_address(&hub).await;
    let file = upload(&emil, Audience::Home, "recipe.txt", b"flour").await;
    let item = file.id.to_string();
    // Children ask their parents.
    let leo = emil.add_person("Leo").await.unwrap().id;
    let invitation: HubLink = emil.invite(leo, true).await.unwrap().link.parse().unwrap();
    let found = FoundHub::from_link(&invitation).await.unwrap();
    let leo = found.sign_up(&invitation, form("leo", "Leo", "blue tractor!")).await.unwrap();
    let LinkState::Not { why, .. } = state(&leo, FILES, &item).await else { panic!("not for children") };
    assert!(why.contains("parent"), "{why}");
    assert!(leo.make_link(FILES, &item, &FOREVER).await.is_err());

    let first = emil.make_link(FILES, &item, &FOREVER).await.unwrap();
    let browser = Browser::open(&hub, &first);
    let content = format!("lent/{item}/files/{item}/content");
    assert_eq!(browser.get(&content).await, (200, b"flour".to_vec()));

    // Anybody who sees the file can turn it off. A new link is another one.
    anna.turn_off_link(FILES, &item).await.unwrap();
    assert!(browser.is_closed().await);
    assert_eq!(browser.get(&content).await.0, 404);
    let soon = MakeLink { until: Some(Timestamp::now() + SignedDuration::from_secs(4)) };
    let second = emil.make_link(FILES, &item, &soon).await.unwrap();
    assert_ne!(first, second);
    assert!(browser.is_closed().await);
    let browser = Browser::open(&hub, &second);
    assert!(browser.says("").await["until"].is_string());
    until("it is over", || async { browser.is_closed().await.then_some(()) }).await;
    assert_eq!(state(&emil, FILES, &item).await, LinkState::Off);
    let past = MakeLink { until: Some(Timestamp::now() - SignedDuration::from_secs(1)) };
    assert!(emil.make_link(FILES, &item, &past).await.is_err());

    // A file that comes back from the trash has its link again.
    let third = emil.make_link(FILES, &item, &FOREVER).await.unwrap();
    let browser = Browser::open(&hub, &third);
    emil.move_to_trash(file.id).await.unwrap();
    until("nothing in the trash", || async { browser.is_closed().await.then_some(()) }).await;
    emil.bring_back(file.id).await.unwrap();
    until("it works again", || async { (browser.get(&content).await.0 == 200).then_some(()) }).await;
    // What only Emil sees now has no link that others could have made for it.
    emil.show_to(FILES, &item, Audience::Private).await.unwrap();
    assert_eq!(refusal(anna.sharing(FILES, &item).await.unwrap_err()), ProblemCode::NotFound);
    assert_eq!(anna.homes().await.unwrap().links, []);
    assert!(anna.turn_off_link(FILES, &item).await.is_err());
}

#[tokio::test]
async fn a_folder_opens_with_all_that_is_in_it() {
    let hub = TestHub::start().await;
    let (emil, ..) = with_address(&hub).await;
    let outer = folder(&emil, None, "House").await;
    let inner = folder(&emil, Some(outer.id), "Plans").await;
    let plan = upload(&emil, Audience::Home, "kitchen.txt", b"oven").await;
    let to = Destination { space: Audience::Home, parent: Some(inner.id) };
    emil.change_file(plan.id, &ChangeFile { move_to: Some(to), ..ChangeFile::default() }).await.unwrap();
    let beside = upload(&emil, Audience::Home, "beside.txt", b"no").await;
    let item = inner.id.to_string();
    let address = emil.make_link(FILES, &item, &FOREVER).await.unwrap();
    let browser = Browser::open(&hub, &address);
    let inside = browser.says(&format!("lent/{item}/files/{item}/inside")).await;
    assert_eq!(inside["items"][0]["name"], "kitchen.txt");
    assert_eq!(browser.get(&format!("lent/{item}/files/{}/content", plan.id)).await, (200, b"oven".to_vec()));
    for other in [outer.id, beside.id] {
        assert_eq!(browser.get(&format!("lent/{item}/files/{other}")).await.0, 404);
    }
}

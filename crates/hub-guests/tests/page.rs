//! The page and the apps read and write the same things, although nothing but their formats is shared. This asks the
//! scripts of the page, which run in Node here, and compares them with the crates that the apps use.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

use hub_call::keys::{CallKey, Label, Opener, Sealer, Stream};
use hub_line::{
    Kind,
    disguise::{Note, put_on, take_off},
};
use hub_meet::{
    Link,
    link::{RELAYS, new_secret},
    talk::{Card, Gives, Person, Room, Stage, ToGuest, ToHub, Visitor, guest_id, read_packet},
};
use hub_protocol::Bytes;
use hub_video::Coding;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use uuid::Uuid;

struct Page {
    node: Child,
    asks: ChildStdin,
    answers: BufReader<ChildStdout>,
}

impl Page {
    fn new() -> Self {
        let mut node = Command::new("node")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/page.mjs"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("Node.js 22 or newer is needed to run the scripts of the page");
        let (asks, answers) = (node.stdin.take().unwrap(), node.stdout.take().unwrap());
        Self { node, asks, answers: BufReader::new(answers) }
    }

    fn ask<T: DeserializeOwned>(&mut self, question: Value) -> T {
        writeln!(self.asks, "{question}").unwrap();
        let mut answer = String::new();
        self.answers.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap_or_else(|error| panic!("{}: {answer} ({error})", question[0]))
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = self.node.kill();
        let _ = self.node.wait();
    }
}

fn bytes(bytes: &[u8]) -> Bytes {
    bytes.to_vec().into()
}

/// A link, and the part of it that the page reads.
fn link(relay: &str) -> (Link, String) {
    let link = Link { secret: new_secret(), door: [7; 32], relay: relay.into() };
    let code = link.write("").split_off(1);
    (link, code)
}

#[test]
fn the_page_finds_the_same_in_a_link() {
    let mut page = Page::new();
    for relay in RELAYS.into_iter().chain(["http://localhost:3340/"]) {
        let (link, code) = link(relay);
        let id = bytes(link.keys().id.as_bytes());
        let read: Value = page.ask(json!(["link", code]));
        assert_eq!(read, json!({ "id": id, "door": bytes(&link.door), "relay": relay }));
        assert_eq!(page.ask::<Value>(json!(["link", code[..code.len() / 2]])), Value::Null);
    }
}

#[test]
fn a_guest_and_the_hub_understand_each_other() {
    let mut page = Page::new();
    let (link, code) = link(RELAYS[0]);
    let keys = link.keys();
    let guest = [3; 32];

    let said = ToHub { number: 4, heard: 2, visitor: Some(bytes(b"sealed")), join: None, leaves: true, closes: false };
    let sealed: Bytes = page.ask(json!(["seal", code, "door", "to the hub", bytes(&guest), said]));
    assert_eq!(ToHub::open(&keys.door, &guest, sealed.as_ref()), Ok(said));

    let said = ToGuest { number: 9, stage: Stage::Early, opens: Some(1_800_000_000), ..ToGuest::default() };
    let packet = said.seal(keys.id, &keys.door, &guest);
    let sealed = bytes(read_packet(&packet).unwrap().1);
    let heard: ToGuest = page.ask(json!(["open", code, "door", "to the guest", bytes(&guest), sealed]));
    assert_eq!(heard, said);
}

#[test]
fn a_guest_and_the_family_understand_each_other() {
    let mut page = Page::new();
    let (link, code) = link(RELAYS[0]);
    let keys = link.keys();
    let (seed, relay_key) = (bytes(&*new_secret()), [3; 32]);

    let card = Card { title: "Grillfest på lørdag".into(), host: "Bob".into() };
    let read: Card = page.ask(json!(["open", code, "room", "card", bytes(b""), card.seal(&keys.room)]));
    assert_eq!(read, card);

    let guest = guest_id(keys.id, &relay_key);
    let known: Value = page.ask(json!(["guest", code, seed, bytes(&relay_key)]));
    assert_eq!(known["id"], json!(bytes(guest.as_bytes())));
    let visitor = Visitor {
        name: "Maria".into(),
        key: serde_json::from_value(known["key"].clone()).unwrap(),
        part: Some(bytes(&[5; 16])),
        gives: Gives { voice: true, ..Gives::default() },
        opens: vec!["h264".into()],
    };
    let sealed: Bytes = page.ask(json!(["seal", code, "room", "visitor", known["id"], visitor]));
    assert_eq!(Visitor::open(&keys.room, guest, &sealed), Ok(visitor.clone()));

    let bob =
        Person { part: bytes(&[1; 16]), name: "Bob".into(), who: Uuid::nil(), is_guest: false, gives: visitor.gives };
    let room = Room { title: card.title, epoch: 200, key: bytes(&*new_secret()), people: vec![bob] };
    let sealed = room.seal(&visitor, &keys.room, guest).unwrap();
    let read: Room = page.ask(json!(["room", code, seed, known["id"], sealed]));
    assert_eq!(read, room);
    // Somebody else with the same link cannot open it.
    let other: Value = page.ask(json!(["room", code, bytes(&*new_secret()), known["id"], sealed]));
    assert!(other["error"].is_string());
}

#[test]
fn sound_and_pictures_open_on_the_other_side() {
    let mut page = Page::new();
    let (secret, part) = (new_secret(), [8; 16]);
    let key = CallKey::new(300, *secret);
    let label = Label { time: 4_000_000_000, back: 3 };
    for kind in [Kind::Voice, Kind::Camera, Kind::Screen, Kind::ScreenSound, Kind::Small] {
        let stream = Stream { part, kind };
        let frame = b"a frame";
        let (epoch, secret, part) = (key.epoch, bytes(&*secret), bytes(&part));

        let all: Bytes =
            page.ask(json!(["sealFrame", epoch, secret, part, kind as u8, bytes(frame), label.time, label.back]));
        let (note, sealed) = Note::read(all.as_ref()).unwrap();
        assert_eq!(note, Note { whose: 0, kind: kind as u8, back: label.back, time: label.time });
        // Behind a picture is how it is compressed.
        let packed = if kind.is_picture() { [&frame[..], &[Coding::H264 as u8]].concat() } else { frame.to_vec() };
        assert_eq!(Opener::new(stream, &key).open(sealed, label).unwrap(), (0, packed.clone()));

        let (_, sealed) = Sealer::new(stream, &key).seal(&packed, label).unwrap();
        let all = bytes(&Note { whose: 9, ..note }.on(&sealed));
        assert_eq!(page.ask::<Bytes>(json!(["openFrame", epoch, secret, part, all])), bytes(frame));
    }
}

#[test]
fn all_streams_of_a_guest_have_one_time() {
    let mut page = Page::new();
    // A browser may even begin just before its numbers start again at zero.
    for first in [0u32, 7, 2_871_651_059, u32::MAX - 900] {
        let times: Vec<i64> = page.ask(json!(["times", first, [0, 900, 1800, 2700]]));
        let off = times.iter().zip([0, 900, 1800, 2700]).map(|(time, at)| time - at);
        assert!(off.clone().all(|off| (0..900).contains(&off)), "{first}: {times:?}");
    }
}

#[test]
fn sealed_pictures_wear_the_same_disguise() {
    let mut page = Page::new();
    // Zeros and small numbers are what has to be hidden in it.
    for contents in [&b"sealed"[..], &[0; 40], &[0, 0, 1, 0, 0, 2, 0, 0, 3, 0, 0, 0, 0, 3], &[]] {
        for is_whole in [true, false] {
            let picture = put_on(is_whole, contents);
            assert_eq!(page.ask::<Bytes>(json!(["putOn", is_whole, bytes(contents)])), bytes(&picture));
            assert_eq!(page.ask::<Bytes>(json!(["takeOff", bytes(&picture)])), bytes(contents));
            assert_eq!(take_off(&picture).unwrap(), contents);
        }
    }
}

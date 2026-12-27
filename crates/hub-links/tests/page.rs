//! The page and the hub read and write the same things. This asks the scripts of the page, which run in Node here.

use std::{
    io::{Cursor, Read, Write},
    process::{Command, Stdio},
};

use bytes::Bytes;
use data_encoding::BASE64URL_NOPAD as TEXT;
use futures::{TryStreamExt, stream};
use hub_links::seal::seal;
use hub_primitives::derive;
use serde_json::{Value, json};
use uuid::Uuid;

/// The same as in `hub-homes`, which has the links.
const SALT: &[u8] = b"private home hub, a link, version 1";

fn page(question: &Value) -> Value {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/page.mjs");
    let mut node = Command::new("node");
    node.arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut node = node.spawn().expect("Node.js 22 or newer is needed to run the scripts of the page");
    // It answers once it has read all of it.
    node.stdin.take().unwrap().write_all(question.to_string().as_bytes()).unwrap();
    let said = node.wait_with_output().unwrap();
    let (answer, errors) = (said.stdout, String::from_utf8_lossy(&said.stderr));
    serde_json::from_slice(&answer).unwrap_or_else(|error| panic!("{}: {error}\n{errors}", question[0]))
}

fn code(secret: &[u8; 32]) -> String {
    TEXT.encode(&[&[1], &secret[..]].concat())
}

#[test]
fn the_page_finds_what_the_hub_knows_a_link_by() {
    let secret = [7; 32];
    let known = Uuid::from_slice(&derive(SALT, &secret, b"id")[..16]).unwrap();
    assert_eq!(page(&json!(["known", code(&secret)])), known.simple().to_string());
    for wrong in ["", "x", "%", &code(&secret)[..20], &TEXT.encode(&[2; 33])] {
        assert_eq!(page(&json!(["known", wrong])), Value::Null, "{wrong}");
    }
}

#[tokio::test]
async fn the_page_opens_what_the_hub_sealed() {
    let secret = [7; 32];
    let key = derive(SALT, &secret, b"key");
    for size in [0, 1, 65_535, 65_536, 65_537, 90_000] {
        let plain: Vec<u8> = (0..size).map(|at| (at % 251) as u8).collect();
        let parts: Vec<_> =
            plain.chunks(10_000).map(|part| std::io::Result::Ok(Bytes::copy_from_slice(part))).collect();
        let sealed: Vec<Bytes> = seal(&key, "photo ", stream::iter(parts)).try_collect().await.unwrap();
        let mut sealed = sealed.concat();
        let opens = |what: &str, sealed: &[u8]| page(&json!(["open", code(&secret), what, TEXT.encode(sealed)]));
        assert_eq!(opens("photo ", &sealed), TEXT.encode(&plain), "{size}");
        assert_eq!(opens("another ", &sealed), Value::Null);
        assert_eq!(opens("photo ", &sealed[..sealed.len() - 1]), Value::Null);
        if size > 65_536 {
            assert_eq!(opens("photo ", &sealed[..32 + 65_536 + 16]), Value::Null);
        }
        *sealed.last_mut().unwrap() ^= 1;
        assert_eq!(opens("photo ", &sealed), Value::Null);
    }
}

#[test]
fn a_glimpse_looks_the_same_as_in_the_apps() {
    let (wide, high) = (40, 30);
    let photo: Vec<u8> =
        (0..wide * high).flat_map(|at| [(at % wide * 6) as u8, (at / wide * 8) as u8, 120, 255]).collect();
    let hash = thumbhash::rgba_to_thumb_hash(wide, high, &photo);
    let (width, height, ours) = thumbhash::thumb_hash_to_rgba(&hash).unwrap();
    let theirs = page(&json!(["glimpse", TEXT.encode(&hash)]));
    assert_eq!((&theirs["width"], &theirs["height"]), (&json!(width), &json!(height)));
    let theirs = TEXT.decode(theirs["rgba"].as_str().unwrap().as_bytes()).unwrap();
    assert!(ours.iter().zip(&theirs).all(|(one, other)| one.abs_diff(*other) <= 1));
    assert_eq!(ours.len(), theirs.len());
}

#[test]
fn files_come_together_in_one_that_every_program_opens() {
    let files = [("Trip/beach.jpg", "one"), ("Trip/Beach.jpg", "two"), ("æøå.txt", ""), ("Trip/beach.jpg", "three")];
    let asked: Vec<_> = files.iter().map(|(name, what)| (name, TEXT.encode(what.as_bytes()))).collect();
    let made = page(&json!(["zip", asked]));
    let mut made = zip::ZipArchive::new(Cursor::new(TEXT.decode(made.as_str().unwrap().as_bytes()).unwrap())).unwrap();
    // Names that Windows would take for the same get a number.
    let names = ["Trip/beach.jpg", "Trip/Beach (2).jpg", "æøå.txt", "Trip/beach (3).jpg"];
    for (at, (name, (_, what))) in names.iter().zip(&files).enumerate() {
        let mut file = made.by_index(at).unwrap();
        assert_eq!(file.name().unwrap(), *name);
        let when = file.last_modified().unwrap();
        assert_eq!((when.year(), when.month(), when.day(), when.hour(), when.minute()), (2026, 7, 14, 12, 30));
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, *what);
    }
}

#[test]
fn photos_fill_their_rows() {
    let shapes: Vec<f64> = (0..200).map(|at| [1.5, 0.75, 1.33, 0.56, 1.78, 1.0, 2.6][at * 5 % 7]).collect();
    for (wide, high) in [(382., 118.), (1200., 260.), (2500., 270.)] {
        let made = page(&json!(["layout", shapes, wide, high, 4]));
        let rows = made["rows"].as_array().unwrap();
        let mut next = 0;
        for (at, row) in rows.iter().enumerate() {
            let tiles = row["tiles"].as_array().unwrap();
            for tile in tiles {
                assert_eq!(tile["index"], next);
                next += 1;
            }
            let end =
                tiles.last().map(|tile| tile["left"].as_f64().unwrap() + tile["width"].as_f64().unwrap()).unwrap();
            let height = row["height"].as_f64().unwrap();
            if at + 1 < rows.len() {
                assert!((end - wide).abs() < 0.01, "{end}");
                assert!((0.5 * high..1.9 * high).contains(&height), "{height} for {high}");
            } else {
                assert!(end < wide + 0.01, "{end}");
            }
        }
        assert_eq!(next, shapes.len());
    }
}

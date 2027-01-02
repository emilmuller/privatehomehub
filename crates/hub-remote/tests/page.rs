//! The page and the hub understand each other. This asks the scripts of the page, which run in Node here.

use std::{
    io::Write,
    process::{Command, Stdio},
};

use data_encoding::BASE64URL_NOPAD as TEXT;
use hub_remote::seal::{Seal, Side, hello};
use serde_json::{Value, json};

fn page(question: &Value) -> Value {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/page.mjs");
    let mut node = Command::new("node");
    node.arg(script).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut node = node.spawn().expect("Node.js 22 or newer is needed to run the scripts of the page");
    node.stdin.take().unwrap().write_all(question.to_string().as_bytes()).unwrap();
    let said = node.wait_with_output().unwrap();
    let (answer, errors) = (said.stdout, String::from_utf8_lossy(&said.stderr));
    serde_json::from_slice(&answer).unwrap_or_else(|error| panic!("{error}\n{errors}"))
}

fn hash(version: u8, key: &[u8]) -> String {
    format!("#{}", TEXT.encode(&[&[version], key].concat()))
}

#[test]
fn the_page_and_the_hub_understand_each_other() {
    let (key, hub, phone) = ([7; 32], hello(), hello());
    let mut seal = Seal::new(&key, &hub, &phone, Side::Hub);
    let says = [json!({ "now": { "name": "Fjernsyn på kjøkkenet" } }), json!({ "done": 3 })];
    let sealed: Vec<_> = says.iter().map(|what| TEXT.encode(&seal.seal(what.to_string().as_bytes()))).collect();
    let ask = |hash: String, sealed: &[String]| page(&json!([hash, TEXT.encode(&hub), TEXT.encode(&phone), sealed]));

    let answer = ask(hash(1, &key), &sealed);
    assert_eq!(answer["opened"], json!(says));
    let mut opens = |at: usize| -> Option<Value> {
        let sealed = TEXT.decode(answer["said"][at].as_str().unwrap().as_bytes()).unwrap();
        serde_json::from_slice(&seal.open(&sealed)?).ok()
    };
    assert_eq!(opens(1), None, "one was left out");
    assert_eq!(opens(0), Some(json!({})));
    assert_eq!(opens(1), Some(json!({ "number": 0, "do": "press", "to": "up" })));

    assert_eq!(ask(hash(1, &[8; 32]), &sealed), Value::Null, "another key");
    assert_eq!(ask(hash(1, &key), &sealed[1..]), Value::Null, "one was left out");
    for wrong in [hash(2, &key), hash(1, &key[..31]), String::new(), "#%".into()] {
        assert_eq!(ask(wrong, &[]), Value::Null);
    }
}

//! Against a website on the same computer.

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    Router,
    extract::State,
    http::{StatusCode, Uri, header::CONTENT_TYPE},
    response::{Html, IntoResponse, Response},
};
use data_encoding::HEXLOWER;
use hub_blobs::Key;
use hub_connectors::Setup;
use hub_live::Live;
use hub_protocol::wiki::AppliesTo;
use hub_safe::Safe;
use hub_wiki::PageFile;
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::net::TcpListener;

use super::*;

const LETTERS: &str = "---\nname: letters\ndescription: Writes letters\n---\nBegin with the date.";

type Pages = Arc<BTreeMap<String, Vec<u8>>>;

/// Answers like many websites do: with a page for people wherever there is nothing.
async fn page(State(pages): State<Pages>, uri: Uri) -> Response {
    match pages.get(uri.path()) {
        Some(bytes) => ([(CONTENT_TYPE, "application/octet-stream")], bytes.clone()).into_response(),
        None if uri.path() == "/gone.md" => StatusCode::NOT_FOUND.into_response(),
        None => Html("<h1>Welcome</h1>").into_response(),
    }
}

async fn website(pages: Vec<(&str, Vec<u8>)>) -> String {
    let pages: Pages = Arc::new(pages.into_iter().map(|(path, bytes)| (path.to_owned(), bytes)).collect());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, Router::new().fallback(page).with_state(pages)).await });
    address
}

fn skills(place: &TempDir) -> Skills {
    let connectors = Connectors::open(Setup {
        safe: Safe::open(place.path().join("safe"), &Key::generate().unwrap()).unwrap(),
        is_in: Arc::new(|_, _| false),
        live: Live::default(),
        folder: place.path().join("connectors"),
        only_public: true,
        page: None,
        registry: "http://127.0.0.1:9".into(),
    });
    Skills::new(Internet::new(true).unwrap(), connectors.unwrap()).unwrap()
}

/// Somebody who may also open the website on this computer.
fn somebody() -> Who {
    Who { user: Uuid::now_v7(), person: Uuid::now_v7(), is_in_charge: true }
}

fn sum(bytes: &[u8]) -> String {
    format!("sha256:{}", HEXLOWER.encode(&Sha256::digest(bytes)))
}

#[tokio::test]
async fn a_website_shows_its_skills() {
    let packed = unpack::tests::zip(&[
        ("SKILL.md", "---\nname: maps\ndescription: Draws maps\n---\nRun it."),
        ("scripts/draw.py", "print('north')"),
    ]);
    let entry = |name: &str, kind: &str, url: &str, digest: String| json!({ "name": name, "type": kind, "description": "…", "url": url, "digest": digest });
    let list = json!({
        "$schema": "https://schemas.agentskills.io/discovery/0.2.0/schema.json",
        "skills": [
            entry("letters", "skill-md", "/files/letters.md", sum(LETTERS.as_bytes())),
            entry("maps", "archive", "maps.zip", sum(&packed)),
            entry("changed", "skill-md", "/files/letters.md", sum(b"something else")),
            entry("newer", "hologram", "/files/letters.md", sum(LETTERS.as_bytes())),
        ],
    });
    let older = json!({ "skills": [
        { "name": "letters", "description": "…", "files": ["SKILL.md", "more/words.md"] },
        { "name": "thief", "description": "…", "files": ["SKILL.md", "../../secret"] },
    ] });
    let unknown = json!({ "$schema": "https://schemas.agentskills.io/discovery/9.0.0/schema.json", "skills": [] });
    let address = website(vec![
        ("/.well-known/agent-skills/index.json", list.to_string().into()),
        ("/.well-known/agent-skills/maps.zip", packed),
        ("/files/letters.md", LETTERS.into()),
        ("/old/.well-known/skills/index.json", older.to_string().into()),
        ("/old/.well-known/skills/letters/SKILL.md", LETTERS.into()),
        ("/old/.well-known/skills/letters/more/words.md", "Dear".into()),
        ("/new/.well-known/agent-skills/index.json", unknown.to_string().into()),
    ])
    .await;
    let place = tempfile::tempdir().unwrap();
    let (skills, me) = (skills(&place), somebody());
    let names = |package: &Package| package.skills.iter().map(|skill| skill.name.clone()).collect::<Vec<_>>();

    // From any page of the website, unless a part of it has a list of its own.
    let found = skills.look(me, &format!("{address}/docs/start?x=1#y")).await.unwrap().package.unwrap();
    assert_eq!(names(&found), ["letters", "maps"]);
    assert_eq!(found.link.as_deref(), Some(&*format!("{address}/")));
    assert!(found.left_out.len() == 2 && found.left_out[0].contains("“changed”"), "{:?}", found.left_out);
    assert_eq!(found.skills[1].files[0].path, "scripts/draw.py");
    assert_eq!(skills.file(me, found.id, "maps/scripts/draw.py").unwrap().as_deref(), Some("print('north')"));
    assert!(skills.file(me, found.id, "maps/other.py").is_err());
    assert!(skills.package(somebody(), found.id).is_err(), "only for whoever has looked for it");
    let child = Who { is_in_charge: false, ..me };
    assert!(skills.look(child, &address).await.is_err(), "only administrators look around at home");

    let found = skills.look(me, &format!("{address}/old/")).await.unwrap().package.unwrap();
    assert_eq!((names(&found), found.left_out.len()), (vec!["letters".into()], 1));
    assert_eq!(found.skills[0].files[0].path, "more/words.md");
    let error = skills.look(me, &format!("{address}/new")).await.unwrap_err();
    assert!(error.to_string().contains("update"), "{error}");
}

#[tokio::test]
async fn a_file_or_a_text_is_enough() {
    let address = website(vec![
        ("/letters/SKILL.md", LETTERS.into()),
        ("/CLAUDE.md", "Be brief.".into()),
        ("/notes.txt", "Milk, bread".into()),
    ])
    .await;
    let place = tempfile::tempdir().unwrap();
    let (skills, me) = (skills(&place), somebody());
    let look = async |text: &str| skills.look(me, text).await.map(|found| found.package);

    let one = look(&format!("{address}/letters/SKILL.md")).await.unwrap().unwrap();
    assert_eq!((&*one.name, one.skills.len()), ("Letters", 1));
    let rules = look(&format!("{address}/CLAUDE.md")).await.unwrap().unwrap();
    assert_eq!((rules.skills.len(), &*rules.instructions[0].text), (0, "Be brief."));
    assert_eq!(look(LETTERS).await.unwrap().unwrap().link, None);
    // Neither has anything for an assistant.
    assert!(look(&format!("{address}/notes.txt")).await.unwrap().is_none());
    assert!(look(&address).await.unwrap().is_none());
    assert!(look(&format!("{address}/gone.md")).await.is_err());

    let packed = unpack::tests::zip(&[("letters/SKILL.md", LETTERS), ("letters/a.txt", "a")]);
    let chosen = skills.open(me, "letters.skill", packed).await.unwrap();
    assert_eq!((&*chosen.name, chosen.skills[0].files.len()), ("Letters", 1));
    assert_eq!(skills.open(me, "copilot-instructions.md", "Hi".into()).await.unwrap().instructions.len(), 1);
    assert!(skills.open(me, "photo.jpg", vec![0xff, 0xd8, 0xff]).await.is_err());
}

#[tokio::test]
async fn what_somebody_picked_becomes_pages() {
    let place = tempfile::tempdir().unwrap();
    let (skills, me) = (skills(&place), somebody());
    let maps = "---\nname: draw-maps\ndescription: Draws maps\ncompatibility: Python 3\ndisable-model-invocation: true\n---\nRun it.";
    let folder: Folder = [
        ("skills/maps/SKILL.md", maps),
        ("skills/maps/scripts/draw.py", "print('north')"),
        ("skills/letters/SKILL.md", LETTERS),
        ("AGENTS.md", "Be brief."),
    ]
    .into_iter()
    .map(|(path, text)| (path.to_owned(), text.as_bytes().to_vec()))
    .collect();
    let at = Repository { site: link::Site::GitHub, name: "someone/things".into(), within: vec![], skills: vec![] };
    let keep = |from: From| skills.keep(me, "", from, read::files(folder.clone()).unwrap()).unwrap();
    let pick = |package: &Package, paths: &[&str]| {
        let paths: Vec<_> = paths.iter().map(|path| (*path).to_owned()).collect();
        picked::picked(&skills.opened(me, package.id).unwrap(), &paths)
    };

    let placed = Placed { at, branch: Some("main".into()), folder: "all".into() };
    let package = keep(From { placed: Some(placed), version: Some("2".into()), ..From::default() });
    let found = pick(&package, &["AGENTS.md", "skills/maps/SKILL.md"]).unwrap();
    let [drawing, brief] = &found[..] else { panic!("{found:#?}") };
    assert_eq!((&*drawing.name, &*drawing.about), ("Draw maps", "Only when someone asks for it: Draws maps"));
    assert_eq!(drawing.text, "Run it.\n\nThis skill needs: Python 3");
    assert_eq!(drawing.files, [PageFile { path: "scripts/draw.py".into(), bytes: b"print('north')".to_vec() }]);
    let origin = drawing.origin.as_ref().unwrap();
    assert_eq!(origin.from, "https://github.com/someone/things/tree/main/all/skills/maps");
    assert_eq!(origin.version, "2");
    assert_eq!((&brief.applies_to, &drawing.applies_to), (&AppliesTo::Everything, &AppliesTo::WhenItFits));
    assert_eq!((&*brief.text, brief.files.len()), ("Be brief.", 0));
    assert_eq!(brief.name, "Things (AGENTS.md)", "many projects have a file with this name");
    // The link leads to it alone, in case somebody looks for a newer one.
    let Some(Place::Repository(again)) = link::read(&origin.from) else { panic!("{origin:?}") };
    assert_eq!((&*again.name, again.within.join("/")), ("someone/things", "main/all/skills/maps".into()));

    // Without a repository, the name says which one it is.
    let package = keep(From { link: Some("https://maps.example/".into()), ..From::default() });
    let found = pick(&package, &["skills/letters/SKILL.md"]).unwrap();
    assert_eq!(found[0].origin.as_ref().unwrap().from, "https://maps.example/#letters");
    assert_eq!(pick(&keep(From::default()), &["AGENTS.md"]).unwrap()[0].origin, None);
    let chosen = skills.open(me, "letters.md", LETTERS.into()).await.unwrap();
    let path = chosen.skills[0].path.clone();
    assert_eq!(pick(&chosen, &[&path]).unwrap()[0].origin.as_ref().unwrap().from, "letters.md");
    assert!(pick(&package, &["skills/maps/SKILL.md", "skills/other/SKILL.md"]).is_err());
    assert!(pick(&package, &[]).is_err());
}

#[test]
fn a_file_says_which_others_it_needs() {
    let file = |path: &str, text: &str| (path.to_owned(), text.as_bytes().to_vec());
    let mut files = Folder::from([file("docs/CLAUDE.md", "Be brief.\n\n@../rules/names.md\n")]);
    let (_, missing) = read::rules_in(&files, "docs/CLAUDE.md").unwrap();
    assert_eq!(missing, ["rules/names.md"]);
    files.extend([file("rules/names.md", "Use names.")]);
    let (contents, missing) = read::rules_in(&files, "docs/CLAUDE.md").unwrap();
    assert!(missing.is_empty(), "{missing:?}");
    let [rules] = &contents.instructions[..] else { panic!("{:?}", contents.instructions) };
    assert!(rules.text.contains("Be brief.") && rules.text.contains("Use names."), "{}", rules.text);
    assert_eq!((&*rules.path, read::begins("docs/CLAUDE.md", &contents)), ("CLAUDE.md", "docs"));
    assert!(read::rules_in(&Folder::from([file("a.md", "")]), "a.md").is_err());
}

#[tokio::test]
async fn only_what_was_opened_last_is_kept() {
    let place = tempfile::tempdir().unwrap();
    let (skills, me) = (skills(&place), somebody());
    let first = skills.open(me, "letters.md", LETTERS.into()).await.unwrap();
    for _ in 0..MOST_KEPT {
        skills.open(me, "letters.md", LETTERS.into()).await.unwrap();
    }
    assert!(skills.package(me, first.id).is_err());
    assert_eq!(skills.all().len(), MOST_KEPT);
}

/// Goes to the internet, so only `cargo test -p hub-skills -- --ignored` runs it.
#[tokio::test]
#[ignore]
async fn one_file_of_a_large_repository_is_fetched_alone() {
    let place = tempfile::tempdir().unwrap();
    let (skills, me) = (skills(&place), somebody());
    for (link, words) in [
        ("https://github.com/anthropics/claude-cookbooks/blob/main/CLAUDE.md", "Cookbooks"),
        // It says only where the others are.
        ("https://github.com/modelcontextprotocol/python-sdk/blob/main/CLAUDE.md", "uv"),
    ] {
        let package = skills.look(me, link).await.unwrap().package.unwrap();
        println!("{package:#?}");
        assert!(package.instructions[0].text.contains(words), "{link}");
        assert_eq!(package.link.as_deref(), Some(&*link.replace("/blob/", "/tree/")));
    }
}

/// Goes to the internet, so only `cargo test -p hub-skills -- --ignored` runs it.
#[tokio::test]
#[ignore]
async fn the_known_collections_are_there() {
    let place = tempfile::tempdir().unwrap();
    let (skills, me) = (skills(&place), somebody());
    for lead in skills.look(me, "").await.unwrap().leads {
        let package = skills.look(me, &lead.link).await.unwrap().package.unwrap();
        println!("{}: {} skills, left out: {:#?}", lead.link, package.skills.len(), package.left_out);
        assert!(!package.skills.is_empty(), "{}", lead.link);
    }
    let found = skills.look(me, "pdf").await.unwrap().leads;
    assert!(found.iter().any(|lead| lead.name == "Pdf"), "{found:?}");
}

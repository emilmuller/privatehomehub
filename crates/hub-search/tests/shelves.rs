//! Puts things on real shelves and looks for them.

use std::{fs, path::Path};

use hub_search::{Hit, Key, Model, Part, Question, Result, Shelf, Thing, search};
use jiff::Timestamp;
use uuid::Uuid;

fn thing(id: u128, title: &str, text: &str) -> Thing {
    Thing {
        key: Key::new("notes", Uuid::from_u128(id)),
        version: 1,
        kind: "note".into(),
        title: title.into(),
        within: "Our house".into(),
        parts: vec![text.to_owned().into()],
        at: None,
        labels: Vec::new(),
        with: Vec::new(),
    }
}

fn find(shelves: &[&Shelf], text: &str) -> Vec<Hit> {
    search(shelves, &Question { text, most: 10, ..Question::default() }, &[]).unwrap().hits
}

fn titles(hits: &[Hit]) -> Vec<&str> {
    hits.iter().map(|hit| hit.title.as_str()).collect()
}

fn some() -> Vec<Thing> {
    vec![
        thing(1, "Oppvaskmaskinen", "Fem års garanti fra 14. mars 2025. Kjøpt hos Elkjøp."),
        thing(2, "Tannlege Leo", "Sentrum tannklinikk klokken halv ni."),
        thing(3, "Boiler", "The plumber looked at the boiler and changed a valve."),
        thing(4, "Handleliste", "Melk, brød, ost og epler."),
        thing(5, "Hytta", "Nøkkelen til skiboden henger ved ytterdøra."),
    ]
}

#[test]
fn finds_words_in_all_their_forms() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    shelf.change(&some(), &[]).unwrap();
    for (question, title) in [
        ("garanti", "Oppvaskmaskinen"),
        ("vaskmaskin garantien", "Oppvaskmaskinen"),
        ("når er tannlegen", "Tannlege Leo"),
        ("tanlege leo", "Tannlege Leo"),
        ("boilers", "Boiler"),
        ("BRØD", "Handleliste"),
        ("skibod", "Hytta"),
    ] {
        assert_eq!(titles(&find(&[&shelf], question)).first(), Some(&title), "{question}");
    }
    assert!(find(&[&shelf], "fotballsko").is_empty());
    assert!(find(&[&shelf], "").is_empty());

    let typing = Question { text: "hand", most: 10, is_typing: true, ..Question::default() };
    assert_eq!(titles(&search(&[&shelf], &typing, &[]).unwrap().hits), ["Handleliste"]);

    let hit = &find(&[&shelf], "garanti")[0];
    assert_eq!(&hit.part.text[hit.marks[0].clone()], "garanti");
}

#[test]
fn what_changes_is_found_as_it_is_now() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    shelf.change(&some(), &[]).unwrap();
    let mut changed = thing(4, "Handleliste", "Melk og kaffe.");
    changed.version = 2;
    shelf.change(&[changed], &[Key::new("notes", Uuid::from_u128(5))]).unwrap();
    assert!(find(&[&shelf], "epler").is_empty());
    assert_eq!(find(&[&shelf], "kaffe").len(), 1);
    assert!(find(&[&shelf], "skiboden").is_empty());
    let known = shelf.known("notes").unwrap();
    assert_eq!((known.len(), known[&Uuid::from_u128(4)], shelf.count().unwrap()), (4, 2, 4));
    assert!(shelf.known("note").unwrap().is_empty());

    drop(shelf);
    let shelf = Shelf::open(folder.path()).unwrap();
    assert_eq!(find(&[&shelf], "kaffe").len(), 1);
    assert_eq!(shelf.known("notes").unwrap().len(), 4);
}

/// Whether these bytes are anywhere in the folder.
fn is_on_disk(folder: &Path, bytes: &[u8]) -> bool {
    fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).any(|path| {
        if path.is_dir() {
            return is_on_disk(&path, bytes);
        }
        fs::read(&path).is_ok_and(|all| all.windows(bytes.len()).any(|some| some == bytes))
    })
}

#[test]
fn what_is_taken_away_leaves_the_disk() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let secret = "qzjxkvwp";
    shelf.change(&some(), &[]).unwrap();
    shelf.change(&[thing(9, "Gave", &format!("En {secret} til mamma"))], &[]).unwrap();
    assert!(is_on_disk(folder.path(), secret.as_bytes()));
    shelf.change(&[], &[Key::new("notes", Uuid::from_u128(9))]).unwrap();
    shelf.tidy().unwrap();
    assert!(!is_on_disk(folder.path(), secret.as_bytes()));
    assert_eq!(find(&[&shelf], "garanti").len(), 1);

    // Many small changes are put together in the background, and that may still be going on.
    for round in 0..4 {
        let id = |n: u128| 1000 * (round + 1) + n;
        for n in 0..24 {
            let text = if n % 2 == 0 { secret } else { "dagligdags" };
            let filler = "noe helt annet står her ".repeat(200);
            shelf.change(&[thing(id(n), "Notat", &format!("{text} {n} {filler}"))], &[]).unwrap();
        }
        let gone: Vec<_> = (0..24).step_by(2).map(|n| Key::new("notes", Uuid::from_u128(id(n)))).collect();
        shelf.change(&[], &gone).unwrap();
        shelf.tidy().unwrap();
        assert!(!is_on_disk(folder.path(), secret.as_bytes()));
    }
}

#[test]
fn shelves_that_are_not_searched_leave_no_trace() {
    let (home, bob, alice) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let open = |folder: &tempfile::TempDir| Shelf::open(folder.path()).unwrap();
    let (home, bob, alice) = (open(&home), open(&bob), open(&alice));
    home.change(&some(), &[]).unwrap();
    bob.change(&[thing(20, "Gave til Alice", "Et armbånd og epler")], &[]).unwrap();

    let before = find(&[&home, &alice], "epler gave");
    let bobs = find(&[&home, &bob], "epler gave");
    assert_eq!((bobs[0].shelf, bobs[0].title.as_str()), (1, "Gave til Alice"));
    let many: Vec<_> = (100..200).map(|n| thing(n, "Gave", "epler epler")).collect();
    bob.change(&many, &[]).unwrap();
    // Not even the numbers may tell that somebody else has a hundred presents.
    assert_eq!(find(&[&home, &alice], "epler gave"), before);
}

/// Understands three things in two languages.
struct Pretend(&'static str);

impl Model for Pretend {
    fn name(&self) -> &str {
        self.0
    }

    fn read(&self, texts: &[&str], _: bool) -> Result<Vec<Vec<f32>>> {
        let notions = [["dentist", "tannlege"], ["warranty", "garanti"], ["water", "boiler"]];
        let read = |text: &&str| {
            let text = text.to_lowercase();
            // Everything else goes one way that no question goes.
            let mut all: Vec<f32> = (0..64).map(|n| if n < 60 { 0.0 } else { 0.1 }).collect();
            for (n, words) in notions.iter().enumerate() {
                if words.iter().any(|word| text.contains(word)) {
                    all[n * 20..n * 20 + 20]
                        .iter_mut()
                        .enumerate()
                        .for_each(|(n, x)| *x = if n % 3 == 0 { 1.0 } else { -1.0 });
                }
            }
            all
        };
        Ok(texts.iter().map(read).collect())
    }
}

#[test]
fn meanings_find_what_words_do_not() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    shelf.change(&some(), &[]).unwrap();
    let model = Pretend("first");
    let question = |text| Question { text, most: 10, ..Question::default() };
    assert!(search(&[&shelf], &question("dentist"), &[&model]).unwrap().hits.is_empty());
    assert_eq!(shelf.read_some(&model).unwrap(), 0);
    let hits = search(&[&shelf], &question("dentist"), &[&model]).unwrap().hits;
    assert_eq!(titles(&hits), ["Tannlege Leo"]);
    assert!(hits[0].words < 0.1 && hits[0].meaning > 0.8);

    // Another model reads everything again. Until it is done, the first one answers, and somebody can go back to it.
    let many: Vec<_> = (100..140).map(|n| thing(n, "Notat", &format!("Nummer {n}"))).collect();
    shelf.change(&many, &[]).unwrap();
    while shelf.read_some(&model).unwrap() > 0 {}
    let second = Pretend("second");
    assert!(shelf.read_some(&second).unwrap() > 0);
    assert_eq!(shelf.model().unwrap().as_deref(), Some("first"));
    assert_eq!(
        titles(&search(&[&shelf], &question("warranty"), &[&second, &model]).unwrap().hits),
        ["Oppvaskmaskinen"]
    );
    assert_eq!(shelf.read_some(&model).unwrap(), 0);
    while shelf.read_some(&second).unwrap() > 0 {}
    let model = second;
    assert_eq!(shelf.model().unwrap().as_deref(), Some("second"));
    assert_eq!(titles(&search(&[&shelf], &question("warranty"), &[&model]).unwrap().hits), ["Oppvaskmaskinen"]);

    // What did not change is not read again, and what is gone is forgotten.
    shelf.change(&some(), &[]).unwrap();
    assert_eq!(shelf.waiting().unwrap(), 0);
    shelf.change(&[], &[Key::new("notes", Uuid::from_u128(1))]).unwrap();
    shelf.tidy().unwrap();
    assert!(search(&[&shelf], &question("warranty"), &[&model]).unwrap().hits.is_empty());
}

#[test]
fn what_says_nothing_is_only_found_by_its_words() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let photo = |id, text: &str, only_words| Thing {
        parts: vec![Part { only_words, text: text.into(), ..Part::default() }],
        ..thing(id, "Photo", "")
    };
    shelf.change(&[photo(1, "Boiler room", false), photo(2, "Boiler street", true), photo(3, "", true)], &[]).unwrap();
    assert_eq!(shelf.waiting().unwrap(), 1);
    let model = Pretend("first");
    assert_eq!(shelf.read_some(&model).unwrap(), 0);
    let texts = |text| -> Vec<String> {
        let question = Question { text, most: 10, ..Question::default() };
        search(&[&shelf], &question, &[&model]).unwrap().hits.into_iter().map(|hit| hit.part.text).collect()
    };
    assert_eq!(texts("water"), ["Boiler room"]);
    assert_eq!(texts("street"), ["Boiler street"]);
    assert_eq!(shelf.count().unwrap(), 3);
}

#[test]
fn kinds_and_times_limit_what_is_found() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let day = |day: i64| Timestamp::from_second(1_800_000_000 + day * 86_400).unwrap();
    let things: Vec<_> = (0..20)
        .map(|n| Thing {
            at: Some(day(n)),
            labels: if n == 0 { vec!["first".into()] } else { Vec::new() },
            kind: if n % 2 == 0 { "mail" } else { "event" }.into(),
            ..thing(n as u128, &format!("Number {n}"), "About the school trip")
        })
        .collect();
    shelf.change(&things, &[]).unwrap();
    let question = Question {
        text: "school trip",
        kinds: &["mail"],
        from: Some(day(10)),
        until: Some(day(15)),
        most: 10,
        ..Question::default()
    };
    let mut found =
        titles(&search(&[&shelf], &question, &[]).unwrap().hits).into_iter().map(str::to_owned).collect::<Vec<_>>();
    found.sort();
    assert_eq!(found, ["Number 10", "Number 12", "Number 14"]);
    let newest = Question { text: "", ..question };
    assert_eq!(titles(&search(&[&shelf], &newest, &[]).unwrap().hits), ["Number 14", "Number 12", "Number 10"]);

    // Without some that have a label, and without some that somebody knows.
    let all = |question: Question| {
        let question = Question { text: "school trip", kinds: &["mail"], most: 20, ..question };
        search(&[&shelf], &question, &[]).unwrap().hits
    };
    assert_eq!(all(Question::default()).iter().find(|hit| hit.title == "Number 0").unwrap().labels, ["first"]);
    let except = [things[2].key.clone()];
    let some = all(Question { without: &["first"], except: &except, ..Question::default() });
    assert_eq!(some.len(), 8);
    assert!(!titles(&some).iter().any(|title| ["Number 0", "Number 2"].contains(title)));
}

#[test]
fn parts_of_the_hub_can_be_left_out() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let sources = ["mail", "mails", "wiki", "wiki0", "a"];
    let from = |(n, source): (usize, &&'static str)| Thing {
        key: Key::new(*source, Uuid::from_u128(n as u128)),
        at: Some(Timestamp::UNIX_EPOCH),
        ..thing(n as u128, source, "About the school trip")
    };
    shelf.change(&sources.iter().enumerate().map(from).collect::<Vec<_>>(), &[]).unwrap();
    for text in ["school trip", ""] {
        let question = Question {
            text,
            without_sources: &["wiki", "mail"],
            from: Some(Timestamp::UNIX_EPOCH),
            most: 10,
            ..Question::default()
        };
        let hits = search(&[&shelf], &question, &[]).unwrap().hits;
        let mut left = titles(&hits);
        left.sort_unstable();
        assert_eq!(left, ["a", "mails", "wiki0"], "{text}");
    }
}

#[test]
fn what_it_has_to_do_with_limits_what_is_found() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let [anna, leo, album] = [101, 102, 103].map(Uuid::from_u128);
    let photo =
        |id: u128, title: &str, with: &[Uuid]| Thing { with: with.to_vec(), ..thing(id, title, "Beach in Italy") };
    let things = [
        photo(1, "Both", &[anna, leo]),
        photo(2, "Anna", &[anna, album]),
        photo(3, "Leo", &[leo]),
        thing(103, "Italy", "The album"),
    ];
    shelf.change(&things, &[]).unwrap();
    let find = |text: &str, with: &[Vec<Uuid>]| {
        let hits = search(&[&shelf], &Question { text, with, most: 10, ..Question::default() }, &[]).unwrap().hits;
        let mut titles: Vec<String> = hits.into_iter().map(|hit| hit.title).collect();
        titles.sort();
        titles
    };
    assert_eq!(find("beach", &[vec![anna], vec![leo]]), ["Both"]);
    assert_eq!(find("", &[vec![anna]]), ["Anna", "Both"]);
    assert_eq!(find("beach", &[vec![leo, album]]), ["Anna", "Both", "Leo"]);
    // The album is with itself, too.
    assert_eq!(find("italy", &[vec![album]]), ["Anna", "Italy"]);
    // What somebody else found who looks at pictures has to be like that as well.
    let suggested = [2, 3].map(|id| (0, Key::new("notes", Uuid::from_u128(id)), 0.9));
    let question =
        Question { text: "sunset", with: &[vec![anna]], suggested: &suggested, most: 10, ..Question::default() };
    assert_eq!(titles(&search(&[&shelf], &question, &[]).unwrap().hits), ["Anna"]);
}

#[test]
fn the_newest_can_come_first() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let day = |day: u128| Timestamp::from_second(1_700_000_000 + day as i64 * 86_400).ok();
    let mut things: Vec<Thing> = (0..600)
        .map(|n| Thing { at: day(n), ..thing(n, &format!("Bill {n}"), "The invoice from Telenor for your phone") })
        .collect();
    // Shorter, so its words count for more, and older.
    things.push(Thing { at: day(0), ..thing(1000, "Telenor invoice", "Telenor invoice") });
    things.push(Thing { at: day(900), ..thing(1001, "Lunch", "Somebody from Telenor comes to visit") });
    shelf.change(&things, &[]).unwrap();
    let find = |text: &str, is_newest_first: bool| {
        let question = Question { text, most: 3, is_newest_first, ..Question::default() };
        let hits = search(&[&shelf], &question, &[]).unwrap().hits;
        hits.into_iter().map(|hit| hit.title).collect::<Vec<_>>()
    };
    assert_eq!(find("invoice from telenor", false)[0], "Telenor invoice");
    assert_eq!(find("invoice from telenor", true), ["Bill 599", "Bill 598", "Bill 597"]);
    assert_eq!(find("visit", true), ["Lunch"]);
}

#[test]
fn hits_come_in_pages() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let things: Vec<_> = (0..25).map(|n| thing(n, "Epler", &format!("Kurv nummer {n}"))).collect();
    shelf.change(&things, &[]).unwrap();
    let page =
        |skip| search(&[&shelf], &Question { text: "epler", skip, most: 10, ..Question::default() }, &[]).unwrap();
    let pages = [page(0), page(10), page(20)];
    assert_eq!(pages.each_ref().map(|page| (page.hits.len(), page.total)), [(10, 25), (10, 25), (5, 25)]);
    let all: std::collections::BTreeSet<_> = pages.iter().flat_map(|page| &page.hits).map(|hit| hit.key.id).collect();
    assert_eq!(all.len(), 25);
}

#[test]
fn others_can_suggest_something() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    shelf.change(&some(), &[]).unwrap();
    let suggested = [(0, Key::new("notes", Uuid::from_u128(5)), 0.8), (0, Key::new("notes", Uuid::from_u128(77)), 0.9)];
    let question = Question { text: "a red cabin in the snow", suggested: &suggested, most: 5, ..Question::default() };
    assert_eq!(titles(&search(&[&shelf], &question, &[]).unwrap().hits), ["Hytta"]);
    let question = Question { kinds: &["photo"], ..question };
    assert!(search(&[&shelf], &question, &[]).unwrap().hits.is_empty());
}

#[test]
fn an_album_does_not_hide_everything_else() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let photo = |n: u128, title: &str, text: &str| Thing { within: "Road trip".into(), ..thing(n, title, text) };
    let mut things: Vec<Thing> = (10..60).map(|n| photo(n, &format!("IMG_{n}.jpg"), "a car on a road")).collect();
    things.push(thing(1, "Road trip", "50 photos"));
    things.push(thing(2, "Packing list", "What to bring on the road trip in July"));
    things.push(photo(3, "The map of the trip.jpg", "a map with our road trip"));
    shelf.change(&things, &[]).unwrap();
    let find = |skip, most| {
        search(&[&shelf], &Question { text: "road trip", most, skip, ..Question::default() }, &[]).unwrap()
    };
    let hits = find(0, 10);
    assert_eq!(hits.total, 53);
    let found = titles(&hits.hits);
    assert_eq!(found[0], "Road trip");
    assert!(found[..6].contains(&"Packing list") && found[..6].contains(&"The map of the trip.jpg"), "{found:?}");
    // All of them are still there, each once.
    let mut all: Vec<String> = (0..6).flat_map(|page| find(page * 10, 10).hits).map(|hit| hit.title).collect();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 53);
}

#[test]
fn an_exact_name_comes_first() {
    let folder = tempfile::tempdir().unwrap();
    let shelf = Shelf::open(folder.path()).unwrap();
    let scans: Vec<Thing> = (100..160)
        .map(|n| thing(n, &format!("scan{n:04}.txt"), "Agreement no. 121 about the gym. It costs 121 a month."))
        .collect();
    shelf.change(&scans, &[]).unwrap();
    for name in ["scan0121", "scan0121.txt", "Scan0121.TXT"] {
        assert_eq!(titles(&find(&[&shelf], name)).first(), Some(&"scan0121.txt"), "{name}");
    }
    assert_eq!(titles(&find(&[&shelf], "scan0121")), ["scan0121.txt"], "the others are something else");

    // Also when only the others are close in meaning, because nobody has read this one yet.
    let model = Pretend("first");
    let visit = |n: u128| thing(n, &format!("Tannlege {n}"), "Bills and appointments");
    shelf.change(&[visit(4710), visit(4712)], &[]).unwrap();
    while shelf.read_some(&model).unwrap() > 0 {}
    shelf.change(&[visit(4711)], &[]).unwrap();
    let question = Question { text: "tannlege 4711", most: 10, ..Question::default() };
    let hits = search(&[&shelf], &question, &[&model]).unwrap().hits;
    assert_eq!((titles(&hits)[0], hits.len()), ("Tannlege 4711", 3), "{:?}", titles(&hits));
}

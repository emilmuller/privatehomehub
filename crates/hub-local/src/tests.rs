use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use hub_client::protocol::ai::{
    computer::{ChangeKind, CommandState, Surroundings},
    computers::{AllowedFolder, Ask, ComputerCall, Step, Undone},
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tempfile::TempDir;

use tokio::sync::mpsc;
use uuid::Uuid;

use super::{
    commands::{Commands, Happened, Turns},
    tools::Tools,
    *,
};

/// A computer with one chosen folder, called `mine`.
struct Computer {
    place: TempDir,
    folder: PathBuf,
    tools: Tools,
    told: mpsc::UnboundedReceiver<Happened>,
}

fn runner(place: &Path) -> Arc<Runner> {
    Arc::new(Runner::new(place.join("tools"), place.join("commands")))
}

fn computer() -> Computer {
    let place = tempfile::tempdir().unwrap();
    let folder = place.path().join("mine");
    std::fs::create_dir(&folder).unwrap();
    let folders = Folders::open(place.path().join("config/folders.json"), Uuid::now_v7());
    folders.choose(&folder).unwrap();
    let history = History::open(&place.path().join("config/history.redb")).unwrap();
    let (tell, told) = mpsc::unbounded_channel();
    let tools = Tools {
        folders: Arc::new(folders),
        history: Some(Arc::new(history)),
        commands: Commands::new(tell, None, Arc::new(Turns::new(1))),
        pages: Pages::new(place.path().join("browser")),
        python: Arc::new(Python::new(place.path().join("python"))),
        runner: runner(place.path()),
        desks: Mutex::default(),
    };
    Computer { place, folder, tools, told }
}

impl Computer {
    async fn step(&self, call: &str, name: &str, input: Value) -> Outcome {
        self.step_of(Uuid::now_v7(), call, name, input).await
    }

    async fn step_of(&self, answer: Uuid, call: &str, name: &str, input: Value) -> Outcome {
        let folder = self.folder.to_str().unwrap().to_owned();
        let in_sandbox = name == "run_python" && hub_sandbox::is_possible();
        let (id, conversation, call, name) = (Uuid::now_v7(), Uuid::nil(), call.into(), name.into());
        self.tools
            .perform(ComputerCall {
                id,
                conversation,
                call,
                answer,
                folder,
                in_sandbox,
                elsewhere: None,
                others: vec![],
                heavy: None,
                name,
                input,
            })
            .await
    }

    /// Something in a folder that the person has allowed for it.
    async fn does_elsewhere(&self, call: &str, folder: &Path, name: &str, input: Value) -> Outcome {
        let call = ComputerCall {
            id: Uuid::now_v7(),
            conversation: Uuid::nil(),
            call: call.into(),
            answer: Uuid::nil(),
            folder: self.folder.to_string_lossy().into_owned(),
            in_sandbox: false,
            elsewhere: Some(folder.to_string_lossy().into_owned()),
            others: vec![],
            heavy: None,
            name: name.into(),
            input,
        };
        self.tools.perform(call).await
    }

    async fn does(&self, name: &str, input: Value) -> Result<String, String> {
        let result = self.step("", name, input).await?;
        if result.failed { Err(result.output) } else { Ok(result.output) }
    }

    async fn edit(&self, path: &str, change: Value) -> Result<String, String> {
        self.edit_in(Uuid::now_v7(), path, change).await
    }

    /// The AI writes all calls of an answer before it sees what comes of them.
    async fn edit_in(&self, answer: Uuid, path: &str, mut change: Value) -> Result<String, String> {
        change["path"] = path.into();
        self.step_of(answer, "", "edit_file", change).await.map(|result| result.output)
    }

    fn put(&self, path: &str, text: &str) {
        let file = self.folder.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn text(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.folder.join(path)).ok()
    }

    fn undo(&self, calls: &[&str], again: bool, anyway: bool) -> Undone {
        let step = |call: &&str| Step { conversation: Uuid::nil(), call: (*call).into() };
        let steps: Vec<Step> = calls.iter().map(step).collect();
        self.tools.history.as_ref().unwrap().undo(&self.folder, &steps, again, anyway).unwrap()
    }
}

/// Whatever the hub says that somebody has allowed: the computer itself keeps those who borrow it to their own place.
#[tokio::test]
async fn whoever_borrows_a_computer_gets_nowhere_else_with_a_yes() {
    let mut here = computer();
    here.put("a.md", "one\n");
    let space = here.place.path().join("people/anna/files");
    let theirs = space.join("Poster");
    std::fs::create_dir_all(&theirs).unwrap();
    let file = here.place.path().join("people/anna/folders.json");
    let folders = Folders::of_somebody_else(file, Uuid::now_v7(), space);
    folders.choose(&theirs).unwrap();
    here.tools.folders = Arc::new(folders);
    let owners = std::mem::replace(&mut here.folder, theirs);

    let written = json!({ "path": "b.md", "text": "two\n" });
    here.does("write_file", written).await.unwrap();
    let path = owners.join("a.md");
    for (name, input) in [
        ("read_file", json!({ "path": path })),
        ("list_files", json!({ "path": owners })),
        ("write_file", json!({ "path": path, "text": "three\n" })),
    ] {
        let refused = here.does_elsewhere("1", &owners, name, input).await.unwrap_err();
        assert!(refused.contains("belongs to someone else"), "{refused}");
    }
    let folder = here.folder.to_string_lossy().into_owned();
    let call = ComputerCall {
        id: Uuid::now_v7(),
        conversation: Uuid::nil(),
        call: String::new(),
        answer: Uuid::nil(),
        folder,
        in_sandbox: false,
        elsewhere: None,
        others: vec![],
        heavy: None,
        name: "run_command".into(),
        input: json!({ "command": "echo hello", "description": "Say hello" }),
    };
    let others = vec![AllowedFolder { folder: owners.to_string_lossy().into_owned(), can_change: false }];
    let with_others = ComputerCall { in_sandbox: true, others, ..call.clone() };
    let refused = here.tools.perform(with_others).await.unwrap_err();
    assert!(refused.contains("your own folder"), "{refused}");
    let refused = here.tools.perform(call).await.unwrap_err();
    assert!(refused.contains("only run in the sandbox"), "{refused}");
    let step = Step { conversation: Uuid::nil(), call: "1".into() };
    let folder = owners.to_string_lossy().into_owned();
    let undo = Ask::Undo { folder, steps: vec![step], again: false, anyway: false };
    assert!(here.tools.answer(undo, true).await.is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "one\n");
}

/// One change, with `first` and `last` as the file says it.
fn lines(from: usize, to: usize, first: &str, last: &str, text: &str) -> Value {
    json!({ "from": from, "to": to, "first": first, "last": last, "text": text })
}

fn in_bash() -> bool {
    cfg!(unix) || hub_shell::shell_name() == "Git Bash"
}

#[tokio::test]
async fn it_works_in_chosen_folders_and_nowhere_else() {
    let here = computer();
    std::fs::write(here.place.path().join("secret.txt"), "secret").unwrap();
    // Somebody else on the same computer has not chosen it.
    let (tell, _told) = mpsc::unbounded_channel();
    let other = Folders::open(here.place.path().join("config/folders.json"), Uuid::now_v7());
    let other = Tools {
        folders: Arc::new(other),
        history: None,
        commands: Commands::new(tell, None, Arc::new(Turns::new(1))),
        pages: Pages::new(here.place.path().join("other")),
        python: Arc::new(Python::new(here.place.path().join("python"))),
        runner: runner(here.place.path()),
        desks: Mutex::default(),
    };
    let call = ComputerCall {
        id: Uuid::nil(),
        conversation: Uuid::nil(),
        call: String::new(),
        answer: Uuid::nil(),
        folder: here.folder.to_str().unwrap().into(),
        in_sandbox: false,
        elsewhere: None,
        others: vec![],
        heavy: None,
        name: "list_files".into(),
        input: json!({}),
    };
    assert!(other.perform(call).await.unwrap_err().contains("hasn't selected this folder"));

    here.put("notes/a.md", "one\n");
    let secret = here.place.path().join("secret.txt");
    for path in ["../secret.txt", "notes/../../secret.txt", secret.to_str().unwrap()] {
        let refused = here.does("read_file", json!({ "path": path })).await.unwrap_err();
        assert!(refused.contains("outside"), "{refused}");
    }
    let hook = json!({ "path": ".git/hooks/pre-commit", "text": "x" });
    assert!(here.does("write_file", hook).await.unwrap_err().contains("git"));

    // Somebody may choose a folder with a whole hub in it.
    here.put("apps/server/secrets/identity", "secret of the hub");
    let list = here.does("list_files", json!({ "depth": 9 })).await.unwrap();
    assert!(list.contains("apps/") && !list.contains("server"), "{list}");
    assert_eq!(here.does("search_files", json!({ "pattern": "of the hub" })).await.unwrap(), "No results");
    let path = json!({ "path": "apps/server/secrets/identity" });
    assert!(here.does("read_file", path).await.unwrap_err().contains("hub itself"));
    let new = json!({ "path": "apps/server/new", "text": "x" });
    assert!(here.does("write_file", new).await.unwrap_err().contains("hub itself"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(here.place.path(), here.folder.join("out")).unwrap();
        std::os::unix::fs::symlink(here.place.path().join("new"), here.folder.join("dangling")).unwrap();
        assert!(here.does("read_file", json!({ "path": "out/secret.txt" })).await.is_err());
        let write = json!({ "path": "dangling", "text": "x" });
        assert!(here.does("write_file", write).await.is_err() && !here.place.path().join("new").exists());
    }
}

#[tokio::test]
async fn it_finds_its_way_around() {
    let here = computer();
    here.put("notes/a.md", "one\ntwo\nthree\nfour\ntwo and a half\n");
    here.put("src/deep/b.rs", "let two = 1 + 1; // (two\n");
    here.put(".gitignore", "target\n");
    here.put("target/two", "two");
    here.put("node_modules/two/index.js", "two");
    let list = here.does("list_files", json!({ "depth": 2 })).await.unwrap();
    assert_eq!(list, ".gitignore (7 bytes)\nnotes/\nnotes/a.md (34 bytes)\nsrc/\nsrc/deep/");
    assert_eq!(here.does("list_files", json!({ "files": "*.rs" })).await.unwrap(), "src/deep/b.rs (25 bytes)");
    let none = here.does("list_files", json!({ "files": "src/*.rs" })).await.unwrap();
    assert_eq!(none, "No file matches src/*.rs");

    let found = here.does("search_files", json!({ "pattern": "(?i)T(wo|hree)$" })).await.unwrap();
    assert_eq!(found, "notes/a.md\n2: two\n3: three\n\nsrc/deep/b.rs\n1: let two = 1 + 1; // (two");
    let around = json!({ "pattern": "^two", "path": "notes", "around": 1 });
    let around = here.does("search_files", around).await.unwrap();
    assert_eq!(around, "notes/a.md\n1- one\n2: two\n3- three\n4- four\n5: two and a half");
    let names = here.does("search_files", json!({ "pattern": "two", "only_names": true })).await.unwrap();
    assert_eq!(names, "notes/a.md (2)\nsrc/deep/b.rs (1)");
    let as_it_is = here.does("search_files", json!({ "pattern": "(two" })).await.unwrap();
    assert!(as_it_is.contains("isn't a valid regular expression") && as_it_is.contains("b.rs"), "{as_it_is}");
    let over_lines = here.does("search_files", json!({ "pattern": "two\\nthree" })).await.unwrap();
    assert_eq!(over_lines, "notes/a.md\n2: two\n3: three");

    let missing = here.does("read_file", json!({ "path": "notes/A.txt" })).await.unwrap_err();
    assert_eq!(missing, "There is no notes/A.txt. The same folder has a.md");
}

#[tokio::test]
async fn steps_at_a_file_bring_the_rules_for_it() {
    let here = computer();
    here.put("AGENTS.md", "For everything");
    here.put("app/AGENTS.md", "Only tabs here");
    for (name, input) in
        [("write_file", json!({ "path": "app/a.txt", "text": "a" })), ("read_file", json!({ "path": "app/a.txt" }))]
    {
        let result = here.step("", name, input).await.unwrap();
        let rules: Vec<_> = result.rules.iter().map(|rules| (&*rules.path, &*rules.text)).collect();
        assert_eq!(rules, [("app/AGENTS.md", "Only tabs here")], "{name}");
    }
    here.put("b.txt", "b");
    assert_eq!(here.step("", "read_file", json!({ "path": "b.txt" })).await.unwrap().rules, []);
}

#[tokio::test]
async fn it_reads_long_files_in_parts() {
    let here = computer();
    here.put("app/long.txt", &(1..=9000).map(|line| format!("line {line}\n")).collect::<String>());
    let first = here.does("read_file", json!({ "path": "app/long.txt" })).await.unwrap();
    assert!(first.starts_with("1\tline 1\n2\t") && first.len() < 30_000, "{}", first.len());
    let next: usize =
        first.split("Continue with from_line ").nth(1).unwrap().split(']').next().unwrap().parse().unwrap();
    let second =
        here.does("read_file", json!({ "path": "app/long.txt", "from_line": next, "lines": 1 })).await.unwrap();
    assert!(second.starts_with(&format!("{next}\tline {next}\n[")), "{second}");
    assert!(
        here.does("read_file", json!({ "path": "app/long.txt", "from_line": 9001 }))
            .await
            .unwrap_err()
            .contains("9000")
    );

    // A picture is looked at, and not larger than it helps.
    let picture = image::RgbImage::from_pixel(3000, 1000, image::Rgb([200, 30, 30]));
    picture.save(here.folder.join("red.png")).unwrap();
    let seen = here.step("", "read_file", json!({ "path": "red.png" })).await.unwrap();
    assert!(seen.output.contains("3000 × 1000"), "{}", seen.output);
    let data = base64::Engine::decode(&base64::prelude::BASE64_STANDARD, &seen.pictures[0].data).unwrap();
    assert_eq!(image::load_from_memory(&data).unwrap().width(), 1568);
}

#[tokio::test]
async fn it_changes_exactly_the_lines_it_means() {
    let here = computer();
    let old = "fn one() {\n    1\n}\n\nfn two() {\n    2\n}\n\nfn three() {\n    3\n}\n";
    here.put("a.rs", old);
    let mut change = lines(5, 7, "fn two() {", "}", "fn two() -> u8 {\n    let two = 2;\n    two\n}");
    change["path"] = "a.rs".into();
    let done = here.step("", "edit_file", change.clone()).await.unwrap();
    let shown = "3\t}\n4\t\n5\tfn two() -> u8 {\n6\t    let two = 2;\n7\t    two\n8\t}\n9\t\n10\tfn three() {";
    assert_eq!(done.output, format!("Changed. What comes after it moved down by 1.\n{shown}"));
    assert_eq!((done.changes[0].added, done.changes[0].removed), (3, 2));
    // It still counts like before the change.
    here.edit("a.rs", lines(9, 11, "fn three() {", "}", "")).await.unwrap();
    assert_eq!(
        here.text("a.rs").unwrap(),
        "fn one() {\n    1\n}\n\nfn two() -> u8 {\n    let two = 2;\n    two\n}\n\n"
    );
    // The same again finds nothing any more, and shows how it is.
    let gone = here.edit("a.rs", change).await.unwrap_err();
    assert!(gone.contains("Line 5 isn't “fn two() {”") && gone.contains("5\tfn two() -> u8 {"), "{gone}");

    // Off by one.
    here.put("b.rs", old);
    here.edit("b.rs", lines(8, 8, "fn three() {", "", "fn four() {")).await.unwrap();
    assert_eq!(here.text("b.rs").unwrap(), old.replace("three", "four"));
    // The beginning of a line is enough where its number is right, and nowhere else.
    here.edit("b.rs", lines(5, 7, "fn tw", "}", "fn two() {\n    2\n}\n\n")).await.unwrap();
    let short = here.edit("b.rs", lines(9, 9, "fn on", "", "")).await.unwrap_err();
    assert!(short.contains("Line 9 isn't “fn on”"), "{short}");
    here.edit("b.rs", lines(8, 8, "", "", "")).await.unwrap();
    here.put("a.css", "p { margin: 0 }\nh1 { color: red }\n");
    here.edit("a.css", lines(1, 2, "p {", "h1 {", "p { margin: 1em }")).await.unwrap();
    assert_eq!(here.text("a.css").unwrap(), "p { margin: 1em }\n");
    // Only a bracket, and not where it should be.
    let unclear = here.edit("b.rs", lines(4, 4, "}", "", "")).await.unwrap_err();
    assert!(unclear.contains("several places (from line 3, 7, 11)"), "{unclear}");

    // A break at the end means an empty line where there was one, and where nothing else would change.
    here.put("c.rs", "one\n\ntwo\n");
    here.edit("c.rs", lines(1, 2, "one", "", "1\n")).await.unwrap();
    here.edit("c.rs", lines(3, 3, "two", "", "2\n")).await.unwrap();
    assert_eq!(here.text("c.rs").unwrap(), "1\n\n2\n");
    here.edit("c.rs", lines(3, 3, "2", "", "2\n")).await.unwrap();
    assert_eq!(here.text("c.rs").unwrap(), "1\n\n2\n\n");

    // The person changed something in between, after the AI has read it.
    here.does("read_file", json!({ "path": "b.rs" })).await.unwrap();
    here.put("b.rs", &here.text("b.rs").unwrap().replace("    2\n", "    20\n"));
    let stale = here.edit("b.rs", lines(5, 7, "fn two() {", "}", "")).await.unwrap_err();
    assert!(stale.contains("changed since you read them") && stale.contains("6\t    20"), "{stale}");
    here.put("b.rs", &format!("// new\n{}", here.text("b.rs").unwrap()));
    here.edit("b.rs", lines(5, 7, "fn two() {", "}", "")).await.unwrap();
    assert!(!here.text("b.rs").unwrap().contains("20"));
}

#[tokio::test]
async fn an_answer_counts_in_what_was_there_before_it() {
    let here = computer();
    // Every number fits more than one place once the first change has moved the others.
    here.put("a.txt", "a\n}\n}\n}\nb\n}\n}\nc\n");
    for is_known in [false, true] {
        if is_known {
            here.put("a.txt", "a\n}\n}\n}\nb\n}\n}\nc\n");
            here.does("read_file", json!({ "path": "a.txt" })).await.unwrap();
        }
        let answer = Uuid::now_v7();
        here.edit_in(answer, "a.txt", lines(1, 1, "a", "", "a\n}")).await.unwrap();
        here.edit_in(answer, "a.txt", lines(3, 3, "}", "", "x")).await.unwrap();
        here.edit_in(answer, "a.txt", lines(6, 7, "}", "}", "y")).await.unwrap();
        assert_eq!(here.text("a.txt").unwrap(), "a\n}\n}\nx\n}\nb\ny\nc\n");
        // One that does not fit leaves the others alone.
        assert!(here.edit_in(answer, "a.txt", lines(7, 7, "nobody", "", "")).await.is_err());
        let twice = here.edit_in(answer, "a.txt", lines(3, 3, "}", "", "z")).await.unwrap_err();
        assert!(twice.contains("Line 3 has changed since you read it") && twice.contains("4\tx"), "{twice}");
        here.edit_in(answer, "a.txt", lines(8, 8, "c", "", "d")).await.unwrap();
        // The next answer has seen all of it.
        here.edit("a.txt", lines(4, 4, "x", "", "}")).await.unwrap();
        assert_eq!(here.text("a.txt").unwrap(), "a\n}\n}\n}\n}\nb\ny\nd\n");
    }
}

#[tokio::test]
async fn files_stay_the_way_they_are_written() {
    let here = computer();
    here.put("win.txt", "\u{feff}eins\r\nzwei\r\ndrei");
    let read = here.does("read_file", json!({ "path": "win.txt" })).await.unwrap();
    assert_eq!(read, "1\teins\n2\tzwei\n3\tdrei");
    let answer = Uuid::now_v7();
    here.edit_in(answer, "win.txt", lines(1, 1, "eins", "", "1\n1b")).await.unwrap();
    here.edit_in(answer, "win.txt", lines(3, 3, "drei", "", "3")).await.unwrap();
    assert_eq!(here.text("win.txt").unwrap(), "\u{feff}1\r\n1b\r\nzwei\r\n3");
    here.does("write_file", json!({ "path": "win.txt", "text": "all\nnew\n" })).await.unwrap();
    assert_eq!(here.text("win.txt").unwrap(), "all\r\nnew\r\n");
    // Numbers and curly quotation marks come from how it was shown and how models write.
    here.put("c.txt", "say “hi”\nbye\n");
    here.edit("c.txt", lines(1, 2, "1\tsay \"hi\"", "bye", "1\tsay hi\n2\tbye now")).await.unwrap();
    assert_eq!(here.text("c.txt").unwrap(), "say hi\nbye now\n");

    // What it has not read, or not as it is now, is not replaced.
    here.put("other.txt", "important\n");
    let write = json!({ "path": "other.txt", "text": "gone" });
    assert!(here.does("write_file", write.clone()).await.unwrap_err().contains("not read"));
    here.does("read_file", json!({ "path": "other.txt" })).await.unwrap();
    here.put("other.txt", "more important\n");
    assert!(here.does("write_file", write.clone()).await.unwrap_err().contains("has changed"));
    here.does("read_file", json!({ "path": "other.txt" })).await.unwrap();
    here.does("write_file", write).await.unwrap();
}

#[tokio::test]
async fn everything_can_be_undone() {
    let here = computer();
    here.put("a.txt", "one\n");
    here.put("b.txt", "b\n");
    let mut change = lines(1, 1, "one", "", "two");
    change["path"] = "a.txt".into();
    here.step("1", "edit_file", change).await.unwrap();
    here.step("2", "write_file", json!({ "path": "new/c.txt", "text": "c\n" })).await.unwrap();
    let command = if in_bash() {
        "echo three > a.txt; rm b.txt; echo d > d.txt; exit 1"
    } else {
        "Set-Content a.txt three; Remove-Item b.txt; Set-Content d.txt d"
    };
    let done = here.step("3", "run_command", json!({ "command": command })).await.unwrap();
    let kinds: Vec<_> = done.changes.iter().map(|change| (&*change.path, change.kind)).collect();
    use ChangeKind::{Changed, Created, Deleted};
    assert_eq!(kinds, [("a.txt", Changed), ("b.txt", Deleted), ("d.txt", Created)], "{}", done.output);
    assert!(done.output.contains("[Changed: a.txt (+1 −1), b.txt is gone, d.txt is new]"), "{}", done.output);

    // Only the middle one, and back again.
    assert_eq!(here.undo(&["2"], false, false), Undone::Done(vec!["new/c.txt".into()]));
    assert_eq!(here.text("new/c.txt"), None);
    here.undo(&["2"], true, false);
    assert_eq!(here.text("new/c.txt").unwrap(), "c\n");
    // The first one alone would lose what the third did.
    assert_eq!(here.undo(&["1"], false, false), Undone::ChangedSince(vec!["a.txt".into()]));
    assert_eq!(here.text("a.txt").unwrap().trim(), "three");
    let everything = ["a.txt", "b.txt", "d.txt", "new/c.txt"].map(ToOwned::to_owned).to_vec();
    assert_eq!(here.undo(&["1", "2", "3"], false, false), Undone::Done(everything));
    assert_eq!((here.text("a.txt").unwrap(), here.text("b.txt").unwrap()), ("one\n".into(), "b\n".into()));
    assert_eq!((here.text("d.txt"), here.text("new/c.txt")), (None, None));
    // The person went on working in the meantime.
    here.put("a.txt", "mine\n");
    assert_eq!(here.undo(&["1", "2", "3"], true, false), Undone::ChangedSince(vec!["a.txt".into()]));
    here.undo(&["1", "2", "3"], true, true);
    assert_eq!(here.text("a.txt").unwrap().trim(), "three");
}

#[tokio::test]
async fn commands_end_with_everything_they_started() {
    let here = computer();
    let hello = if in_bash() { "echo blåbær" } else { "Write-Output 'blåbær'" };
    assert_eq!(here.does("run_command", json!({ "command": hello })).await.unwrap().trim_end(), "blåbær");
    assert_eq!(here.does("run_command", json!({ "command": "exit 3" })).await.unwrap_err(), "[Exit code 3]");
    let slow = if !in_bash() {
        // The program that starts the slow one is gone long before the time is up.
        let late = "Start-Sleep 4; Set-Content late x";
        let starter = format!("Start-Process powershell -NoNewWindow -ArgumentList '-Command','{late}'");
        format!("'started'; powershell -Command \"{starter}\"; Start-Sleep 9")
    } else {
        "(sleep 2; touch late) & echo started; wait".to_owned()
    };
    let slow = here.does("run_command", json!({ "command": slow, "seconds": 1 })).await.unwrap();
    assert!(slow.starts_with("started") && slow.contains("in the background as command 3"), "{slow}");
    assert!(here.does("stop_command", json!({ "number": 3 })).await.unwrap().contains("Stopped"));
    // Whoever stops waiting stops it as well.
    let command = if in_bash() { "sleep 2; touch late" } else { "Start-Sleep 4; Set-Content late x" };
    let waiting = here.does("run_command", json!({ "command": command }));
    assert!(tokio::time::timeout(Duration::from_millis(500), waiting).await.is_err());
    tokio::time::sleep(Duration::from_secs(if in_bash() { 3 } else { 5 })).await;
    assert_eq!(here.text("late"), None);
}

/// Programs of Windows write in other letters than everybody else, unless they are asked not to.
#[cfg(windows)]
#[tokio::test]
async fn letters_from_windows_are_right() {
    let here = computer();
    let power_shell = "powershell -NoProfile -Command \"Write-Output 'blåbær'\"";
    let cmd = if in_bash() { "cmd //c 'echo blåbær'" } else { "cmd /c 'echo blåbær'" };
    for command in [power_shell, cmd] {
        let printed = here.does("run_command", json!({ "command": command })).await.unwrap();
        assert_eq!(printed.trim_end(), "blåbær", "{command}");
    }
}

#[tokio::test]
async fn it_works_with_what_runs_in_the_background() {
    if !in_bash() {
        return;
    }
    let mut here = computer();
    let command = "echo ready; while read line; do echo got $line; done; echo bye; exit 4";
    let started = here.does("run_command", json!({ "command": command, "background": true })).await.unwrap();
    assert!(started.starts_with("ready\n[Still running in the background as command 1"), "{started}");
    let typed = here.does("look_at_command", json!({ "number": 1, "type_in": "hello\n" })).await.unwrap();
    assert!(typed.starts_with("got hello\n[Running for"), "{typed}");
    let quiet = here.does("look_at_command", json!({ "number": 1 })).await.unwrap();
    assert!(quiet.starts_with("No new output"), "{quiet}");
    let all = here.does("look_at_command", json!({ "number": 1, "find": "e" })).await.unwrap();
    assert!(all.starts_with("1\tready\n2\tgot hello\n"), "{all}");
    let unknown = here.does("look_at_command", json!({ "number": 7 })).await.unwrap_err();
    assert!(unknown.contains("only 1 (`echo ready"), "{unknown}");

    // The AI hears about the end without asking, and people could watch all the time.
    let end = here.does("run_command", json!({ "command": "echo go; sleep 3; echo done; exit 4", "background": true }));
    end.await.unwrap();
    let mut seen = Vec::new();
    let news = loop {
        match tokio::time::timeout(Duration::from_secs(5), here.told.recv()).await.unwrap().unwrap() {
            Happened::Now(now, _) => seen.push((now.number, now.state, now.printed)),
            Happened::News(_, news) => break news,
            Happened::Over => {}
        }
    };
    assert!(news.now && news.text.contains("Command 2") && news.text.contains("ended. Exit code 4"), "{}", news.text);
    assert!(news.text.ends_with("done"), "{}", news.text);
    assert!(seen.contains(&(1, CommandState::Running, "ready\n".into())), "{seen:?}");
    assert!(seen.contains(&(2, CommandState::Ended { code: Some(4) }, "go\ndone\n".into())), "{seen:?}");

    here.tools.commands.stop_for_the_person(Uuid::nil(), 1);
    let news = loop {
        if let Happened::News(_, news) = here.told.recv().await.unwrap() {
            break news;
        }
    };
    assert!(!news.now && news.text.starts_with("The person has stopped command 1"));
}

#[tokio::test]
async fn it_hears_about_the_lines_it_listens_for() {
    if !in_bash() {
        return;
    }
    let mut here = computer();
    let news = async |here: &mut Computer| loop {
        if let Happened::News(_, news) =
            tokio::time::timeout(Duration::from_secs(8), here.told.recv()).await.unwrap().unwrap()
        {
            break news;
        }
    };
    let command = "echo an old error; for n in 1 2 3; do sleep 2.5; echo Error $n; echo tea $n; done; sleep 30";
    let run = |listen_for: &str| json!({ "command": command, "background": true, "listen_for": listen_for });
    let wrong = here.does("run_command", run("(")).await.unwrap_err();
    assert!(wrong.contains("`listen_for` can't be read"), "{wrong}");
    let started = here.does("run_command", run("(?i)error|ready")).await.unwrap();
    assert!(started.contains("as command 1") && started.contains("about new lines that fit"), "{started}");
    let heard = news(&mut here).await;
    assert!(heard.now, "it does not wait for the next time");
    assert_eq!(heard.text, format!("New output of command 1 (`{command}`):\nError 1"));

    // It can also begin with that later, or listen for something else.
    let now = here.does("look_at_command", json!({ "number": 1, "listen_for": "^tea" })).await.unwrap();
    assert!(now.starts_with("Error 1\ntea 1\n") && now.contains("You will be told about new lines that fit"), "{now}");
    assert_eq!(news(&mut here).await.text, format!("New output of command 1 (`{command}`):\ntea 2"));
    let now = here.does("look_at_command", json!({ "number": 1, "listen_for": "" })).await.unwrap();
    assert!(now.contains("You won't be told"), "{now}");
    tokio::time::sleep(Duration::from_secs(3)).await;
    here.does("stop_command", json!({ "number": 1 })).await.unwrap();
    while let Ok(happened) = here.told.try_recv() {
        assert!(!matches!(happened, Happened::News(..)), "nobody listens any more");
    }
}

#[tokio::test]
async fn it_looks_around() {
    let here = computer();
    here.put("AGENTS.md", "Be kind");
    let ask = Ask::LookAround { conversation: Uuid::nil(), folder: here.folder.to_str().unwrap().into() };
    let known: Surroundings = serde_json::from_value(here.tools.answer(ask, false).await.unwrap()).unwrap();
    assert!(known.system.contains("Commands run in") && known.files == ["AGENTS.md"], "{known:?}");
    assert_eq!(known.rules[0].text, "Be kind");
}

#[tokio::test]
async fn it_sees_what_it_makes() {
    if !hub_browser::Browsers::is_there() {
        return;
    }
    let here = computer();
    let write = async |path: &str, text: &str| {
        here.step("", "write_file", json!({ "path": path, "text": text })).await.unwrap();
    };
    write("site/index.html", "<title>Candles</title><meta name=viewport content='width=device-width'><body><button id=blow>Blow</button><p id=left></p>\n<script type=module src=party.js></script>").await;
    write("site/party.js", "import { left } from './count.js';\nconst show = () => document.querySelector('#left').textContent = `${left.now} left at ${innerWidth}`;\nblow.onclick = () => { left.now -= 1; if (left.now < 7) oops(); show(); };\nshow();\nfetch('https://api.example.com/x').catch(() => {});").await;
    write("site/count.js", "export const left = { now: 8 };").await;

    let seen = here.step("", "use_page", json!({ "open": "site/index.html" })).await.unwrap();
    assert!(
        seen.output.contains("Candles\nsite/index.html, from the folder") && seen.output.contains("8 left"),
        "{}",
        seen.output
    );
    assert!(seen.output.contains("tried to load something from api.example.com"), "{}", seen.output);
    assert_eq!(seen.pictures.len(), 1);
    // Its number is the only one.
    let seen = here.step("", "use_page", json!({ "steps": [{ "click": 1 }, { "click": 1 }] })).await.unwrap();
    assert!(seen.output.contains("7 left") && seen.output.contains("oops is not defined"), "{}", seen.output);
    // What is changed is there at once. The page itself only looks at its width when it opens.
    here.step("", "use_page", json!({ "device": "phone" })).await.unwrap();
    write("site/count.js", "export const left = { now: 3 };").await;
    let seen = here.step("", "use_page", json!({ "part": 1 })).await.unwrap();
    assert!(seen.output.contains("3 left at 390") && !seen.output.contains("oops"), "{}", seen.output);
    let seen = here.step("", "use_page", json!({ "open": "site/index.html", "device": "computer" })).await.unwrap();
    assert!(seen.output.contains("3 left at 1280"), "{}", seen.output);
    let wrong = here.step("", "use_page", json!({ "steps": [{ "click": 9 }] })).await.unwrap();
    assert!(wrong.failed && wrong.output.contains("The text is the same as before."), "{}", wrong.output);
    let again = here.step("", "use_page", json!({ "part": 1 })).await.unwrap();
    assert!(again.output.contains("3 left at 1280"), "{}", again.output);
    assert!(here.step("", "use_page", json!({ "open": "../secret.html" })).await.is_err());
    assert!(here.step("", "use_page", json!({ "open": "missing.html" })).await.is_err());
    let nobody = here.step("", "use_page", json!({ "open": "localhost:47999" })).await.unwrap();
    assert!(nobody.output.contains("Connection refused by localhost:47999"), "{}", nobody.output);
    here.tools.pages.stop().await;
}

/// Needs the internet the first time, for Python itself.
#[tokio::test]
async fn it_draws_in_the_folder_of_a_conversation() {
    let mut here = computer();
    here.folder = here.place.path().join("own");
    let make = |_: &_| std::fs::create_dir(&here.folder).map(|()| here.folder.clone());
    here.tools.folders.own(Uuid::nil(), make).unwrap();
    here.tools.history.as_ref().unwrap().look(&here.folder);
    let run = |code: &str| json!({ "purpose": "Drawing", "code": code, "packages": ["pillow"] });

    let written = here.step("a", "write_file", json!({ "path": "color.txt", "text": "red" })).await.unwrap();
    assert!(written.is_all_own);
    let code =
        "from PIL import Image\nImage.new('RGB', (3000, 1000), open('color.txt').read()).save('red.png')\nprint(1)";
    let drawn = here.step("b", "run_python", run(code)).await.unwrap();
    assert!(!drawn.failed && drawn.output.starts_with("1\n[Changed: red.png is new]"), "{}", drawn.output);
    let [picture] = &drawn.pictures[..] else { panic!("{:?}", drawn.pictures.len()) };
    assert_eq!((picture.file.as_deref(), drawn.changes.len()), (Some("red.png"), 1));
    // People see that something is installed. The AI does not need to know.
    let mut told = Vec::new();
    while let Ok(Happened::Now(command, _)) = here.told.try_recv() {
        told.push(command.printed);
    }
    assert!(told.iter().any(|told| told.contains("Installing")), "{told:?}");

    let wrong = here.step("c", "run_python", run("import nowhere")).await.unwrap();
    assert!(wrong.failed && wrong.output.contains("No module named 'nowhere'"), "{}", wrong.output);
    if hub_sandbox::is_possible() {
        assert!(drawn.is_all_own && wrong.is_all_own);
        let secret = here.place.path().join("mine/secret.txt");
        std::fs::write(&secret, "secret").unwrap();
        let nosy = here.step("d", "run_python", run(&format!("print(open({secret:?}).read())"))).await.unwrap();
        assert!(nosy.failed && !nosy.output.contains("secret\n"), "{}", nosy.output);
    }
    // Undoing is the same as before the step, and nobody else did that.
    assert_eq!(here.undo(&["b"], false, false), Undone::Done(vec!["red.png".into()]));
    assert!(here.step("", "list_files", json!({})).await.unwrap().is_all_own);
    here.put("mine.txt", "from somewhere else");
    assert!(!here.step("", "list_files", json!({})).await.unwrap().is_all_own);
}

#[tokio::test]
async fn files_in_another_folder_that_somebody_allowed() {
    let (here, there) = (computer(), tempfile::tempdir().unwrap());
    let there = there.path().canonicalize().unwrap();
    let there = PathBuf::from(there.to_string_lossy().trim_start_matches(r"\\?\"));
    std::fs::write(there.join("bills.csv"), "may,12\n").unwrap();
    let path = |name: &str| there.join(name).to_string_lossy().into_owned();

    let refused = here.does("read_file", json!({ "path": path("bills.csv") })).await.unwrap_err();
    assert!(refused.contains("outside"), "{refused}");
    let read = here.does_elsewhere("1", &there, "read_file", json!({ "path": path("bills.csv") })).await.unwrap();
    assert!(read.output.contains("may,12"), "{}", read.output);
    let list = here.does_elsewhere("2", &there, "list_files", json!({ "path": path("") })).await.unwrap();
    assert!(list.output.contains("bills.csv") && list.output.contains(&*there.to_string_lossy()), "{}", list.output);

    // A new folder in it, and back again.
    let new = there.join("2026");
    let input = json!({ "path": path("2026/june.csv"), "text": "june,3\n" });
    let written = here.does_elsewhere("3", &new, "write_file", input).await.unwrap();
    assert_eq!(written.changes[0].path, "june.csv");
    let step = |call: &str| vec![Step { conversation: Uuid::nil(), call: call.into() }];
    let undo = |folder: &Path| {
        let folder = folder.to_string_lossy().into_owned();
        here.tools.answer(Ask::Undo { folder, steps: step("3"), again: false, anyway: false }, true)
    };
    assert!(undo(&there).await.is_err());
    let undone: Undone = serde_json::from_value(undo(&new).await.unwrap()).unwrap();
    assert_eq!(undone, Undone::Done(vec!["june.csv".into()]));
    assert!(!new.join("june.csv").exists());

    // The data of a hub stays out of reach, whatever somebody allows.
    std::fs::create_dir_all(there.join("hub/secrets")).unwrap();
    std::fs::create_dir_all(there.join("hub/files")).unwrap();
    std::fs::write(there.join("hub/secrets/identity"), "secret").unwrap();
    for (folder, name) in [("hub/secrets", "identity"), ("hub/files", "new.txt")] {
        let input = json!({ "path": path(&format!("{folder}/{name}")), "text": "mine" });
        let tool = if name == "identity" { "read_file" } else { "write_file" };
        let refused = here.does_elsewhere("5", &there.join(folder), tool, input).await.unwrap_err();
        assert!(refused.contains("belongs to the hub"), "{refused}");
    }

    // They were asked about the name that they saw.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc", there.join("link")).unwrap();
        let input = json!({ "path": path("link/passwd") });
        let refused = here.does_elsewhere("4", &there.join("link"), "read_file", input).await.unwrap_err();
        assert!(refused.contains("leads to /etc"), "{refused}");
    }
}

/// A command that works in several folders at once is one step.
#[test]
fn what_a_command_changes_in_several_folders_is_undone_together() {
    let place = tempfile::tempdir().unwrap();
    let work = place.path().canonicalize().unwrap();
    let [shop, lib, all] = ["work/shop", "work/lib", "work"].map(|folder| work.join(folder));
    for folder in [&shop, &lib] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("version"), "1").unwrap();
    }
    let history = History::open(&place.path().join("history.redb")).unwrap();
    let step = |call: &str| Step { conversation: Uuid::nil(), call: call.into() };
    let folders = [shop.clone(), lib.clone()];
    let run = |call: &str, work: &dyn Fn()| {
        folders.iter().for_each(|folder| {
            history.look(folder);
        });
        work();
        history.look_again(&folders, &step(call))
    };
    let set = |folder: &Path, text: &str| std::fs::write(folder.join("version"), text).unwrap();
    let version = |folder: &Path| std::fs::read_to_string(folder.join("version")).unwrap();

    assert!(run("nothing", &|| ()).is_none());
    let one = run("one", &|| set(&lib, "one")).unwrap();
    assert_eq!((one.folder, &*one.changes[0].path), (lib.clone(), "version"));
    let both = run("both", &|| [&shop, &lib].iter().for_each(|folder| set(folder, "both"))).unwrap();
    assert!(both.lost.is_empty());
    let paths: Vec<_> = both.changes.iter().map(|change| &*change.path).collect();
    assert_eq!((&both.folder, &paths[..]), (&all, &["shop/version", "lib/version"][..]));
    let undone = history.undo(&all, &[step("both")], false, false).unwrap();
    assert_eq!(undone, Undone::Done(vec!["lib/version".into(), "shop/version".into()]));
    assert_eq!((version(&shop), version(&lib)), ("1".into(), "one".into()));
}

#[tokio::test]
async fn heavy_commands_wait_for_their_turn() {
    let mut here = computer();
    // Somebody else on the same computer.
    let (tell, mut told) = mpsc::unbounded_channel();
    let Tools { folders, commands, python, runner, .. } = &here.tools;
    let others = Tools {
        folders: folders.clone(),
        history: None,
        commands: Commands::new(tell, None, commands.turns.clone()),
        pages: Pages::new(here.place.path().join("other")),
        python: python.clone(),
        runner: runner.clone(),
        desks: Mutex::default(),
    };
    let call = |conversation: Uuid, call: &str, command: &str, heavy: Option<&str>| ComputerCall {
        id: Uuid::now_v7(),
        conversation,
        call: call.into(),
        answer: Uuid::nil(),
        folder: here.folder.to_string_lossy().into_owned(),
        in_sandbox: false,
        elsewhere: None,
        others: vec![],
        heavy: heavy.map(str::to_owned),
        name: "run_command".into(),
        input: json!({ "command": command, "seconds": 2 }),
    };
    let run = |conversation, id, command, heavy| here.tools.perform(call(conversation, id, command, heavy));
    // They come one after another.
    let later = |tenths: u64| tokio::time::sleep(Duration::from_millis(100 * tenths));
    let [one, other] = [Uuid::from_u128(1), Uuid::from_u128(2)];
    let began = std::time::Instant::now();
    let light = async {
        run(other, "light", "echo light", None).await.unwrap();
        began.elapsed()
    };
    // The wait doesn't count for how long somebody wants to wait for the command itself.
    let (first, light, second, third) = tokio::join!(
        run(one, "first", "sleep 3; echo first >> order.txt", Some("cargo test")),
        light,
        async {
            later(5).await;
            run(other, "second", "echo second >> order.txt; cat order.txt", Some("npm test")).await
        },
        async {
            later(10).await;
            let command = "echo third >> order.txt; cat order.txt";
            others.perform(call(Uuid::from_u128(3), "third", command, Some("make"))).await
        },
    );
    assert!(first.unwrap().output.contains("Still running"));
    assert!(light < Duration::from_secs(2), "{light:?}");
    let second = second.unwrap().output;
    assert!(second.starts_with("first\nsecond\n"), "{second}");
    let third = third.unwrap().output;
    assert!(third.starts_with("first\nsecond\nthird\n"), "{third}");
    let printed = |told: &mut mpsc::UnboundedReceiver<Happened>| {
        let all = std::iter::from_fn(|| told.try_recv().ok());
        let all =
            all.filter_map(|told| if let Happened::Now(command, _) = told { Some(command.printed) } else { None });
        all.collect::<String>()
    };
    assert!(printed(&mut here.told).contains("Waiting for “cargo test” in another chat"));
    // Nobody hears what somebody else does.
    let theirs = printed(&mut told);
    assert!(theirs.contains("Waiting for a command that someone else runs") && !theirs.contains("cargo test"));
}

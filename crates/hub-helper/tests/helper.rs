//! The helper itself, with a whole hub: somebody connects a computer with a code, uses it, and removes it again.

#[path = "../../hub-server/tests/common/mod.rs"]
mod common;

use std::{path::Path, process::Stdio, time::Duration};

use common::{TestHub, family};
use hub_client::{
    Session,
    protocol::ai::computers::{Ask, FoldersThere, KnownComputer},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader, Lines},
    process::{Child, ChildStdout, Command},
};

/// macOS really starts it, the way it does when somebody signs in to that computer. Nothing here can do that for Linux and
/// Windows, so there it works for as long as it is open.
const STARTS_BY_ITSELF: bool = cfg!(target_os = "macos");

struct Helper {
    process: Child,
    says: Lines<BufReader<ChildStdout>>,
}

impl Helper {
    fn start(data: &Path, words: &[&str]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_homehub-helper"));
        command.args(words).arg("--data").arg(data).stdin(Stdio::null()).stdout(Stdio::piped()).kill_on_drop(true);
        let mut process = command.spawn().unwrap();
        let says = BufReader::new(process.stdout.take().unwrap()).lines();
        Self { process, says }
    }

    async fn line(&mut self, wanted: impl Fn(&str) -> bool) -> String {
        let look = async {
            while let Some(line) = self.says.next_line().await.unwrap() {
                println!("helper: {line}");
                if wanted(&line) {
                    return line;
                }
            }
            panic!("the helper ended before it said that");
        };
        tokio::time::timeout(Duration::from_secs(60), look).await.expect("the helper never said that")
    }

    async fn end(mut self) {
        let ended = tokio::time::timeout(Duration::from_secs(60), self.process.wait()).await;
        assert!(ended.expect("the helper goes on").unwrap().success());
    }
}

/// The computer, once it is as somebody expects it.
async fn computer(session: &Session, is_on: bool) -> KnownComputer {
    for _ in 0..600 {
        if let Some(one) = session.ai().computers().await.unwrap().into_iter().find(|one| one.is_helper)
            && one.is_on == is_on
        {
            return one;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("nothing changed about the computer");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_without_the_app_works_for_its_owner() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let place = tempfile::tempdir().unwrap();
    let (data, address) = (place.path().join("data"), hub.running.address.to_string());
    let mut words = vec!["--hub", &address];
    if !STARTS_BY_ITSELF {
        words.push("--here");
    }

    // Its owner chooses it in the app, and types the code that it shows.
    let mut helper = Helper::start(&data, &words);
    helper.line(|line| line.contains("Settings > Computers")).await;
    let id = emil.arriving_computers().await.unwrap()[0].id;
    let choosing = emil.choose_computer(id).await.unwrap();
    helper.line(|line| line.starts_with("Emil") && line.contains("Enter this code")).await;
    let code = helper.line(|line| line.starts_with("    ")).await;
    assert!(choosing.is_code(code.trim()), "{code}");
    choosing.allow().await.unwrap();
    helper.line(|line| line == "This computer is connected.").await;
    helper.line(|line| line.contains("The assistant can use it")).await;
    let helper = if STARTS_BY_ITSELF {
        helper.end().await;
        None
    } else {
        Some(helper)
    };

    // It is there for them alone, and nobody has to allow anything there once more.
    let there = computer(&emil, true).await;
    assert!(there.about.is_shared && !there.about.system.is_empty(), "{there:?}");
    assert_eq!(anna.ai().computers().await.unwrap(), []);
    let within = place.path().to_str().unwrap().to_owned();
    let new = Ask::NewFolder { name: "Shop".into(), within: Some(within.clone()) };
    let folder: String = emil.ai().ask_computer(there.id, &new).await.unwrap();
    assert!(Path::new(&folder).is_dir(), "{folder}");
    let look = Ask::Folders { folder: Some(within) };
    let seen: FoldersThere = emil.ai().ask_computer(there.id, &look).await.unwrap();
    assert!(seen.folders.iter().any(|one| one.name == "Shop"), "{seen:?}");

    // After a restart it is the same computer, and nobody types a code again.
    if let Some(helper) = helper {
        drop(helper);
        computer(&emil, false).await;
        let mut helper = Helper::start(&data, &words);
        helper.line(|line| line.contains("connected to") && line.contains("already")).await;
        assert_eq!(computer(&emil, true).await.id, there.id);
        emil.sign_out_device(there.id).await.unwrap();
        helper.line(|line| line.contains("Someone removed this computer")).await;
        helper.end().await;
    } else {
        let mut status = Helper::start(&data, &["status"]);
        status.line(|line| line.starts_with("Connected to")).await;
        status.line(|line| line == "Starts automatically: yes").await;
        emil.sign_out_device(there.id).await.unwrap();
    }

    // What is gone is gone on both sides.
    for left in (0..100).rev() {
        let mut status = Helper::start(&data, &["status"]);
        let line = status.line(|_| true).await;
        if line.starts_with("Not connected") {
            break;
        }
        assert!(left > 0, "{line}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(emil.ai().computers().await.unwrap(), []);
}

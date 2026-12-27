//! With the shell of the system, because that is there on every computer.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use hub_sandbox::{Program, Running, is_possible};
use tokio::io::AsyncReadExt;

fn shell(folder: &Path, script: &str) -> Program {
    let (file, args) = if cfg!(windows) {
        (PathBuf::from(std::env::var_os("ComSpec").unwrap()), vec!["/d".into(), "/c".into(), script.into()])
    } else {
        (PathBuf::from("/bin/sh"), vec!["-c".into(), script.into()])
    };
    let writes = vec![folder.to_owned()];
    Program { name: "PrivateHomeHub.Test".into(), file, args, folder: folder.into(), writes, ..Default::default() }
}

async fn said(mut running: Running) -> (String, Option<i32>) {
    let mut out = String::new();
    running.stdout.take().unwrap().read_to_string(&mut out).await.unwrap();
    running.stderr.take().unwrap().read_to_string(&mut out).await.unwrap();
    (out, running.end().await)
}

async fn run(folder: &Path, script: &str) -> (String, Option<i32>) {
    said(shell(folder, script).start().unwrap()).await
}

#[tokio::test]
async fn it_reaches_its_folder_and_nothing_else() {
    assert!(is_possible());
    let home = tempfile::tempdir().unwrap();
    let place = |name: &str| {
        let folder = home.path().join(name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("note.txt"), format!("in {name}")).unwrap();
        folder
    };
    let (mine, open, secret) = (place("mine"), place("open"), place("secret"));
    let read = if cfg!(windows) { "type" } else { "cat" };
    let with_open = |script: String| Program { reads: vec![open.clone()], ..shell(&mine, &script) };

    let (out, code) = run(&mine, &format!("{read} note.txt&& echo made> new.txt&& exit 7")).await;
    assert_eq!((out.trim(), code), ("in mine", Some(7)), "{out}");
    assert_eq!(fs::read_to_string(mine.join("new.txt")).unwrap().trim(), "made");

    let slash = std::path::MAIN_SEPARATOR;
    let note = |folder: &Path| format!("\"{}{slash}note.txt\"", folder.display());
    // Quotes in a command line mean something else to cmd, so it gets there without them.
    let bare = |folder: &Path| note(folder).trim_matches('"').to_owned();
    let (out, code) = said(with_open(format!("{read} {}", bare(&open))).start().unwrap()).await;
    assert_eq!((out.trim(), code), ("in open", Some(0)));
    let (_, code) = said(with_open(format!("echo changed> {}", bare(&open))).start().unwrap()).await;
    assert_ne!(code, Some(0));
    assert_eq!(fs::read_to_string(open.join("note.txt")).unwrap(), "in open");

    let (out, code) = run(&mine, &format!("{read} {}", bare(&secret))).await;
    assert!(code != Some(0) && !out.contains("in secret"), "{out}");
    let (_, code) = run(&mine, &format!("echo x> {}", bare(&secret))).await;
    assert_ne!(code, Some(0));
    assert_eq!(fs::read_to_string(secret.join("note.txt")).unwrap(), "in secret");
}

#[tokio::test]
async fn it_leaves_no_links_to_elsewhere() {
    let (mine, secret) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::write(secret.path().join("note.txt"), "secret").unwrap();
    let elsewhere = secret.path().display();
    let links = match cfg!(windows) {
        true => vec![
            format!("mklink /J there {elsewhere}"),
            format!("mklink /D there {elsewhere}"),
            format!("mklink there {elsewhere}\\note.txt"),
            format!("mklink /H there {elsewhere}\\note.txt"),
        ],
        false => vec![
            format!("ln -s {elsewhere} there"),
            format!("ln -s {elsewhere}/note.txt there"),
            format!("ln {elsewhere}/note.txt there"),
        ],
    };
    for link in links {
        let program = Program { makes_no_links: true, ..shell(mine.path(), &link) };
        let (out, code) = said(program.start().unwrap()).await;
        assert_ne!(code, Some(0), "{link}: {out}");
        assert!(fs::symlink_metadata(mine.path().join("there")).is_err(), "{link}: {out}");
    }
    // Everything else goes on as always.
    let program = Program { makes_no_links: true, ..shell(mine.path(), "echo made> new.txt&& mkdir a") };
    assert_eq!(said(program.start().unwrap()).await.1, Some(0));
}

#[tokio::test]
async fn another_one_does_not_reach_it() {
    if !cfg!(windows) {
        return; // Elsewhere each program is only told of its own places.
    }
    let (one, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    assert_eq!(run(one.path(), "echo mine> note.txt").await.1, Some(0));
    let script = format!("type {}\\note.txt", one.path().display());
    let program = Program { name: "PrivateHomeHub.Other".into(), ..shell(other.path(), &script) };
    let (out, code) = said(program.start().unwrap()).await;
    assert!(code != Some(0) && !out.contains("mine"), "{out}");
}

#[tokio::test]
async fn it_has_no_network() {
    let folder = tempfile::tempdir().unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let ask = format!("curl -s -m 5 http://{address}/");
    if !cfg!(windows) && !Path::new("/usr/bin/curl").exists() {
        return;
    }
    let (out, code) = run(folder.path(), &ask).await;
    // It is there but gets no answer. Some systems say no at once, and others let it wait.
    assert!(code.is_some_and(|code| ![0, 127, 9009].contains(&code)), "{code:?} {out}");
    server.set_nonblocking(true).unwrap();
    assert!(server.accept().is_err());
}

#[tokio::test]
async fn it_ends_with_everything_it_has_started() {
    let folder = tempfile::tempdir().unwrap();
    let script = match cfg!(windows) {
        true => "start /b cmd /c \"ping -n 4 127.0.0.1 >nul & echo late> late.txt\" & ping -n 30 127.0.0.1 >nul",
        false => "(sleep 2; echo late > late.txt) & sleep 30",
    };
    let begun = Instant::now();
    let mut running = shell(folder.path(), script).start().unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    running.stop();
    assert_eq!(running.end().await, None);
    assert!(begun.elapsed() < Duration::from_secs(5));
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(!folder.path().join("late.txt").exists());
}

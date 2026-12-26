//! What a computer runs for years is the program that keeps the hub running. So it has to get through one update after
//! the other, and each brings a new one of it.

#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

use hub_keeper::{KEEPER, SERVER, Step, Update};

/// A hub made of a few lines. It proves that it works, and makes the next version ready.
fn hub(path: &Path, programs: &Path, version: u32) {
    let next = version + 1;
    let here = programs.display();
    let script = format!(
        r#"#!/bin/sh
echo "{version} $0" >> "{here}/log"
cd "{here}/update-hub"
sed -i 's/"trying"/"proven"/' state.json
sleep 0.4
[ -e "{here}/{next}" ] || exit 0
mkdir -p new
mv "{here}/{next}"/* new
sed -i 's/"proven"/"ready"/; s/"to": "{version}"/"to": "{next}"/' state.json
exit {update}
"#,
        update = hub_keeper::UPDATE
    );
    fs::create_dir_all(path).unwrap();
    fs::write(path.join(SERVER), script).unwrap();
    fs::set_permissions(path.join(SERVER), fs::Permissions::from_mode(0o755)).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_homehub-background"), path.join(KEEPER)).unwrap();
}

#[test]
fn it_gets_through_one_update_after_the_other() {
    let folder = tempfile::tempdir().unwrap();
    let programs = folder.path();
    let update = Update::of(programs, "hub");
    hub(programs, programs, 1);
    for version in 2..=4 {
        hub(&programs.join(version.to_string()), programs, version);
    }
    fs::create_dir_all(update.folder()).unwrap();
    fs::rename(programs.join("2"), update.new_programs()).unwrap();
    update.is_ready("1", "2", &programs.join("data"), None).unwrap();

    let ended = Command::new(programs.join(KEEPER)).status().unwrap();
    assert!(ended.success());
    let server = programs.join(SERVER);
    let expected: String = (2..=4).map(|version| format!("{version} {}\n", server.display())).collect();
    assert_eq!(fs::read_to_string(programs.join("log")).unwrap(), expected);
    let state = update.state().unwrap();
    assert_eq!((state.step, state.to.as_str()), (Step::Proven, "4"));
}

//! Lets the AI work in folders on the computer this app runs on.
//!
//! The AI thinks on the hub and asks the app to do what has to happen here. [`serve`] waits for that, `files` and
//! `command` do it. Which folders the AI may work in is written down on this computer in [`Folders`], when somebody
//! chooses one here. So whatever the hub asks for, nothing else can be reached with the tools for files, and commands
//! are only run once the person has allowed it. That question is asked by the hub.

mod command;
mod files;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use futures::StreamExt;
use hub_client::{
    Ai, Error,
    protocol::ai::{AiEvent, Computer, ComputerCall, ComputerResult},
};
use serde::de::DeserializeOwned;
use tokio::task::AbortHandle;
use uuid::Uuid;

/// What went wrong, in words for the AI.
type Outcome = Result<String, String>;

/// The AI cannot take in more than this at once.
const LONGEST_OUTPUT: usize = 60_000;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The folders on this computer that somebody has chosen for the AI, for each account on its own.
pub struct Folders {
    file: PathBuf,
    account: Uuid,
    chosen: Mutex<HashMap<Uuid, Vec<PathBuf>>>,
}

impl Folders {
    pub fn open(file: PathBuf, account: Uuid) -> Self {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        Self { file, account, chosen: Mutex::new(serde_json::from_str(&text).unwrap_or_default()) }
    }

    /// Only for a folder that the person has picked on this computer just now.
    pub fn choose(&self, folder: &Path) -> std::io::Result<()> {
        let mut chosen = lock(&self.chosen);
        let mine = chosen.entry(self.account).or_default();
        mine.retain(|other| other != folder);
        mine.insert(0, folder.to_owned());
        if let Some(parent) = self.file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.file, serde_json::to_vec_pretty(&*chosen)?)
    }

    /// The last one that was chosen comes first.
    pub fn mine(&self) -> Vec<PathBuf> {
        lock(&self.chosen).get(&self.account).cloned().unwrap_or_default()
    }

    fn is_mine(&self, folder: &Path) -> bool {
        lock(&self.chosen).get(&self.account).is_some_and(|mine| mine.iter().any(|other| other == folder))
    }
}

/// This computer with a folder, the way the hub knows it.
pub fn this_computer(device_id: Uuid, folder: &Path) -> Computer {
    let name = gethostname::gethostname().into_string().unwrap_or_default();
    Computer {
        device_id,
        name: if name.is_empty() { "this computer".into() } else { name },
        folder: folder.to_string_lossy().into_owned(),
        platform: std::env::consts::OS.into(),
    }
}

type Running = Arc<Mutex<HashMap<Uuid, AbortHandle>>>;

/// Does what the AI asks this computer for, for as long as it is polled. Whoever drops it stops everything it does.
pub async fn serve(ai: Ai, folders: Arc<Folders>) {
    let running = StopOnDrop(Running::default());
    let mut events = std::pin::pin!(ai.events());
    while let Some(event) = events.next().await {
        match event {
            // Said at every new connection. Calls may have come while there was none.
            AiEvent::Reload => {
                let known = lock(&running.0).keys().copied().collect();
                match ai.computer_ready(known).await {
                    Ok(calls) => calls.into_iter().for_each(|call| begin(&ai, &folders, &running.0, call)),
                    Err(error) => tracing::warn!("This computer cannot work for the AI: {error}"),
                }
            }
            AiEvent::ComputerCall { call } => begin(&ai, &folders, &running.0, call),
            AiEvent::ComputerCancel { id } => {
                if let Some(task) = lock(&running.0).remove(&id) {
                    task.abort();
                }
            }
            _ => {}
        }
    }
}

struct StopOnDrop(Running);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        lock(&self.0).drain().for_each(|(_, task)| task.abort());
    }
}

fn begin(ai: &Ai, folders: &Arc<Folders>, running: &Running, call: ComputerCall) {
    let mut now = lock(running);
    if now.contains_key(&call.id) {
        return;
    }
    let (ai, folders, done, id) = (ai.clone(), folders.clone(), running.clone(), call.id);
    let task = tokio::spawn(async move {
        let result = match perform(&folders, call).await {
            Ok(output) => ComputerResult { output, failed: false },
            Err(output) => ComputerResult { output, failed: true },
        };
        // The hub may be away for a moment, and doing it a second time could do harm.
        for wait in [1, 2, 5, 10, 30, 60, 120, 300] {
            match ai.computer_result(id, &result).await {
                Ok(()) | Err(Error::Refused(_)) => break,
                Err(_) => tokio::time::sleep(Duration::from_secs(wait)).await,
            }
        }
        lock(&done).remove(&id);
    });
    now.insert(id, task.abort_handle());
}

async fn perform(folders: &Folders, call: ComputerCall) -> Outcome {
    let folder = PathBuf::from(&call.folder);
    if !folders.is_mine(&folder) {
        return Err("The person has not chosen this folder on this computer. They can do that in the app".into());
    }
    let input = call.input;
    match call.name.as_str() {
        "run_command" => command::run(&folder, read(input)?).await,
        "list_files" => quietly(read(input)?, move |input| files::list(&folder, &input)).await,
        "read_file" => quietly(read(input)?, move |input| files::read(&folder, &input)).await,
        "search_files" => quietly(read(input)?, move |input| files::search(&folder, &input)).await,
        "write_file" => quietly(read(input)?, move |input| files::write(&folder, &input)).await,
        "edit_file" => quietly(read(input)?, move |input| files::edit(&folder, &input)).await,
        name => Err(format!("This app does not know {name}. It has to be updated")),
    }
}

fn read<T: DeserializeOwned>(input: serde_json::Value) -> Result<T, String> {
    serde_json::from_value(input).map_err(|error| format!("The input does not fit: {error}"))
}

/// Files can take a while, so they are not for the threads that everything else runs on.
async fn quietly<T: Send + 'static>(input: T, work: impl FnOnce(T) -> Outcome + Send + 'static) -> Outcome {
    tokio::task::spawn_blocking(move || work(input)).await.map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::ai::computer;
    use serde_json::{Value, json};

    use super::*;

    async fn does(folders: &Folders, folder: &Path, name: &str, input: Value) -> Outcome {
        let folder = folder.to_str().unwrap().to_owned();
        let call = ComputerCall { id: Uuid::nil(), conversation: Uuid::nil(), folder, name: name.into(), input };
        perform(folders, call).await
    }

    #[tokio::test]
    async fn it_works_in_chosen_folders_and_nowhere_else() {
        let place = tempfile::tempdir().unwrap();
        let (folder, file) = (place.path().join("mine"), place.path().join("config/folders.json"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(place.path().join("secret.txt"), "secret").unwrap();
        let me = Uuid::now_v7();
        let folders = Folders::open(file.clone(), me);
        assert!(does(&folders, &folder, "list_files", json!({})).await.unwrap_err().contains("not chosen"));
        folders.choose(&folder).unwrap();
        // Somebody else on the same computer has not chosen it.
        let other = Folders::open(file.clone(), Uuid::now_v7());
        assert!(does(&other, &folder, "list_files", json!({})).await.is_err());

        let folders = Folders::open(file, me);
        let write = json!({ "path": "notes/a.md", "text": "one\ntwo\nthree\n" });
        does(&folders, &folder, "write_file", write).await.unwrap();
        std::fs::write(folder.join(".gitignore"), "target\n").unwrap();
        std::fs::create_dir(folder.join("target")).unwrap();
        std::fs::write(folder.join("target/two"), "two").unwrap();
        let list = does(&folders, &folder, "list_files", json!({ "depth": 2 })).await.unwrap();
        assert_eq!(list, ".gitignore (7 bytes)\nnotes/\nnotes/a.md (14 bytes)");
        let edit = json!({ "path": "notes/a.md", "old": "two", "new": "2" });
        does(&folders, &folder, "edit_file", edit.clone()).await.unwrap();
        assert!(does(&folders, &folder, "edit_file", edit).await.unwrap_err().contains("does not occur"));
        let read = does(&folders, &folder, "read_file", json!({ "path": "notes/a.md", "from_line": 2 })).await.unwrap();
        assert_eq!(read, "2\t2\n3\tthree");
        let found = does(&folders, &folder, "search_files", json!({ "pattern": "(?i)T(wo|hree)" })).await.unwrap();
        let hook = json!({ "path": ".git/hooks/pre-commit", "text": "x" });
        assert!(does(&folders, &folder, "write_file", hook).await.unwrap_err().contains("git"));
        assert_eq!(found, "notes/a.md:3: three");

        for path in ["../secret.txt", "notes/../../secret.txt", place.path().join("secret.txt").to_str().unwrap()] {
            let refused = does(&folders, &folder, "read_file", json!({ "path": path })).await.unwrap_err();
            assert!(refused.contains("outside"), "{refused}");
        }

        // Somebody may choose a folder with a whole hub in it.
        std::fs::create_dir_all(folder.join("apps/server/secrets")).unwrap();
        std::fs::write(folder.join("apps/server/secrets/identity"), "secret of the hub").unwrap();
        let list = does(&folders, &folder, "list_files", json!({ "depth": 9 })).await.unwrap();
        assert!(list.contains("apps/") && !list.contains("server"), "{list}");
        let found = does(&folders, &folder, "search_files", json!({ "pattern": "of the hub" })).await.unwrap();
        assert_eq!(found, "Nothing was found");
        let path = json!({ "path": "apps/server/secrets/identity" });
        assert!(does(&folders, &folder, "read_file", path).await.unwrap_err().contains("hub itself"));
        let new = json!({ "path": "apps/server/new", "text": "x" });
        assert!(does(&folders, &folder, "write_file", new).await.unwrap_err().contains("hub itself"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(place.path(), folder.join("out")).unwrap();
            std::os::unix::fs::symlink(place.path().join("new"), folder.join("dangling")).unwrap();
            assert!(does(&folders, &folder, "read_file", json!({ "path": "out/secret.txt" })).await.is_err());
            let write = json!({ "path": "dangling", "text": "x" });
            assert!(does(&folders, &folder, "write_file", write).await.is_err() && !place.path().join("new").exists());
        }
    }

    #[tokio::test]
    async fn commands_end_with_everything_they_started() {
        let place = tempfile::tempdir().unwrap();
        let run = |command: &str, seconds| {
            let input = computer::Program { command: command.into(), purpose: String::new(), seconds: Some(seconds) };
            command::run(place.path(), input)
        };
        let (hello, slow) = if cfg!(windows) {
            // The program that starts the slow one is gone long before the time is up.
            let late = "Start-Sleep 4; Set-Content late x";
            let starter = format!("Start-Process powershell -NoNewWindow -ArgumentList '-Command','{late}'");
            let slow = format!("'started'; powershell -Command \"{starter}\"; Start-Sleep 9");
            ("Write-Output 'blåbær'", slow)
        } else {
            ("echo blåbær", "(sleep 4; touch late) & echo started; wait".to_owned())
        };
        assert_eq!(run(hello, 20).await.unwrap().trim_end(), "blåbær");
        assert!(run("exit 3", 20).await.unwrap_err().contains("code 3"));
        let slow = run(&slow, 3).await.unwrap_err();
        assert!(slow.contains("started") && slow.contains("too long"), "{slow}");
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(!place.path().join("late").exists());
    }
}

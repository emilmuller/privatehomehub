//! What the AI can do on this computer. Nothing here needs the hub.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use hub_client::protocol::ai::{
    computer::{self, ChangeKind, FileChange, Picture, PythonScript},
    computers::{ComputerCall, ComputerResult, Step},
};
use hub_python::{Python, Script};
use uuid::Uuid;

use crate::{
    Outcome,
    asks::in_words,
    commands::{Commands, Tell, cannot_start},
    desk::Desk,
    files::{self, Place},
    folder::rules_at,
    folders::Folders,
    history::{self, History},
    lock,
    pages::Pages,
    pictures,
    process::Process,
    read, said,
};

pub struct Tools {
    pub folders: Arc<Folders>,
    pub history: Option<Arc<History>>,
    pub commands: Commands,
    pub pages: Pages,
    pub python: Arc<Python>,
    pub desks: Mutex<HashMap<Uuid, Arc<Desk>>>,
}

impl Tools {
    pub fn desk(&self, conversation: Uuid) -> Arc<Desk> {
        lock(&self.desks).entry(conversation).or_default().clone()
    }

    pub async fn perform(&self, call: ComputerCall) -> Outcome {
        let mut folder = self.folders.enter(PathBuf::from(&call.folder)).map_err(|error| in_words(&error))?;
        let conversation = call.conversation;
        let result = self.perform_and_look(&folder, call).await;
        folder.stays = self.commands.is_running(conversation);
        result
    }

    /// Performs it, and finds out whether everything in the folder still comes from the conversation itself.
    async fn perform_and_look(&self, folder: &Path, call: ComputerCall) -> Outcome {
        if !self.folders.is_all_own(folder) {
            return self.perform_in(folder, call).await;
        }
        // These can reach everything on this computer, and so can what comes of them.
        if matches!(call.name.as_str(), "run_command" | "look_at_command" | "use_page")
            || !self.is_untouched(folder).await
        {
            self.folders.has_others(folder);
        }
        let result = self.perform_in(folder, call).await?;
        Ok(ComputerResult { is_all_own: self.folders.is_all_own(folder), ..result })
    }

    /// Whether nobody but the AI has changed anything in a folder since it was there the last time.
    async fn is_untouched(&self, folder: &Path) -> bool {
        self.look(folder, |history, folder| history.look(folder)).await.unwrap_or(false)
    }

    async fn perform_in(&self, folder: &Path, call: ComputerCall) -> Outcome {
        let Some(freedom) = self.folders.freedom(folder) else {
            return Err("The person hasn't selected this folder on this computer. They can do that in the app".into());
        };
        let desk = self.desk(call.conversation);
        let (step, answer) = (Step { conversation: call.conversation, call: call.call }, call.answer);
        let input = call.input;
        // These are about one file, and the project may want something for that one.
        let about = matches!(call.name.as_str(), "read_file" | "write_file" | "edit_file")
            .then(|| input["path"].as_str().map(str::to_owned))
            .flatten();
        let work: fn(&Place, serde_json::Value) -> Outcome = match call.name.as_str() {
            "list_files" => |here, input| files::list(here, &read(input)?),
            "read_file" => |here, input| files::read(here, &read(input)?),
            "search_files" => |here, input| files::search(here, &read(input)?),
            "write_file" => |here, input| files::write(here, &read(input)?),
            "edit_file" => |here, input| files::edit(here, &read(input)?),
            "run_command" => {
                let input = read(input)?;
                return self.watch(folder, &step, self.commands.run_in_shell(folder, &step, &input)).await;
            }
            "run_python" => return self.watch(folder, &step, self.run_python(folder, &step, read(input)?)).await,
            "use_page" => {
                return self.pages.use_page(step.conversation, folder, freedom, &read(input)?).await;
            }
            "look_at_command" => {
                return self.commands.look(step.conversation, &read(input)?).await.and_then(said);
            }
            "stop_command" => {
                let computer::StopCommand { number } = read(input)?;
                return self.commands.stop(step.conversation, number).await.and_then(said);
            }
            name => return Err(format!("This app doesn't support {name}. It needs an update")),
        };
        // Files can take a while, so they are not for the threads that everything else runs on.
        let (history, conversation, here) = (self.history.clone(), step.conversation, folder.to_owned());
        let work = move || {
            let result = work(&Place { folder: &here, desk: &desk, history: history.as_deref(), step, answer }, input)?;
            let rules = about.map(|path| rules_at(&here, &path)).unwrap_or_default();
            Ok::<_, String>(ComputerResult { rules, ..result })
        };
        let result = tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())??;
        if !result.changes.is_empty() {
            self.pages.changed(conversation, folder).await;
        }
        Ok(result)
    }

    /// Nothing without a history.
    async fn look<T: Send + 'static>(
        &self,
        folder: &Path,
        look: impl FnOnce(&History, &Path) -> T + Send + 'static,
    ) -> Option<T> {
        let (history, folder) = (self.history.clone()?, folder.to_owned());
        tokio::task::spawn_blocking(move || look(&history, &folder)).await.ok()
    }

    /// Finds out what something changes in a folder while it runs.
    async fn watch(&self, folder: &Path, step: &Step, work: impl Future<Output = Result<String, String>>) -> Outcome {
        self.look(folder, |history, folder| history.look(folder)).await;
        let result = work.await;
        let this = step.clone();
        let changes = self.look(folder, move |history, folder| history.look_again(folder, &this)).await;
        let changes = changes.unwrap_or_default();
        let (mut output, failed) = match result {
            Ok(output) => (output, false),
            Err(output) => (output, true),
        };
        let mut pictures = Vec::new();
        if !changes.is_empty() {
            self.pages.changed(step.conversation, folder).await;
            output = format!("{}\n[Changed: {}]", output.trim_end(), history::in_words(&changes));
            // In the folder of a project, there may be hundreds of them that nobody has asked for.
            if self.folders.is_own(folder) {
                pictures = pictures_among(folder, &changes);
            }
        }
        Ok(ComputerResult { output, failed, changes, pictures, ..Default::default() })
    }

    /// In the folder of a conversation it only reaches that, so nobody had to allow it. Everywhere else somebody has.
    async fn run_python(&self, folder: &Path, step: &Step, input: PythonScript) -> Result<String, String> {
        let PythonScript { purpose, code, packages, seconds } = input;
        let in_sandbox = self.folders.is_own(folder) && hub_sandbox::is_possible();
        let shown = computer::Program { command: "python script.py".into(), purpose, seconds, background: false };
        let (python, folder) = (self.python.clone(), folder.to_owned());
        let begin = async move |tell: Tell| {
            let ready = python.prepare(&packages, |text| tell.tell(text)).await.map_err(|error| error.to_string())?;
            let name = blake3::hash(folder.as_os_str().as_encoded_bytes()).to_hex();
            let script = Script { name: &format!("PrivateHomeHub.{}", &name[..16]), code: &code, folder: &folder };
            let (program, home) = ready.script(&script).map_err(cannot_start)?;
            let begun = match in_sandbox {
                true => Process::start_in_sandbox(&program, home),
                false => Process::start(without_sandbox(&program), false, Some(home)),
            };
            begun.map_err(cannot_start)
        };
        self.commands.run(step, &shown, begin).await
    }
}

fn without_sandbox(program: &hub_sandbox::Program) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(&program.file);
    command.args(&program.args).envs(program.envs.iter().map(|(name, value)| (name, value)));
    command.current_dir(&program.folder).stdin(std::process::Stdio::null());
    command
}

/// The pictures that came of a step, for the AI and for people. The largest changes are not always the most important
/// ones, so it is the first few by their name.
fn pictures_among(folder: &Path, changes: &[FileChange]) -> Vec<Picture> {
    const MOST: usize = 4;
    let is_there = |change: &&FileChange| change.kind != ChangeKind::Deleted && pictures::is_one(&change.path);
    let there = changes.iter().filter(is_there).filter_map(|change| {
        let (picture, ..) = pictures::read(&std::fs::read(folder.join(&change.path)).ok()?)?.ok()?;
        Some(Picture { file: Some(change.path.clone()), ..picture })
    });
    there.take(MOST).collect()
}

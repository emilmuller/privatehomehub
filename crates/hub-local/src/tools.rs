//! What the AI can do on this computer. Nothing here needs the hub.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use hub_client::protocol::ai::{
    computer::{self, ChangeKind, FileChange, Picture, PythonScript},
    computers::{ComputerCall, ComputerResult, Step},
};
use hub_python::{Python, Script};
use hub_shell::{Process, Runner};
use parking_lot::Mutex;
use uuid::Uuid;

use crate::{
    Outcome,
    asks::in_words,
    commands::{self, Commands, Elsewhere, Tell, cannot_start},
    desk::Desk,
    files::{self, Place},
    folder::rules_at,
    folders::Folders,
    history::{self, History},
    pages::Pages,
    pictures, place, read, room, said,
};

pub struct Tools {
    pub folders: Arc<Folders>,
    pub history: Option<Arc<History>>,
    pub commands: Commands,
    pub pages: Pages,
    pub python: Arc<Python>,
    pub runner: Arc<Runner>,
    pub desks: Mutex<HashMap<Uuid, Arc<Desk>>>,
}

impl Tools {
    pub fn desk(&self, conversation: Uuid) -> Arc<Desk> {
        self.desks.lock().entry(conversation).or_default().clone()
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
        // Why something didn't work says no more than what did.
        let failed = |output| ComputerResult { output, failed: true, ..Default::default() };
        if self.folders.space().is_some() {
            // Somebody else's computer has nothing private of theirs besides what they brought there.
            let result = self.perform_in(folder, call).await.unwrap_or_else(failed);
            return Ok(ComputerResult { is_all_own: true, ..result });
        }
        // These can reach everything on this computer, and so can what comes of them.
        if call.elsewhere.is_some()
            || !call.others.is_empty()
            || matches!(call.name.as_str(), "run_command" | "look_at_command" | "use_page")
            || !self.is_untouched(folder).await
        {
            self.folders.has_others(folder);
        }
        let result = self.perform_in(folder, call).await.unwrap_or_else(failed);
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
        if self.folders.space().is_some() {
            // Whatever the hub says that somebody has allowed: that is not up to whoever borrows this computer.
            if call.elsewhere.is_some() || !call.others.is_empty() {
                return Err("This computer belongs to someone else, so you only get to your own folder there".into());
            }
            if !call.in_sandbox && matches!(&*call.name, "run_command" | "run_python") {
                return Err("This computer belongs to someone else, so programs only run in the sandbox there".into());
            }
        }
        let desk = self.desk(call.conversation);
        let (step, answer) = (Step { conversation: call.conversation, call: call.call }, call.answer);
        let (input, in_sandbox) = (call.input, call.in_sandbox);
        // Whoever asks for that has got it wrong, because the data of everybody is there.
        let gets_out = !in_sandbox && call.name == "run_python" || ["run_command", "use_page"].contains(&&*call.name);
        if self.folders.is_the_hub() && gets_out {
            return Err(format!("The hub itself doesn't support {}. A computer does", call.name));
        }
        if self.folders.is_the_hub() && (call.elsewhere.is_some() || !call.others.is_empty()) {
            return Err("On the hub, only the folder of the conversation can be used".into());
        }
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
                let (input, runner) = (read(input)?, self.runner.clone());
                let others = in_sandbox.then(|| Elsewhere::among(call.others)).transpose()?;
                let changes = others.iter().flat_map(|others| others.writes.clone()).collect();
                let run = self.commands.run_in_shell(runner, folder, &step, &input, others, call.heavy);
                return self.watch(folder, changes, &step, run).await;
            }
            "run_python" => {
                let others = in_sandbox.then(|| Elsewhere::among(call.others)).transpose()?;
                let run = self.run_python(folder, &step, read(input)?, others);
                return self.watch(folder, vec![], &step, run).await;
            }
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
        let (name, elsewhere) = (call.name, call.elsewhere);
        let is_here = elsewhere.is_none();
        let work = move || {
            let other = elsewhere.map(|folder| place::elsewhere(&folder, name == "write_file")).transpose()?;
            let place = other.as_deref().unwrap_or(&here);
            let place = Place { folder: place, desk: &desk, history: history.as_deref(), step, answer };
            let mut result = work(&place, input)?;
            match other {
                // The AI would look for them in its own folder.
                Some(other) if matches!(name.as_str(), "list_files" | "search_files") => {
                    result.output = format!("[In {}]\n{}", other.display(), result.output);
                }
                Some(_) => {}
                None => result.rules = about.map(|path| rules_at(&here, &path)).unwrap_or_default(),
            }
            Ok::<_, String>(result)
        };
        let result = tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())??;
        if is_here && !result.changes.is_empty() {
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

    /// Finds out what something changes in a folder while it runs, and in `others`.
    async fn watch(
        &self,
        folder: &Path,
        mut others: Vec<PathBuf>,
        step: &Step,
        work: impl Future<Output = Result<String, String>>,
    ) -> Outcome {
        others.insert(0, folder.to_owned());
        // One that lies in another one is a part of that.
        let is_inside = |one: &PathBuf| others.iter().any(|other| one != other && one.starts_with(other));
        let all: Vec<_> = others.iter().filter(|one| !is_inside(one)).cloned().collect();
        let before = all.clone();
        let look = move |history: &History, _: &Path| {
            before.iter().for_each(|folder| {
                history.look(folder);
            });
        };
        self.look(folder, look).await;
        let result = work.await;
        let this = step.clone();
        let changed = self.look(folder, move |history, _| history.look_again(&all, &this)).await.flatten();
        let (changes, lost) = changed.as_ref().map(|it| (it.changes.clone(), &it.lost[..])).unwrap_or_default();
        let changed_in = changed.as_ref().map(|it| &it.folder).filter(|place| *place != folder);
        let (mut output, failed) = match result {
            Ok(output) => (output, false),
            Err(output) => (output, true),
        };
        let mut pictures = Vec::new();
        if !changes.is_empty() {
            self.pages.changed(step.conversation, folder).await;
            let place = changed_in.map(|place| format!(" in {}", place.display())).unwrap_or_default();
            output = format!("{}\n[Changed{place}: {}]", output.trim_end(), history::in_words(&changes));
            for place in lost {
                output += &format!("\n[Also changed, and can't be undone: files in {}]", place.display());
            }
            // In the folder of a project, there may be hundreds of them that nobody has asked for.
            if self.folders.is_own(folder) && changed_in.is_none() {
                pictures = pictures_among(folder, &changes);
            }
        }
        let changed_in = changed_in.map(|place| place.to_string_lossy().into_owned());
        Ok(ComputerResult { output, failed, changes, changed_in, pictures, ..Default::default() })
    }

    /// In a sandbox it only reaches the folder and what somebody has allowed, so nobody is asked.
    async fn run_python(
        &self,
        folder: &Path,
        step: &Step,
        input: PythonScript,
        others: Option<Elsewhere>,
    ) -> Result<String, String> {
        let PythonScript { purpose, code, packages, seconds } = input;
        let is_the_hub = self.folders.is_the_hub();
        let command = "python script.py".into();
        let shown = computer::Program { command, purpose, seconds, ..computer::Program::default() };
        let (python, folder, folder_too) = (self.python.clone(), folder.to_owned(), folder);
        let is_lent = self.folders.space().is_some();
        let begin = async move |tell: Tell| {
            let ready = python.prepare(&packages, |text| tell.tell(text)).await.map_err(|error| error.to_string())?;
            let name = blake3::hash(folder.as_os_str().as_encoded_bytes()).to_hex();
            let script = Script { name: &format!("PrivateHomeHub.{}", &name[..16]), code: &code, folder: &folder };
            let (mut program, home) = ready.script(&script).map_err(cannot_start)?;
            let Some(others) = others else {
                return Process::start(without_sandbox(&program), false, Some(Box::new(home))).map_err(cannot_start);
            };
            if is_the_hub {
                program.most_memory = room::memory();
            } else if hub_shell::has_sandbox() {
                program.keeps = hub_shell::kept_in(&folder);
                program.reads.extend(others.reads.into_iter().filter(|other| !hub_shell::is_personal(other)));
            }
            program.makes_no_links = is_lent;
            let mut process = Process::start_in_sandbox(&program, Some(Box::new(home))).map_err(cannot_start)?;
            if cfg!(windows) {
                process.stderr = process.stderr.map(without_warning);
            }
            Ok(process)
        };
        if !is_the_hub {
            return self.commands.run(step, &shown, begin).await;
        }
        // It has other things to do, and nothing goes on there that nobody waits for.
        let seconds = seconds.unwrap_or(commands::USUAL).clamp(1, commands::LONGEST);
        let shown = computer::Program { seconds: Some(commands::LONGEST), ..shown };
        tokio::select! {
            result = self.commands.run(step, &shown, begin) => result,
            () = tokio::time::sleep(Duration::from_secs(seconds)) => Err(format!(
                "[Stopped after {seconds} seconds. Give it more `seconds`, 1800 at most, or make it faster]"
            )),
            () = room::is_gone(folder_too) => Err("[Stopped, because the hub is running out of storage]".into()),
        }
    }
}

/// Python says on Windows that it cannot see where it really is. That is how it should be in a sandbox.
fn without_warning(from: hub_shell::Output) -> hub_shell::Output {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    const WARNING: &[u8] = b"Failed to find real location of ";
    let (mut to, rest) = tokio::io::duplex(16 * 1024);
    tokio::spawn(async move {
        let (mut from, mut line) = (BufReader::new(from), Vec::new());
        from.read_until(b'\n', &mut line).await?;
        if !line.starts_with(WARNING) {
            to.write_all(&line).await?;
        }
        tokio::io::copy(&mut from, &mut to).await
    });
    Box::new(rest)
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

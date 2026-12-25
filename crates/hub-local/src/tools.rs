//! What the AI can do on this computer. Nothing here needs the hub.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use hub_client::protocol::ai::{
    computer::{self, FileChange},
    computers::{ComputerCall, ComputerResult, Step},
};
use uuid::Uuid;

use crate::{
    Outcome,
    commands::Commands,
    desk::Desk,
    files::{self, Place},
    folders::Folders,
    history::{self, History},
    lock,
    pages::Pages,
    read, said,
};

pub struct Tools {
    pub folders: Arc<Folders>,
    pub history: Option<Arc<History>>,
    pub commands: Commands,
    pub pages: Pages,
    pub desks: Mutex<HashMap<Uuid, Arc<Desk>>>,
}

impl Tools {
    pub fn desk(&self, conversation: Uuid) -> Arc<Desk> {
        lock(&self.desks).entry(conversation).or_default().clone()
    }

    pub async fn perform(&self, call: ComputerCall) -> Outcome {
        let folder = PathBuf::from(&call.folder);
        let Some(freedom) = self.folders.freedom(&folder) else {
            return Err("The person hasn't selected this folder on this computer. They can do that in the app".into());
        };
        let desk = self.desk(call.conversation);
        let (step, answer) = (Step { conversation: call.conversation, call: call.call }, call.answer);
        let input = call.input;
        let work: fn(&Place, serde_json::Value) -> Outcome = match call.name.as_str() {
            "list_files" => |here, input| files::list(here, &read(input)?),
            "read_file" => |here, input| files::read(here, &read(input)?),
            "search_files" => |here, input| files::search(here, &read(input)?),
            "write_file" => |here, input| files::write(here, &read(input)?),
            "edit_file" => |here, input| files::edit(here, &read(input)?),
            "run_command" => {
                let result = self.run(&folder, step.clone(), read(input)?).await;
                if result.as_ref().is_ok_and(|result| !result.changes.is_empty()) {
                    self.pages.changed(step.conversation, &folder).await;
                }
                return result;
            }
            "use_page" => {
                return self.pages.use_page(step.conversation, &folder, freedom, &read(input)?).await;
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
        let (history, conversation, here) = (self.history.clone(), step.conversation, folder.clone());
        let work =
            move || work(&Place { folder: &here, desk: &desk, history: history.as_deref(), step, answer }, input);
        let result = tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())??;
        if !result.changes.is_empty() {
            self.pages.changed(conversation, &folder).await;
        }
        Ok(result)
    }

    async fn run(&self, folder: &Path, step: Step, input: computer::Program) -> Outcome {
        let look = async |work: fn(&History, &Path, &Step) -> Vec<FileChange>| {
            let Some(history) = self.history.clone() else { return Vec::new() };
            let (folder, step) = (folder.to_owned(), step.clone());
            tokio::task::spawn_blocking(move || work(&history, &folder, &step)).await.unwrap_or_default()
        };
        look(|history, folder, _| {
            history.look(folder);
            Vec::new()
        })
        .await;
        let result = self.commands.run(folder, &step, &input).await;
        let changes = look(History::look_again).await;
        let (mut output, failed) = match result {
            Ok(output) => (output, false),
            Err(output) => (output, true),
        };
        if !changes.is_empty() {
            output = format!(
                "{}
[Changed: {}]",
                output.trim_end(),
                history::in_words(&changes)
            );
        }
        Ok(ComputerResult { output, failed, changes, ..Default::default() })
    }
}

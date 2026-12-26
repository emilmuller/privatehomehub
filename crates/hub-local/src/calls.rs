//! What the hub has asked this computer to do, for when the app ends in the middle of it or the hub cannot be reached
//! afterwards.
//!
//! The hub gives a computer that comes back everything that has no result yet. What would do harm a second time, such as a
//! command that publishes something, is written down here before it begins, so it never begins twice. What came of it stays
//! until the hub has it, however long that takes. What a command prints goes into a file next to it while it runs.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use hub_client::protocol::ai::{
    computer::ComputerNews,
    computers::{ComputerResult, Step},
};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition, WriteTransaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{history::Trouble, printed::end_of_file};

/// By the id of the call.
const CALLS: TableDefinition<u128, &[u8]> = TableDefinition::new("calls");
/// Commands that go on while the AI does something else, by the call that began them.
const GOING: TableDefinition<(u128, &str), &[u8]> = TableDefinition::new("going");
/// What happened by itself and the hub hasn't heard yet.
const NEWS: TableDefinition<u128, &[u8]> = TableDefinition::new("news");

type Result<T> = std::result::Result<T, Trouble>;

pub struct Calls {
    book: Database,
    /// For what commands print.
    printed: PathBuf,
}

#[derive(Serialize, Deserialize)]
enum Call {
    Begun(Step),
    Ended(ComputerResult),
}

/// Something for the AI in a conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Letter {
    pub conversation: Uuid,
    pub news: ComputerNews,
}

/// A command that went on in the background.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Going {
    pub conversation: Uuid,
    pub call: String,
    pub number: u32,
    pub command: String,
    /// The AI goes on once it is over. Otherwise it is something like a server.
    pub is_awaited: bool,
}

/// Everything from before this program began that the hub doesn't know yet.
#[derive(Default)]
pub struct Earlier {
    pub results: Vec<(Uuid, ComputerResult)>,
    pub news: Vec<(Uuid, Letter)>,
}

/// Whether nothing is different afterwards, so that it can be done again. Everything else is written down.
pub fn only_looks(name: &str) -> bool {
    matches!(name, "list_files" | "read_file" | "search_files" | "look_at_command")
}

/// The file for what a command prints.
pub fn printed_by(folder: &Path, step: &Step) -> PathBuf {
    // The AI chooses the name of the call, and it could be anything.
    let name = blake3::hash(format!("{} {}", step.conversation, step.call).as_bytes());
    folder.join(name.to_hex().as_str()).with_extension("txt")
}

/// Files are not for the threads that everything else runs on.
pub async fn write_down<T: Send + 'static>(
    book: Option<Arc<Calls>>,
    what: impl FnOnce(&Calls) -> Result<T> + Send + 'static,
) -> Option<T> {
    let book = book?;
    let written = tokio::task::spawn_blocking(move || what(&book)).await.ok()?;
    written.inspect_err(|error| tracing::warn!("What the hub asked for cannot be written down: {error}")).ok()
}

impl Calls {
    pub fn open(file: &Path) -> Result<Self> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        let book = Database::create(file)?;
        let write = book.begin_write()?;
        write.open_table(CALLS)?;
        write.open_table(GOING)?;
        write.open_table(NEWS)?;
        write.commit()?;
        Ok(Self { book, printed: file.with_extension("printed") })
    }

    /// Where commands keep what they print, see [`printed_by`].
    pub fn printed(&self) -> &Path {
        &self.printed
    }

    /// Has to be done before the call does anything.
    pub fn begins(&self, id: Uuid, step: Step) -> Result<()> {
        self.keep(id, &Call::Begun(step))
    }

    pub fn ended(&self, id: Uuid, result: ComputerResult) -> Result<()> {
        self.keep(id, &Call::Ended(result))
    }

    fn keep(&self, id: Uuid, call: &Call) -> Result<()> {
        let call = serde_json::to_vec(call)?;
        self.write(|write| Ok(drop(write.open_table(CALLS)?.insert(id.as_u128(), &*call)?)))
    }

    /// The hub has the result, or nobody needs it any more.
    pub fn is_settled(&self, id: Uuid) -> Result<()> {
        self.write(|write| Ok(drop(write.open_table(CALLS)?.remove(id.as_u128())?)))
    }

    /// What happened while this program did not run, or before it could tell the hub. Commands ended together with it.
    pub fn earlier(&self) -> Result<Earlier> {
        let mut results = Vec::new();
        for row in self.book.begin_read()?.open_table(CALLS)?.iter()? {
            let (id, call) = row?;
            let result = match serde_json::from_slice(call.value()) {
                Ok(Call::Ended(result)) => result,
                Ok(Call::Begun(step)) => self.cut_off(Some(&step)),
                // Another version wrote it, but it has begun in any case.
                Err(_) => self.cut_off(None),
            };
            results.push((Uuid::from_u128(id.value()), result));
        }
        let going: Vec<Going> = self.write(|write| {
            let mut table = write.open_table(GOING)?;
            let all = table.iter()?.flatten().filter_map(|(_, going)| serde_json::from_slice(going.value()).ok());
            let all = all.collect();
            table.retain(|_, _| false)?;
            Ok(all)
        })?;
        for going in going {
            self.happened(Uuid::now_v7(), &self.ended_with_the_app(&going))?;
        }
        let mut news = Vec::new();
        for row in self.book.begin_read()?.open_table(NEWS)?.iter()? {
            let (id, letter) = row?;
            news.extend(serde_json::from_slice(letter.value()).map(|letter| (Uuid::from_u128(id.value()), letter)));
        }
        let _ = fs::remove_dir_all(&self.printed);
        Ok(Earlier { results, news })
    }

    fn cut_off(&self, step: Option<&Step>) -> ComputerResult {
        let mut output = "This was interrupted, because the app or the computer was switched off in the middle of it. \
                          It may have taken effect in part. Check that before you do it again."
            .to_owned();
        if let Some(printed) = step.and_then(|step| end_of_file(&printed_by(&self.printed, step))) {
            output += &format!("\n\nThe end of its output until then:\n{printed}");
        }
        ComputerResult { output, failed: true, ..Default::default() }
    }

    fn ended_with_the_app(&self, going: &Going) -> Letter {
        let Going { conversation, call, number, command, is_awaited } = going;
        let mut text =
            format!("Command {number} (`{command}`) ended, because the app was closed or restarted on that computer.");
        let step = Step { conversation: *conversation, call: call.clone() };
        if let Some(printed) = end_of_file(&printed_by(&self.printed, &step)) {
            text += &format!(" The end of its output:\n{printed}");
        }
        Letter { conversation: *conversation, news: ComputerNews { text, now: *is_awaited } }
    }

    /// Something that the hub should hear, however long it is away.
    pub fn happened(&self, id: Uuid, letter: &Letter) -> Result<()> {
        let letter = serde_json::to_vec(letter)?;
        self.write(|write| Ok(drop(write.open_table(NEWS)?.insert(id.as_u128(), &*letter)?)))
    }

    /// The hub has heard it.
    pub fn is_heard(&self, id: Uuid) -> Result<()> {
        self.write(|write| Ok(drop(write.open_table(NEWS)?.remove(id.as_u128())?)))
    }

    pub fn goes_on(&self, going: &Going) -> Result<()> {
        let key = (going.conversation.as_u128(), &*going.call);
        let going = serde_json::to_vec(going)?;
        self.write(|write| Ok(drop(write.open_table(GOING)?.insert(key, &*going)?)))
    }

    pub fn is_over(&self, step: &Step) -> Result<()> {
        let _ = fs::remove_file(printed_by(&self.printed, step));
        let key = (step.conversation.as_u128(), &*step.call);
        self.write(|write| Ok(drop(write.open_table(GOING)?.remove(key)?)))
    }

    fn write<T>(&self, write: impl FnOnce(&WriteTransaction) -> Result<T>) -> Result<T> {
        let transaction = self.book.begin_write()?;
        let done = write(&transaction)?;
        transaction.commit()?;
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::printed::{Copy, Printed};

    #[test]
    fn what_was_begun_is_known_after_a_restart() {
        let place = tempfile::tempdir().unwrap();
        let open = || Calls::open(&place.path().join("config/calls.redb")).unwrap();
        let [cut, done, settled] = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
        let conversation = Uuid::now_v7();
        let step = |call: &str| Step { conversation, call: call.into() };
        let calls = open();
        for (id, call) in [(cut, "a"), (done, "b"), (settled, "c")] {
            calls.begins(id, step(call)).unwrap();
        }
        let print = |call: &str, text: &str| {
            let mut copy = Copy::new(printed_by(calls.printed(), &step(call)));
            copy.add(text.as_bytes(), &Printed::default());
        };
        print("a", "Uploading 1 of 2\n");
        let result = ComputerResult { output: "built".into(), ..Default::default() };
        calls.ended(done, result.clone()).unwrap();
        calls.ended(settled, result).unwrap();
        calls.is_settled(settled).unwrap();
        for (call, number) in [("d", 1), ("e", 2)] {
            let going =
                Going { conversation, call: call.into(), number, command: "npm run dev".into(), is_awaited: false };
            calls.goes_on(&going).unwrap();
            print(call, "Ready\n");
        }
        calls.is_over(&step("e")).unwrap();
        drop(calls);

        let calls = open();
        let Earlier { results, news } = calls.earlier().unwrap();
        let [(first, cut_off), (second, built)] = &results[..] else { panic!("{results:?}") };
        assert_eq!((*first, *second), (cut, done));
        assert!(cut_off.failed && cut_off.output.ends_with("until then:\nUploading 1 of 2\n"), "{cut_off:?}");
        assert!(!built.failed && built.output == "built", "{built:?}");
        let [(id, letter)] = &news[..] else { panic!("{news:?}") };
        assert!(letter.news.text.starts_with("Command 1 (`npm run dev`) ended"), "{letter:?}");
        assert!(!letter.news.now && letter.news.text.ends_with("\nReady\n"), "{letter:?}");
        // It stays until the hub has heard it.
        assert_eq!(calls.earlier().unwrap().news[0].0, *id);
        calls.is_heard(*id).unwrap();
        assert!(calls.earlier().unwrap().news.is_empty());
    }
}

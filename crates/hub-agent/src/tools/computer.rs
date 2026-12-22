//! Tools that work on the person's own computer. The app there does the work, see the crate `hub-local`. What
//! changes something there always needs permission.

use hub_protocol::ai::{
    WaitsFor,
    computer::{Edit, FileAt, FindIn, FolderAt, NewFile, Program},
};

use super::{Failure, Job, Output, Request, Work};
use crate::books::Talk;

fn device(work: &Work) -> Option<WaitsFor> {
    work.talk.shown.computer.as_ref().map(|computer| WaitsFor::Computer { device_id: computer.device_id })
}

/// Permissions are for one folder on one computer.
fn request(work: &Work, what: &str, question: String, details: String, can_always: bool) -> Option<Request> {
    let computer = work.talk.shown.computer.as_ref()?;
    let key = format!("computer:{}:{}:{what}", computer.device_id, computer.folder);
    Some(Request { key, question, details, can_always })
}

fn place(work: &Work) -> &str {
    work.talk.shown.computer.as_ref().map(|computer| computer.name.as_str()).unwrap_or("your computer")
}

macro_rules! on_the_computer {
    ($job:ident, $input:ty, $name:literal, $changes:literal, $about:literal, $title:expr, $permission:expr) => {
        pub struct $job;

        impl Job for $job {
            type Input = $input;
            const NAME: &'static str = $name;
            const ABOUT: &'static str = $about;
            const CHANGES: bool = $changes;

            fn title(input: &Self::Input) -> String {
                let title: fn(&$input) -> String = $title;
                title(input)
            }

            fn is_offered(talk: &Talk) -> bool {
                talk.shown.computer.is_some()
            }

            async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
                let permission: fn(&Work, &$input) -> Option<Request> = $permission;
                Ok(permission(work, input))
            }

            fn waits_for(work: &Work, _: &Self::Input) -> Option<WaitsFor> {
                device(work)
            }

            async fn run(_: &Work, _: Self::Input) -> Result<Output, Failure> {
                Err(Failure("Tools for the computer have to be called directly, not from a script".into()))
            }
        }
    };
}

on_the_computer!(
    ListFiles,
    FolderAt,
    "list_files",
    false,
    "Lists files and folders on the person's computer, inside the folder of this conversation. Leaves out what \
     .gitignore leaves out.",
    |input| if input.path.is_empty() { "Looking at the folder".into() } else { format!("Looking into {}", input.path) },
    |_, _| None
);

on_the_computer!(
    ReadFile,
    FileAt,
    "read_file",
    false,
    "Reads a text file on the person's computer, with line numbers.",
    |input| format!("Reading {}", input.path),
    |_, _| None
);

on_the_computer!(
    SearchFiles,
    FindIn,
    "search_files",
    false,
    "Searches the contents of files on the person's computer with a regular expression.",
    |input| format!("Searching files for “{}”", input.pattern),
    |_, _| None
);

on_the_computer!(
    WriteFile,
    NewFile,
    "write_file",
    true,
    "Creates a file on the person's computer or replaces it. To change a part of a file, use edit_file.",
    |input| format!("Writing {}", input.path),
    |work, input| request(work, "write", format!("Write {} on {}?", input.path, place(work)), input.text.clone(), true)
);

on_the_computer!(
    EditFile,
    Edit,
    "edit_file",
    true,
    "Replaces a piece of text in a file on the person's computer. Read the file first. The old text must occur \
     exactly once, so include enough of what is around it.",
    |input| format!("Changing {}", input.path),
    |work, input| {
        let details = format!("Instead of:\n{}\n\nIt will say:\n{}", input.old, input.new);
        request(work, "write", format!("Change {} on {}?", input.path, place(work)), details, true)
    }
);

on_the_computer!(
    RunCommand,
    Program,
    "run_command",
    true,
    "Runs a command on the person's computer, in the folder of this conversation. On Windows it is PowerShell, \
     elsewhere sh. It ends after two minutes at the latest unless you allow more.",
    |input| match input.purpose.trim().trim_end_matches('.') {
        "" => format!("Running {}", input.command),
        purpose => purpose.into(),
    },
    |work, input| {
        let question = format!("Run this on {}? {}", place(work), input.purpose);
        request(work, "run", question, input.command.clone(), false)
    }
);

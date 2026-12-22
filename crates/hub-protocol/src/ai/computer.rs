//! What the AI can ask an app to do on the computer it runs on. The name of a [`ComputerCall`](super::ComputerCall)
//! decides which of these its input is. The comments are read by the AI.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// `list_files`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FolderAt {
    /// Relative to the folder of this conversation. Empty for the folder itself.
    #[serde(default)]
    pub path: String,
    /// How many levels of folders to show. 1 when left out.
    #[serde(default)]
    pub depth: Option<usize>,
}

/// `read_file`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileAt {
    /// Relative to the folder of this conversation.
    pub path: String,
    /// The first line to read, counted from 1.
    #[serde(default)]
    pub from_line: Option<usize>,
    /// How many lines to read. 1000 when left out.
    #[serde(default)]
    pub lines: Option<usize>,
}

/// `search_files`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FindIn {
    /// Regular expression. Start it with (?i) to ignore upper and lower case.
    pub pattern: String,
    /// Folder or file to search. Everything when empty.
    #[serde(default)]
    pub path: String,
    /// Only files whose name or path fits, such as `*.md`.
    #[serde(default)]
    pub files: Option<String>,
}

/// `write_file`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NewFile {
    /// Relative to the folder of this conversation. Missing folders are created.
    pub path: String,
    /// The complete text of the file.
    pub text: String,
}

/// `edit_file`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Edit {
    /// Relative to the folder of this conversation.
    pub path: String,
    /// The exact text to replace.
    pub old: String,
    /// What it should be instead.
    pub new: String,
}

/// `run_command`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Program {
    pub command: String,
    /// What it does, in a few words for somebody who does not know commands.
    #[serde(default)]
    pub purpose: String,
    /// How long it may take, 3600 at most.
    #[serde(default)]
    pub seconds: Option<u64>,
}

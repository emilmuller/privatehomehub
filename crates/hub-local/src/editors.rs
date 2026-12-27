//! The programs that people write code with, so that they can go on there.

use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::LazyLock,
};

/// The program, what it is called, and what it wants to hear before a file with a line.
const KNOWN: [(&str, &str, &[&str]); 5] = [
    ("code", "VS Code", &["--goto"]),
    ("cursor", "Cursor", &["--goto"]),
    ("windsurf", "Windsurf", &["--goto"]),
    ("zed", "Zed", &[]),
    ("subl", "Sublime Text", &[]),
];

pub struct CodeEditor {
    name: &'static str,
    program: PathBuf,
    before: &'static [&'static str],
}

/// The first one that is installed. Looking for it the first time takes a moment.
pub fn code_editor() -> Option<&'static CodeEditor> {
    static FOUND: LazyLock<Option<CodeEditor>> = LazyLock::new(|| {
        KNOWN
            .into_iter()
            .find_map(|(program, name, before)| Some(CodeEditor { name, program: hub_shell::find(program)?, before }))
    });
    FOUND.as_ref()
}

impl CodeEditor {
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Shows a file there, at this line of it.
    pub fn open(&self, file: &Path, line: usize) -> io::Result<()> {
        let mut place = file.as_os_str().to_owned();
        place.push(format!(":{line}"));
        let mut command = Command::new(&self.program);
        command.args(self.before).arg(place);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, hub_shell::NO_WINDOW);
        let mut child = command.spawn()?;
        // It is over once the window is open. Without this, Unix would keep what is left of it.
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

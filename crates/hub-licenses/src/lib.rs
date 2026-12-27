//! The licenses of our programs and of everything in them that others made. Nearly all of those licenses ask for one thing:
//! that whoever gets the program also gets their text, and the name of whoever made it.
//!
//! `build.rs` collects them, so nobody has to think of it when a package is added. What isn't a package, such as a font
//! or a table of places, stands in a file `LICENSES.md` in the crate that has it. See the one of `hub-ui` for how.

mod shape;

use std::{
    io::{self, Write},
    sync::LazyLock,
};

pub use shape::{Licenses, Work};

static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/licenses.json.zst"));

/// Unpacks them the first time, which takes a moment.
pub fn licenses() -> &'static Licenses {
    static LICENSES: LazyLock<Licenses> = LazyLock::new(|| {
        let json = zstd::decode_all(PACKED).expect("the build has packed it");
        serde_json::from_slice(&json).expect("the build has written it")
    });
    &LICENSES
}

/// Prints them, for a program without a window.
pub fn print() -> io::Result<()> {
    match licenses().write(io::BufWriter::new(io::stdout().lock())) {
        // Whoever reads them page by page doesn't have to read all of them.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        done => done,
    }
}

impl Licenses {
    /// The licenses of one work.
    pub fn of(&self, work: &Work) -> impl Iterator<Item = &str> {
        work.texts.iter().map(|text| self.texts[*text].as_str())
    }

    /// Writes all of it as one long text: first whose work there is, then every license with those it is for.
    pub fn write(&self, mut into: impl Write) -> io::Result<()> {
        writeln!(into, "Private Home Hub is open source and includes the following software.\n")?;
        for work in &self.works {
            writeln!(into, "{}", work.title())?;
            let details = [Some(&work.license), work.by.as_ref(), work.source.as_ref()];
            for detail in details.into_iter().flatten() {
                writeln!(into, "    {detail}")?;
            }
        }
        for (index, text) in self.texts.iter().enumerate() {
            let of: Vec<String> =
                self.works.iter().filter(|work| work.texts.contains(&index)).map(Work::title).collect();
            writeln!(into, "\n{}\n{}\n\n{text}", "=".repeat(80), of.join(", "))?;
        }
        into.flush()
    }
}

impl Work {
    /// Its name and version.
    pub fn title(&self) -> String {
        match &self.version {
            Some(version) => format!("{} {version}", self.name),
            None => self.name.clone(),
        }
    }
}

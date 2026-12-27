//! Opens archives that strangers made. Nothing from them is ever written to a disk, only what belongs to a skill or to
//! instructions is kept, and an archive that tries to reach outside of itself is not opened at all.

use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};

use flate2::read::GzDecoder;

use crate::Error;

/// What is kept from an archive.
pub type Folder = BTreeMap<String, Vec<u8>>;

/// How large everything together may be before it was packed. Archives can claim to be tiny.
const MOST_READ: u64 = 1024 * 1024 * 1024;
const MOST_FILES: usize = 200_000;
/// How long the path of a file may be.
const LONGEST: usize = 500;

pub struct Archive {
    bytes: Vec<u8>,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    TarGz,
    Zip,
}

/// Something in an archive that is about to be read.
pub struct Entry<'a> {
    pub path: String,
    pub size: u64,
    /// Where it leads, if it only stands for another file.
    pub leads_to: Option<String>,
    read: &'a mut dyn Read,
}

impl Entry<'_> {
    pub fn read(self) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        // The size is only what the archive says about itself.
        self.read.take(self.size).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

impl Archive {
    /// Gives the bytes back if this is no archive.
    pub fn new(bytes: Vec<u8>) -> Result<Self, Vec<u8>> {
        match bytes.as_slice() {
            [0x1f, 0x8b, ..] => Ok(Self { bytes, kind: Kind::TarGz }),
            [b'P', b'K', 3, 4, ..] => Ok(Self { bytes, kind: Kind::Zip }),
            _ => Err(bytes),
        }
    }

    /// Shows every file to `see`. Returns the commit that the archive was made from, if it says so.
    pub fn walk(&self, mut see: impl FnMut(Entry) -> std::io::Result<()>) -> Result<Option<String>, Error> {
        match self.kind {
            Kind::TarGz => self.walk_tar(&mut see),
            Kind::Zip => self.walk_zip(&mut see).map(|()| None),
        }
    }

    fn walk_tar(&self, see: &mut dyn FnMut(Entry) -> std::io::Result<()>) -> Result<Option<String>, Error> {
        let mut archive = tar::Archive::new(GzDecoder::new(Cursor::new(&self.bytes)).take(MOST_READ));
        let mut commit = None;
        for (count, entry) in archive.entries().map_err(broken)?.enumerate() {
            let mut entry = entry.map_err(broken)?;
            if count > MOST_FILES {
                return Err(too_large());
            }
            let kind = entry.header().entry_type();
            if kind.is_pax_global_extensions() {
                let mut text = String::new();
                // Git writes the commit there.
                if entry.by_ref().take(1024).read_to_string(&mut text).is_ok() {
                    commit = text.lines().find_map(|line| line.split_once("comment=")).map(|(_, commit)| commit.into());
                }
                continue;
            }
            if !(kind.is_file() || kind.is_symlink() || kind.is_hard_link()) {
                continue;
            }
            let path = inside(&String::from_utf8_lossy(&entry.path_bytes()))?;
            let to = entry.link_name_bytes().map(|to| String::from_utf8_lossy(&to).into_owned());
            let leads_to = match to {
                Some(to) if kind.is_hard_link() => Some(inside(&to)?),
                Some(to) => match leading(&path, &to) {
                    Some(to) => Some(to),
                    // It leads out of the archive, so there is nothing behind it.
                    None => continue,
                },
                None => None,
            };
            see(Entry { path, size: entry.size(), leads_to, read: &mut entry }).map_err(broken)?;
        }
        Ok(commit)
    }

    fn walk_zip(&self, see: &mut dyn FnMut(Entry) -> std::io::Result<()>) -> Result<(), Error> {
        let mut archive = zip::ZipArchive::new(Cursor::new(&self.bytes)).map_err(broken)?;
        if archive.len() > MOST_FILES {
            return Err(too_large());
        }
        let mut read = 0;
        for at in 0..archive.len() {
            let mut entry = archive.by_index(at).map_err(broken)?;
            if entry.is_dir() {
                continue;
            }
            // Some programs on Windows write their own kind of slash.
            let path = inside(&entry.name().map_err(broken)?.replace('\\', "/"))?;
            read += entry.size();
            if read > MOST_READ {
                return Err(too_large());
            }
            let mut leads_to = None;
            if entry.is_symlink() {
                let mut to = String::new();
                entry.by_ref().take(LONGEST as u64).read_to_string(&mut to).map_err(broken)?;
                let Some(to) = leading(&path, &to) else { continue };
                leads_to = Some(to);
            }
            see(Entry { path, size: entry.size(), leads_to, read: &mut entry }).map_err(broken)?;
        }
        Ok(())
    }
}

/// The path of a file, if it is one in the archive.
fn inside(path: &str) -> Result<String, Error> {
    let parts: Vec<&str> = path.split('/').filter(|part| !matches!(*part, "" | ".")).collect();
    let is_outside = path.starts_with('/') || parts.contains(&"..") || parts.first().is_some_and(|it| it.contains(':'));
    if is_outside || path.contains(['\0', '\\']) || path.len() > LONGEST {
        return Err(Error::Invalid(
            "The hub doesn't open this archive, because it has files in it that would end up somewhere else".into(),
        ));
    }
    Ok(parts.join("/"))
}

/// The file that a link in an archive stands for. `None` if that is not in the archive.
pub fn leading(from: &str, to: &str) -> Option<String> {
    if to.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in to.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn broken(error: impl std::fmt::Display) -> Error {
    tracing::debug!("An archive can't be opened: {error}");
    Error::Invalid("This archive is damaged and can't be opened".into())
}

fn too_large() -> Error {
    Error::Invalid("This archive is too large".into())
}

#[cfg(test)]
pub mod tests {
    use std::io::Write;

    use flate2::{Compression, write::GzEncoder};

    use super::*;

    /// An archive the way GitHub makes them, with everything in one folder.
    pub fn tar(files: &[(&str, &str)], links: &[(&str, &str)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let comment = "52 comment=0123456789abcdef0123456789abcdef01234567\n";
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(tar::EntryType::XGlobalHeader);
        header.set_size(comment.len() as u64);
        builder.append_data(&mut header, "pax_global_header", comment.as_bytes()).expect("written");
        for (path, text) in files {
            let mut header = tar::Header::new_ustar();
            header.set_size(text.len() as u64);
            // Written by hand, because the library refuses paths that lead out.
            let name = path.as_bytes();
            header.as_mut_bytes()[..name.len()].copy_from_slice(name);
            header.set_cksum();
            builder.append(&header, text.as_bytes()).expect("written");
        }
        for (path, to) in links {
            let mut header = tar::Header::new_ustar();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            builder.append_link(&mut header, path, to).expect("written");
        }
        builder.into_inner().and_then(GzEncoder::finish).expect("written")
    }

    pub fn zip(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (path, text) in files {
            zip.start_file(*path, zip::write::SimpleFileOptions::default()).expect("written");
            zip.write_all(text.as_bytes()).expect("written");
        }
        zip.finish().expect("written").into_inner()
    }

    type Seen = Vec<(String, Option<String>, String)>;

    fn seen(bytes: Vec<u8>) -> Result<(Seen, Option<String>), Error> {
        let mut all = Vec::new();
        let commit = Archive::new(bytes).ok().expect("it is an archive").walk(|entry| {
            let (path, to) = (entry.path.clone(), entry.leads_to.clone());
            all.push((path, to, String::from_utf8_lossy(&entry.read()?).into_owned()));
            Ok(())
        })?;
        Ok((all, commit))
    }

    #[test]
    fn archives_show_their_files_and_nothing_outside() {
        let links = [("a/CLAUDE.md", "docs/../AGENTS.md"), ("a/keys", "../../.ssh/id"), ("a/etc", "/etc/passwd")];
        let (all, commit) = seen(tar(&[("a/AGENTS.md", "Hi")], &links)).expect("it can be opened");
        let file = ("a/AGENTS.md".to_owned(), None, "Hi".to_owned());
        assert_eq!(all, [file.clone(), ("a/CLAUDE.md".into(), Some("a/AGENTS.md".into()), String::new())]);
        assert_eq!(commit.as_deref(), Some("0123456789abcdef0123456789abcdef01234567"));
        assert_eq!(seen(zip(&[("a\\AGENTS.md", "Hi")])).expect("it can be opened").0, [file]);
        for path in ["../x", "a/../../x", "/etc/x", "C:/x"] {
            assert!(seen(tar(&[(path, "x")], &[])).is_err(), "{path}");
            assert!(seen(zip(&[(path, "x")])).is_err(), "{path}");
        }
        assert!(Archive::new(b"---\nname: x\n---".to_vec()).is_err());
        assert!(seen([&[0x1f, 0x8b][..], b"nonsense"].concat()).is_err());
    }
}

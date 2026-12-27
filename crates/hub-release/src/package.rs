use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

use aws_lc_rs::digest;
use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Programs that are installed and replaced together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Hub,
    App,
    /// What the AI works with on computers without the app.
    Helper,
    /// The relay that a home runs itself on a server.
    Relay,
    /// Something that a later version has.
    #[serde(other)]
    Other,
}

/// The programs of one part for one system, in one file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Package {
    pub part: Part,
    pub target: String,
    #[serde(flatten)]
    pub download: Download,
}

/// A file of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Download {
    /// The name of the file next to `release.json`, or a whole address.
    pub file: String,
    pub size: u64,
    /// SHA-256 of the file.
    pub fingerprint: String,
}

impl Part {
    pub fn name(self) -> &'static str {
        match self {
            Self::Hub => "hub",
            Self::App => "app",
            Self::Helper => "helper",
            Self::Relay => "relay",
            Self::Other => "other",
        }
    }
}

/// Puts files into a package, without their folders.
pub fn pack(files: &[&Path], package: &Path) -> Result<()> {
    let mut packed = zstd::Encoder::new(fs::File::create(package)?, 19)?;
    packed.long_distance_matching(true)?;
    packed.multithread(std::thread::available_parallelism().map_or(1, |threads| threads.get() as u32))?;
    let mut archive = tar::Builder::new(packed);
    for file in files {
        let name = file.file_name().ok_or_else(|| io::Error::other("a package is made of files"))?;
        let mut header = tar::Header::new_gnu();
        header.set_size(fs::metadata(file)?.len());
        header.set_mode(0o755);
        archive.append_data(&mut header, name, fs::File::open(file)?)?;
    }
    Ok(archive.into_inner()?.finish()?.sync_all()?)
}

/// Takes the programs out of a package that has been checked. `folder` is there only if all of it worked.
pub fn unpack(package: &Path, folder: &Path) -> Result<()> {
    unpack_from(fs::File::open(package)?, folder)
}

/// Like [`unpack`], for a package that is not a file of its own.
pub fn unpack_from(package: impl Read, folder: &Path) -> Result<()> {
    let parent = folder.parent().ok_or_else(|| io::Error::other("there isn't enough space for the update"))?;
    fs::create_dir_all(parent)?;
    let new = tempfile::Builder::new().prefix("unpacking-").tempdir_in(parent)?;
    let mut archive = tar::Archive::new(zstd::Decoder::new(package)?);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        // Packages are flat. Anything else was not made by `pack`.
        let name = path.file_name().filter(|name| Path::new(name) == path).ok_or(Error::Damaged)?;
        if !entry.header().entry_type().is_file() {
            return Err(Error::Damaged);
        }
        let mut file = fs::File::create(new.path().join(name))?;
        io::copy(&mut entry, &mut file)?;
        #[cfg(unix)]
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        file.sync_all()?;
    }
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    fs::rename(new.keep(), folder)?;
    Ok(())
}

/// The fingerprint and size of a file.
pub fn fingerprint(path: &Path) -> io::Result<(String, u64)> {
    let mut file = fs::File::open(path)?;
    let mut check = Check::new(io::sink());
    let mut buffer = vec![0; 1 << 20];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(check.finish()),
            read => check.write_all(&buffer[..read])?,
        }
    }
}

/// Works out the fingerprint of what is written.
pub(crate) struct Check<W> {
    to: W,
    hash: digest::Context,
    pub(crate) written: u64,
}

impl<W: Write> Check<W> {
    pub(crate) fn new(to: W) -> Self {
        Self { to, hash: digest::Context::new(&digest::SHA256), written: 0 }
    }

    pub(crate) fn finish(self) -> (String, u64) {
        (HEXLOWER.encode(self.hash.finish().as_ref()), self.written)
    }
}

impl<W: Write> Write for Check<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.to.write(bytes)?;
        self.hash.update(&bytes[..written]);
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_in_comes_out() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("homehub-server");
        fs::write(&program, "a program").unwrap();
        let package = folder.path().join("hub.tar.zst");
        pack(&[&program], &package).unwrap();
        let new = folder.path().join("new");
        // Whatever an earlier attempt has left goes away.
        fs::create_dir(&new).unwrap();
        fs::write(new.join("old"), "").unwrap();
        unpack(&package, &new).unwrap();
        assert_eq!(fs::read_to_string(new.join("homehub-server")).unwrap(), "a program");
        assert!(!new.join("old").exists());
    }

    #[test]
    fn nothing_lands_outside_of_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let package = folder.path().join("bad.tar.zst");
        let mut archive = tar::Builder::new(zstd::Encoder::new(fs::File::create(&package).unwrap(), 1).unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(0);
        archive.append_data(&mut header, "deeper/program", io::empty()).unwrap();
        archive.into_inner().unwrap().finish().unwrap();
        assert!(matches!(unpack(&package, &folder.path().join("new")), Err(Error::Damaged)));
        assert!(!folder.path().join("new").exists());
    }
}

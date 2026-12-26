use std::{
    fs::DirBuilder,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use uuid::Uuid;

/// The size of a file. A folder has none.
pub async fn size(path: impl AsRef<Path>) -> io::Result<u64> {
    let about = tokio::fs::metadata(path).await?;
    if about.is_dir() { Err(ErrorKind::IsADirectory.into()) } else { Ok(about.len()) }
}

/// Removes a folder with everything in it.
pub fn forget(folder: impl AsRef<Path>) {
    let _ = std::fs::remove_dir_all(folder);
}

/// A folder for as long as this is there. Nobody else on this computer gets into it.
pub struct Passing(PathBuf);

impl Passing {
    pub fn new() -> io::Result<Self> {
        let folder = std::env::temp_dir().join(format!("PrivateHomeHub-{}", Uuid::new_v4()));
        #[cfg_attr(not(unix), expect(unused_mut, reason = "folders of a person are private on Windows"))]
        let mut private = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
        private.create(&folder)?;
        Ok(Self(folder))
    }

    /// Where a file of this name goes.
    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Passing {
    fn drop(&mut self) {
        forget(&self.0);
    }
}

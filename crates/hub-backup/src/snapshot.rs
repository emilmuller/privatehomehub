use std::{
    fs,
    path::{Path, PathBuf},
};

use hub_blobs::Key;
use hub_postgres::Snapshots;

/// Restore points are copies of whole databases. A window this large notices that most of them are the same.
const WINDOW_LOG: u32 = 27;

/// Puts the hub's secrets and all databases into one compressed file.
pub async fn make(data: &Path, snapshots: Option<&Snapshots>, key: &Key) -> anyhow::Result<tempfile::TempPath> {
    let folder = data.join("backup");
    fs::create_dir_all(&folder)?;
    let (file, path) = tempfile::NamedTempFile::new_in(&folder)?.into_parts();
    let mut encoder = zstd::Encoder::new(file, 3)?;
    encoder.long_distance_matching(true)?;
    encoder.window_log(WINDOW_LOG)?;
    let mut archive = tar::Builder::new(encoder);
    archive.append_dir_all("secrets", data.join("secrets"))?;
    // What protects the key of the safe here means nothing on another computer, so it comes along sealed with the
    // recovery key. A safe that does not open must not keep the rest from being saved.
    match hub_safe::key_for_snapshot(&data.join("secrets/safe"), key) {
        Ok(Some((name, sealed))) => {
            let mut header = tar::Header::new_gnu();
            header.set_size(sealed.len() as u64);
            header.set_mode(0o600);
            archive.append_data(&mut header, Path::new("secrets/safe").join(name), sealed.as_slice())?;
        }
        Ok(None) => {}
        Err(error) => tracing::error!("The snapshot has no key for the safe: {error}"),
    }
    if let Some(snapshots) = snapshots {
        archive = snapshots.add_to(archive, Path::new("postgres")).await?;
    }
    tokio::task::spawn_blocking(move || archive.into_inner()?.finish()?.sync_all()).await??;
    Ok(path)
}

pub async fn unpack(snapshot: PathBuf, folder: PathBuf) -> anyhow::Result<()> {
    tokio::task::spawn_blocking(move || {
        let mut decoder = zstd::Decoder::new(fs::File::open(snapshot)?)?;
        decoder.window_log_max(WINDOW_LOG)?;
        let mut archive = tar::Archive::new(decoder);
        archive.set_preserve_permissions(true);
        archive.unpack(folder)?;
        Ok(())
    })
    .await?
}

//! How much of the hub a script may use up. The hub may be a small device, and its databases stop when the disk is full.

use std::{path::Path, time::Duration};

use sysinfo::{DiskRefreshKind, Disks, MemoryRefreshKind, RefreshKind, System};

/// In bytes. Half of what there is, or nothing if the system doesn't say.
pub fn memory() -> Option<u64> {
    let memory = RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram());
    let whole = System::new_with_specifics(memory).ok()?.total_memory();
    Some(whole / 2).filter(|half| *half > 0)
}

/// What has to stay free.
const LEAST: u64 = 2 * 1024 * 1024 * 1024;

/// Whether the disk with this folder is nearly full, or would be once this many bytes more have come.
pub fn is_full(folder: &Path, more: u64) -> bool {
    free(folder).is_some_and(|free| free < LEAST + more)
}

/// Returns once the disk with this folder is nearly full.
pub async fn is_gone(folder: &Path) {
    const EVERY: Duration = Duration::from_secs(1);
    loop {
        tokio::time::sleep(EVERY).await;
        let folder = folder.to_owned();
        if tokio::task::spawn_blocking(move || is_full(&folder, 0)).await.unwrap_or(false) {
            return;
        }
    }
}

/// None if nothing says which disk it is on.
fn free(folder: &Path) -> Option<u64> {
    let folder = folder.canonicalize().ok()?;
    let all = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage()).ok()?;
    let is_around = |place: &Path| place.canonicalize().is_ok_and(|place| folder.starts_with(place));
    let around = all.iter().filter(|disk| is_around(disk.mount_point()));
    Some(around.max_by_key(|disk| disk.mount_point().components().count())?.available_space())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_knows_what_is_left() {
        assert!(memory().is_some() && free(&std::env::temp_dir()).is_some_and(|free| free > 0));
    }
}

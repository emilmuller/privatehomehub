use std::path::PathBuf;

use gpui_kit::{App, Task};
use hub_client::{Error, protocol::safe_name};
use uuid::Uuid;

use crate::online;

/// Has a file brought here. In a browser that is a download, and the browser says how to open it.
pub(super) fn bring<F>(
    _: Uuid,
    name: &str,
    fetch: impl FnOnce(PathBuf) -> F + Send + 'static,
    cx: &mut App,
) -> Task<Result<PathBuf, Error>>
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let there = hub_disk::to_downloads(&safe_name(name));
    online(cx, async move { fetch(there.clone()).await.map(|()| there) })
}

/// What was downloaded belongs to whoever uses the browser.
pub(super) fn forget(_: &std::path::Path) {}

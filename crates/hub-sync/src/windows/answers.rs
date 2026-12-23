//! What Windows asks while people and programs use the files.

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use cloud_filter::{
    error::{CResult, CloudErrorKind},
    filter::{Request, StateWatchEvent, SyncFilter, info, ticket},
    utility::WriteAt,
};
use futures::StreamExt;
use hub_client::{Error, Session};
use tokio::{runtime::Handle, sync::mpsc::UnboundedSender, task::AbortHandle};

use super::{Label, lock};
use crate::place::{Node, Tag};

/// Windows takes content in pieces that begin at multiples of this.
const PAGE: usize = 4096;

/// How much goes to Windows at once. It waits a minute for the next piece, so it should come in time on a slow line.
const PIECE: usize = 1 << 20;

/// Programs often read a little at a time. Asking the hub each time would take long.
const AHEAD: u64 = 16 << 20;

/// What is being fetched, by file.
type Fetching = HashMap<i64, Vec<(Range<u64>, AbortHandle)>>;

pub struct Answers {
    pub session: Session,
    pub runtime: Handle,
    pub root: PathBuf,
    /// Folders in which something happened. `None` if everything has to be looked at.
    pub news: UnboundedSender<Option<String>>,
    pub fetching: Arc<Mutex<Fetching>>,
}

impl Answers {
    fn rel(&self, path: &Path) -> Option<String> {
        let path = path.strip_prefix(&self.root).ok()?;
        path.to_str().map(|path| path.replace('\\', "/"))
    }

    fn happened(&self, path: &Path) {
        let folder = path.parent().and_then(|folder| self.rel(folder));
        // It was the folder itself if there is none.
        let _ = self.news.send(Some(folder.unwrap_or_default()));
    }
}

fn reason(error: &Error) -> CloudErrorKind {
    match error {
        Error::Unreachable | Error::NotTheHub => CloudErrorKind::NetworkUnavailable,
        error if error.is_signed_out() => CloudErrorKind::AuthenticationFailed,
        _ => CloudErrorKind::Unsuccessful,
    }
}

async fn fetch(
    session: Session,
    tag: Tag,
    range: Range<u64>,
    size: u64,
    ticket: &ticket::FetchData,
) -> Result<(), CloudErrorKind> {
    let (Node::Item(id), Some(content)) = (tag.node, tag.content) else { return Err(CloudErrorKind::InvalidRequest) };
    let error = |error: Error| {
        tracing::debug!(%id, %error, "a file could not be fetched");
        reason(&error)
    };
    let mut arrives = Box::pin(session.content_of(id, &content.bytes(), range.clone()).await.map_err(error)?);
    let mut waiting: Vec<u8> = Vec::with_capacity(PIECE + (64 << 10));
    let mut at = range.start;
    while at < range.end {
        let next = arrives.next().await.transpose().map_err(error)?;
        let is_last = next.is_none();
        waiting.extend_from_slice(next.as_deref().unwrap_or_default());
        let ready = if is_last || at + waiting.len() as u64 >= range.end {
            waiting.len()
        } else if waiting.len() >= PIECE {
            waiting.len() / PAGE * PAGE
        } else {
            continue;
        };
        if ready == 0 {
            // The hub said that there is more.
            return Err(CloudErrorKind::NetworkUnavailable);
        }
        ticket.write_at(&waiting[..ready], at).map_err(|error| {
            // Nobody waits for it any more, most of the time.
            tracing::debug!(%id, %error, "Windows does not want what it asked for");
            CloudErrorKind::RequestCancelled
        })?;
        at += ready as u64;
        waiting.drain(..ready);
        let _ = ticket.report_progress(size, at);
    }
    Ok(())
}

impl SyncFilter for Answers {
    fn fetch_data(&self, request: Request, ticket: ticket::FetchData, info: info::FetchData) -> CResult<()> {
        let tag = Label::read(request.file_blob()).ok_or(CloudErrorKind::InvalidRequest)?.tag;
        let (needed, more, size) = (info.required_file_range(), info.optional_file_range(), request.file_size());
        let ahead = if more.contains(&needed.end) { more.end.min(needed.start + AHEAD) } else { needed.end };
        let range = needed.start..needed.end.max(ahead).min(size);
        tracing::debug!(
            path = %request.path().display(),
            by = ?request.process().map(|process| process.name()),
            is_wished = info.explicit_hydration(),
            ?needed,
            ?more,
            ?range,
            "Windows asks for content"
        );
        let (session, file, fetching) = (self.session.clone(), request.file_id(), self.fetching.clone());
        // Nothing can be said about it before it is in the list.
        let mut list = lock(&self.fetching);
        let task = self.runtime.spawn({
            let range = range.clone();
            async move {
                if let Err(reason) = fetch(session, tag, range.clone(), size, &ticket).await {
                    let _ = ticket.fail(reason);
                }
                let mut fetching = lock(&fetching);
                if let Some(ranges) = fetching.get_mut(&file) {
                    let this = tokio::task::id();
                    ranges.retain(|(_, task)| task.id() != this);
                    if ranges.is_empty() {
                        fetching.remove(&file);
                    }
                }
            }
        });
        list.entry(file).or_default().push((range, task.abort_handle()));
        Ok(())
    }

    fn cancel_fetch_data(&self, request: Request, info: info::CancelFetchData) {
        let unwanted = info.file_range();
        for (range, task) in lock(&self.fetching).get(&request.file_id()).into_iter().flatten() {
            if unwanted.start <= range.start && range.start < unwanted.end {
                task.abort();
            }
        }
    }

    // Whatever somebody does here is allowed. The hub hears of it in the next round, and can be asked to undo it.

    fn delete(&self, _: Request, ticket: ticket::Delete, _: info::Delete) -> CResult<()> {
        ticket.pass().map_err(|_| CloudErrorKind::Unsuccessful)
    }

    fn rename(&self, _: Request, ticket: ticket::Rename, _: info::Rename) -> CResult<()> {
        ticket.pass().map_err(|_| CloudErrorKind::Unsuccessful)
    }

    fn dehydrate(&self, _: Request, ticket: ticket::Dehydrate, _: info::Dehydrate) -> CResult<()> {
        ticket.pass().map_err(|_| CloudErrorKind::Unsuccessful)
    }

    fn state_changed(&self, event: StateWatchEvent) {
        match event {
            StateWatchEvent::Changed(paths) => {
                for path in paths {
                    self.happened(&path);
                }
            }
            StateWatchEvent::Stopped(error) => {
                tracing::warn!(%error, "Windows does not say any more what happens in the folder");
                let _ = self.news.send(None);
            }
        }
    }
}

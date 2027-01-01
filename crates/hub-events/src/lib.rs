//! Reads the events that a server sends one after another (server-sent events), from the hub, AI models and connectors.

use bytes::Bytes;
use eventsource_stream::Eventsource;
pub use eventsource_stream::{Event, EventStreamError};
use futures::{Stream, TryStreamExt};

/// A text may begin with this to say that it is UTF-8. `eventsource-stream` panics then (RUSTSEC-2026-0733), and in a
/// released hub that is the end of the whole program.
const MARK: &[u8] = b"\xEF\xBB\xBF";

/// The events in what a server sends, in pieces of any length.
pub fn events<E>(
    pieces: impl Stream<Item = Result<Bytes, E>>,
) -> impl Stream<Item = Result<Event, EventStreamError<E>>> {
    // What has come so far, while it could still be a mark.
    let mut start = Some(Vec::new());
    let without_mark = pieces.map_ok(move |piece| {
        let Some(mut so_far) = start.take() else { return piece };
        so_far.extend_from_slice(&piece);
        while so_far.starts_with(MARK) {
            so_far.drain(..MARK.len());
        }
        if MARK.starts_with(&so_far) {
            start = Some(so_far);
            return Bytes::new();
        }
        so_far.into()
    });
    without_mark.eventsource()
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use futures::{FutureExt, StreamExt, stream};

    use super::*;

    fn read(text: &[u8], length: usize) -> Vec<String> {
        let pieces: Vec<_> =
            text.chunks(length).map(|piece| Ok::<_, Infallible>(Bytes::copy_from_slice(piece))).collect();
        let data = |event: Result<Event, _>| std::future::ready(event.ok().map(|event| event.data));
        events(stream::iter(pieces)).filter_map(data).collect().now_or_never().unwrap()
    }

    #[test]
    fn a_mark_at_the_start_changes_nothing() {
        for start in ["", "\u{feff}", "\u{feff}\u{feff}"] {
            let text = format!("{start}data: één\n\ndata: \u{feff}two\n\n");
            for length in [1, 2, 3, 4, 100] {
                assert_eq!(read(text.as_bytes(), length), ["één", "\u{feff}two"], "{start:?} in pieces of {length}");
            }
        }
        for nothing in [&b""[..], b"\xEF\xBB", b"\xEF\xBB\xBF", b"\xEF\xBBdata: one\n\n"] {
            assert!(read(nothing, 1).is_empty());
        }
    }
}

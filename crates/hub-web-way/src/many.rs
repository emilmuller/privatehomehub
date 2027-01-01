//! Many streams over one connection.

use std::{
    future::poll_fn,
    io,
    task::{Context, Poll},
};

use hub_tasks::Running;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::{mpsc, oneshot},
};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use yamux::{Config, Connection, ConnectionError, Mode};

/// Bytes in both directions, next to those of other streams.
pub type Stream = Compat<yamux::Stream>;

/// What one stream may have on its way before somebody has read any of it.
const WINDOW: usize = 256 * 1024;

/// All streams of one connection. It is closed when this is dropped.
pub struct Many {
    wants: mpsc::UnboundedSender<oneshot::Sender<Stream>>,
    comes: mpsc::UnboundedReceiver<Stream>,
    _work: Running,
}

impl Many {
    /// `most` is how many streams there may be at the same time, and `room` how many bytes may be on their way to us.
    pub(crate) fn over(
        connection: impl AsyncRead + AsyncWrite + Send + Unpin + 'static,
        mode: Mode,
        most: usize,
        room: usize,
    ) -> Self {
        let mut config = Config::default();
        config.set_max_num_streams(most.min(room / WINDOW));
        config.set_max_connection_receive_window(Some(room));
        let connection = Connection::new(connection.compat(), config, mode);
        let ((wants, wanted), (came, comes)) = (mpsc::unbounded_channel(), mpsc::unbounded_channel());
        let work = Running::new(async move {
            let mut work = Work { connection, wanted, next: None, came };
            if let Err(error) = poll_fn(|cx| work.go_on(cx)).await {
                tracing::debug!(%error, "the way between a page and its hub broke");
            }
        });
        Self { wants, comes, _work: work }
    }

    /// A new stream to the other end.
    pub(crate) async fn open(&self) -> io::Result<Stream> {
        let (gives, gets) = oneshot::channel();
        let gone = |_| io::Error::from(io::ErrorKind::ConnectionReset);
        self.wants.send(gives).map_err(|_| io::Error::from(io::ErrorKind::ConnectionReset))?;
        gets.await.map_err(gone)
    }

    /// The next stream that the other end opens, or nothing when it is gone.
    pub async fn next(&mut self) -> Option<Stream> {
        self.comes.recv().await
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.wants.is_closed()
    }
}

struct Work<C> {
    connection: Connection<C>,
    wanted: mpsc::UnboundedReceiver<oneshot::Sender<Stream>>,
    /// Who gets the next stream.
    next: Option<oneshot::Sender<Stream>>,
    came: mpsc::UnboundedSender<Stream>,
}

impl<C: futures::AsyncRead + futures::AsyncWrite + Unpin> Work<C> {
    fn go_on(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), ConnectionError>> {
        loop {
            if self.next.is_none()
                && let Poll::Ready(Some(next)) = self.wanted.poll_recv(cx)
            {
                self.next = Some(next);
            }
            if self.next.is_some()
                && let Poll::Ready(stream) = self.connection.poll_new_outbound(cx)?.map(Some)
                && let (Some(next), Some(stream)) = (self.next.take(), stream)
            {
                // Whoever has given up meanwhile does not need it.
                _ = next.send(stream.compat());
                continue;
            }
            match self.connection.poll_next_inbound(cx) {
                Poll::Ready(Some(stream)) => _ = self.came.send(stream?.compat()),
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

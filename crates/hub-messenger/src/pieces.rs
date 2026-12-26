//! How files that go with messages are sealed, with a key that only travels inside the message.
//!
//! They are sealed in pieces, so that a long video never has to fit into memory. Each piece knows its number and
//! whether it is the last one, so none can be swapped, repeated or left out.

use std::io;

use futures::{Stream, StreamExt};
use hub_crypto::locker::Locker;
use tokio::io::{AsyncRead, AsyncReadExt};

const PIECE: usize = 1024 * 1024;
/// A nonce and a tag.
const SEAL: usize = 12 + 16;

/// Not the key, or not what was sent.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("the file cannot be opened with its key")]
pub struct Damaged;

/// What opens a file with the key from its message.
pub fn locker(key: &[u8]) -> Result<Locker, Damaged> {
    key.try_into().map(Locker::new).map_err(|_| Damaged)
}

/// What a piece is sealed for: its number, and whether it is the last one.
fn place(number: u64, is_last: bool) -> [u8; 9] {
    let mut place = [0; 9];
    place[..8].copy_from_slice(&number.to_be_bytes());
    place[8] = is_last.into();
    place
}

struct Sealing<R, F> {
    from: R,
    locker: Locker,
    /// Read, but it is not known yet whether it is the last one.
    held: Vec<u8>,
    number: u64,
    is_done: bool,
    count: u64,
    sent: F,
}

/// `sent` hears how many bytes were sealed so far.
pub fn sealed<R, F>(locker: Locker, from: R, sent: F) -> impl Stream<Item = io::Result<Vec<u8>>> + Send + 'static
where
    R: AsyncRead + Unpin + Send + 'static,
    F: Fn(u64) + Send + 'static,
{
    let start = Sealing { from, locker, held: Vec::new(), number: 0, is_done: false, count: 0, sent };
    futures::stream::try_unfold(start, |mut this| async move {
        if this.is_done {
            return Ok(None);
        }
        // One byte more than fits says that another piece follows.
        let missing = (PIECE + 1 - this.held.len()) as u64;
        (&mut this.from).take(missing).read_to_end(&mut this.held).await?;
        let rest = this.held.split_off(this.held.len().min(PIECE));
        let piece = std::mem::replace(&mut this.held, rest);
        this.is_done = this.held.is_empty();
        let sealed = this.locker.seal(&place(this.number, this.is_done), &piece);
        this.number += 1;
        this.count += piece.len() as u64;
        (this.sent)(this.count);
        Ok(Some((sealed, this)))
    })
}

pub fn opened<B, E>(
    from: impl Stream<Item = Result<B, E>> + Unpin,
    locker: Locker,
) -> impl Stream<Item = Result<Vec<u8>, E>>
where
    B: AsRef<[u8]>,
    E: From<Damaged>,
{
    let start = (from, locker, Vec::new(), 0, false);
    futures::stream::try_unfold(start, |(mut from, locker, mut held, number, is_done)| async move {
        if is_done {
            return Ok(None);
        }
        while held.len() <= PIECE + SEAL {
            let Some(bytes) = from.next().await.transpose()? else { break };
            held.extend_from_slice(bytes.as_ref());
        }
        let rest = held.split_off(held.len().min(PIECE + SEAL));
        let is_done = rest.is_empty();
        let piece = locker.open(&place(number, is_done), &held).map_err(|_| Damaged)?;
        Ok(Some((piece, (from, locker, rest, number + 1, is_done))))
    })
}

#[cfg(test)]
mod tests {
    use futures::TryStreamExt;

    use super::*;

    async fn open(pieces: Vec<Vec<u8>>, key: &[u8]) -> Result<Vec<u8>, Damaged> {
        opened(futures::stream::iter(pieces.into_iter().map(Ok)), locker(key)?).try_concat().await
    }

    #[tokio::test]
    async fn a_file_opens_only_whole_and_with_its_key() {
        let (key, content) = ([7; 32], vec![42; PIECE * 2 + 5]);
        let seal = sealed(Locker::new(&key), io::Cursor::new(content.clone()), |_| ());
        let pieces: Vec<Vec<u8>> = seal.try_collect().await.unwrap();
        assert_eq!(pieces.len(), 3);
        // It arrives in pieces of any size.
        let torn: Vec<_> = pieces.concat().chunks(77_777).map(<[u8]>::to_vec).collect();
        assert_eq!(open(torn, &key).await.unwrap(), content);
        assert!(open(pieces.clone(), &[8; 32]).await.is_err());
        assert!(open(pieces[..2].to_vec(), &key).await.is_err());
        assert!(open(vec![pieces[1].clone(), pieces[0].clone(), pieces[2].clone()], &key).await.is_err());
    }
}

//! How an answer is encrypted on its way to a browser. `page/seal.js` opens it.
//!
//! It begins with 32 random bytes. With them, a key for this answer alone is made from the one of the link and from what
//! was asked for. Then come pieces of 64 KB, each sealed with AES-256-GCM and followed by its tag. The nonce is the number
//! of the piece and whether it is the last one, so nobody can leave out, repeat or cut off anything without it being
//! noticed. Browsers have all of that built in.

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use bytes::{Bytes, BytesMut};
use futures::{Stream, StreamExt, TryStreamExt, stream};
use hub_primitives::{TAG, derive, random};

const PIECE: usize = 64 * 1024;
const SALT: usize = 32;

/// How long something of this length is once it is sealed.
pub fn length(plain: u64) -> u64 {
    SALT as u64 + plain + plain.div_ceil(PIECE as u64).max(1) * TAG as u64
}

struct Sealing<S> {
    plain: S,
    key: LessSafeKey,
    /// What came and is not sealed yet.
    left: BytesMut,
    number: u64,
}

fn nonce(number: u64, is_last: bool) -> Nonce {
    let mut nonce = [0; NONCE_LEN];
    nonce[0] = is_last.into();
    nonce[NONCE_LEN - 8..].copy_from_slice(&number.to_be_bytes());
    Nonce::assume_unique_for_key(nonce)
}

/// Seals an answer to whoever has the key, for the question `what`.
pub fn seal<E: Send + 'static>(
    key: &[u8; 32],
    what: &str,
    plain: impl Stream<Item = Result<Bytes, E>> + Send + 'static,
) -> impl Stream<Item = Result<Bytes, E>> + Send + 'static {
    let mut salt = [0; SALT];
    random(&mut salt);
    let key = derive(&salt, key, what.as_bytes());
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &*key).expect("the key is 32 bytes"));
    let sealing = Sealing { plain: plain.boxed(), key, left: BytesMut::new(), number: 0 };
    let pieces = stream::try_unfold(Some(sealing), async |sealing| {
        let Some(mut sealing) = sealing else { return Ok(None) };
        // With one byte more than a piece it is clear that this one is not the last.
        let mut is_last = false;
        while sealing.left.len() <= PIECE && !is_last {
            match sealing.plain.try_next().await? {
                Some(more) => sealing.left.extend_from_slice(&more),
                None => is_last = true,
            }
        }
        let mut piece = sealing.left.split_to(PIECE.min(sealing.left.len()));
        let nonce = nonce(sealing.number, is_last);
        let tag = sealing.key.seal_in_place_separate_tag(nonce, Aad::empty(), &mut piece);
        piece.extend_from_slice(tag.expect("a piece is never too large").as_ref());
        sealing.number += 1;
        Ok(Some((piece.freeze(), (!is_last).then_some(sealing))))
    });
    stream::iter([Ok(Bytes::copy_from_slice(&salt))]).chain(pieces)
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::*;

    /// The same as the page does.
    fn open(key: &[u8; 32], what: &str, sealed: &[u8]) -> Option<Vec<u8>> {
        let (salt, sealed) = sealed.split_at(SALT);
        let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &*derive(salt, key, what.as_bytes())).unwrap());
        let count = sealed.chunks(PIECE + TAG).count();
        let mut plain = Vec::new();
        for (number, piece) in sealed.chunks(PIECE + TAG).enumerate() {
            let mut piece = piece.to_vec();
            let nonce = nonce(number as u64, number + 1 == count);
            plain.extend_from_slice(key.open_in_place(nonce, Aad::empty(), &mut piece).ok()?);
        }
        Some(plain)
    }

    async fn sealed(key: &[u8; 32], what: &str, plain: &[u8], at_once: usize) -> Vec<u8> {
        let parts: Vec<_> =
            plain.chunks(at_once).map(|part| Ok::<_, Infallible>(Bytes::copy_from_slice(part))).collect();
        let pieces: Vec<Bytes> = seal(key, what, stream::iter(parts)).try_collect().await.unwrap();
        pieces.concat()
    }

    #[tokio::test]
    async fn only_whoever_has_the_link_can_open_an_answer() {
        let key = [3; 32];
        for size in [0, 1, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE, 3 * PIECE + 7] {
            let plain: Vec<u8> = (0..size).map(|at| at as u8).collect();
            for at_once in [1000, PIECE, 5 * PIECE] {
                let sealed = sealed(&key, "photo 1", &plain, at_once).await;
                assert_eq!(sealed.len() as u64, length(size as u64));
                assert_eq!(open(&key, "photo 1", &sealed).unwrap(), plain, "{size}");
                assert_eq!(open(&key, "photo 2", &sealed), None);
                assert_eq!(open(&[4; 32], "photo 1", &sealed), None);
            }
        }
    }

    #[tokio::test]
    async fn nobody_can_cut_something_off() {
        let key = [3; 32];
        let sealed = sealed(&key, "film", &vec![1; 3 * PIECE], PIECE).await;
        assert_eq!(open(&key, "film", &sealed[..sealed.len() - PIECE - TAG]), None);
        let (first, second) = (SALT..SALT + PIECE + TAG, SALT + PIECE + TAG..SALT + 2 * (PIECE + TAG));
        let mut swapped = sealed.clone();
        swapped[first.clone()].copy_from_slice(&sealed[second.clone()]);
        swapped[second].copy_from_slice(&sealed[first]);
        assert_eq!(open(&key, "film", &swapped), None);
    }
}

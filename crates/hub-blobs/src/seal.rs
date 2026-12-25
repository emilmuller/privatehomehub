//! Encryption for every stored file, at home and elsewhere.
//!
//! ```text
//! magic, random salt      36 bytes
//! chunks                  the content, filled up with zeros, in pieces of 256 KiB with a tag each
//! length                  of the content, 24 bytes with its tag
//! ```
//!
//! Everything but the first line is encrypted with AES-256-GCM under a key made for that file
//! alone. The chunk number and an "is this the last one" flag are part of the nonce, so chunks
//! cannot be reordered, dropped or cut off unnoticed. Because chunks are independent, a video can
//! be played from the middle without fetching what comes before.
//!
//! Whoever keeps a sealed file sees how large it is. An exact size is often enough to recognize a
//! film or a document that others have as well, so the content is filled up to one of few sizes.
//! See [`filled`].

use std::ops::Range;

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use bytes::{Bytes, BytesMut};
use futures::{StreamExt, TryStreamExt};

use crate::{ByteStream, Error, Key, Result, key::random};

const MAGIC: &[u8; 4] = b"HHS2";
/// The first format. Its files are as long as their content, end without the length and are not bound to a purpose.
const FIRST: &[u8; 4] = b"HHS1";
pub(crate) const HEADER: u64 = 36;
pub(crate) const LENGTH: u64 = 8 + TAG;
pub(crate) const CHUNK: u64 = 256 * 1024;
const TAG: u64 = 16;

/// How large content is made before it is sealed: rounded up so that only the first few digits of the size are left.
/// This is Padmé, from "Reducing Metadata Leakage from Encrypted Files and Communication with PURBs" (2019). On average
/// it adds 1% to a photo, less to a video, and never more than 6.25%.
fn filled(len: u64) -> u64 {
    let len = len.max(512);
    let digits = len.ilog2();
    let rest = (1 << (digits - digits.ilog2() - 1)) - 1;
    (len + rest) & !rest
}

/// How large `len` bytes become once sealed.
pub(crate) fn sealed_len(len: u64) -> u64 {
    HEADER + with_tags(filled(len)) + LENGTH
}

/// An empty file still has one empty chunk.
fn with_tags(len: u64) -> u64 {
    len + chunks(len) * TAG
}

/// The reverse of [`with_tags`]. `None` if no content has this size.
fn without_tags(size: u64) -> Option<u64> {
    let len = size.checked_sub(size.div_ceil(CHUNK + TAG) * TAG)?;
    (with_tags(len) == size).then_some(len)
}

fn chunks(len: u64) -> u64 {
    len.div_ceil(CHUNK).max(1)
}

/// What a piece of a sealed file is.
#[derive(Clone, Copy)]
enum Piece {
    Chunk { index: u64, last: bool },
    Length,
}

fn nonce(piece: Piece) -> Nonce {
    let (kind, index) = match piece {
        Piece::Chunk { index, last } => (u8::from(last), index),
        Piece::Length => (2, 0),
    };
    let mut nonce = [0; 12];
    nonce[0] = kind;
    nonce[4..].copy_from_slice(&index.to_be_bytes());
    Nonce::assume_unique_for_key(nonce)
}

fn cipher(key: [u8; 32]) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).expect("the key is 32 bytes"))
}

/// What a sealed file is for. It only opens for the same purpose, so whoever keeps our files cannot pass one off as
/// another, such as an old copy of the databases as today's.
pub(crate) type Purpose<'a> = &'a str;

struct Sealer(LessSafeKey);

impl Sealer {
    /// Also returns what the file begins with.
    fn new(key: &Key, purpose: Purpose) -> Result<(Self, Vec<u8>)> {
        let mut salt = [0; 32];
        random(&mut salt)?;
        Ok((Self(cipher(*key.sealing_key(&salt, purpose))), [MAGIC.as_slice(), &salt].concat()))
    }

    fn seal(&self, piece: Piece, mut content: BytesMut) -> Result<Bytes> {
        self.0.seal_in_place_append_tag(nonce(piece), Aad::empty(), &mut content).map_err(|_| Error::Unsealable)?;
        Ok(content.freeze())
    }

    fn length(&self, len: u64) -> Result<Bytes> {
        self.seal(Piece::Length, BytesMut::from(len.to_le_bytes().as_slice()))
    }
}

pub(crate) fn seal(key: &Key, purpose: Purpose, content: ByteStream) -> Result<ByteStream> {
    let (sealer, header) = Sealer::new(key, purpose)?;
    Ok(async_stream::try_stream! {
        let mut content = content;
        yield Bytes::from(header);

        let mut len = 0;
        // How many zeros are missing, once the content is over.
        let mut zeros = None;
        let mut buffer = BytesMut::new();
        let mut index = 0;
        loop {
            // A full chunk may only be sent once we know whether another byte follows.
            while buffer.len() as u64 <= CHUNK {
                match &mut zeros {
                    None => match content.try_next().await? {
                        Some(bytes) => {
                            len += bytes.len() as u64;
                            buffer.extend_from_slice(&bytes);
                        }
                        None => zeros = Some(filled(len) - len),
                    },
                    Some(0) => break,
                    Some(zeros) => {
                        let some = (*zeros).min(CHUNK + 1 - buffer.len() as u64);
                        buffer.resize(buffer.len() + some as usize, 0);
                        *zeros -= some;
                    }
                }
            }
            let last = buffer.len() as u64 <= CHUNK;
            let mut chunk = buffer.split_to(buffer.len().min(CHUNK as usize));
            chunk.reserve(TAG as usize);
            yield sealer.seal(Piece::Chunk { index, last }, chunk)?;
            if last {
                break;
            }
            index += 1;
        }
        yield sealer.length(len)?;
    }
    .boxed())
}

/// Seals something small in memory: an index or another key.
pub(crate) fn seal_small(key: &Key, purpose: Purpose, content: &[u8]) -> Result<Vec<u8>> {
    let (sealer, mut out) = Sealer::new(key, purpose)?;
    let len = content.len() as u64;
    let filled = filled(len);
    let count = chunks(filled);
    for index in 0..count {
        let here = |at: u64| at.min(len) as usize;
        let (start, end) = (index * CHUNK, filled.min((index + 1) * CHUNK));
        let mut chunk = BytesMut::with_capacity((end - start + TAG) as usize);
        chunk.extend_from_slice(&content[here(start)..here(end)]);
        chunk.resize((end - start) as usize, 0);
        out.extend_from_slice(&sealer.seal(Piece::Chunk { index, last: index + 1 == count }, chunk)?);
    }
    out.extend_from_slice(&sealer.length(len)?);
    Ok(out)
}

/// The reverse of [`seal_small`], for whole files.
pub(crate) fn open_small(key: &Key, purpose: Purpose, sealed: &[u8]) -> Result<Vec<u8>> {
    let size = sealed.len() as u64;
    let start = sealed.get(..HEADER as usize).ok_or(Error::Unsealable)?;
    let opener = Opener::new(key, purpose, size, start, &sealed[size.saturating_sub(LENGTH) as usize..])?;
    let mut out = Vec::with_capacity(opener.len as usize);
    let all = opener.sealed_range(&(0..opener.len));
    let pieces = sealed[all.start as usize..all.end as usize].chunks((CHUNK + TAG) as usize);
    for (index, chunk) in pieces.enumerate() {
        let chunk = opener.open_chunk(index as u64, &mut chunk.to_vec())?.to_vec();
        out.extend_from_slice(&chunk);
    }
    out.truncate(opener.len as usize);
    Ok(out)
}

/// Opens any part of a sealed file, once its beginning and its end were read.
pub(crate) struct Opener {
    cipher: LessSafeKey,
    /// How long the content is.
    pub len: u64,
    /// The same with the zeros at its end.
    filled: u64,
}

impl Opener {
    /// `size` is how large the sealed file is, `start` its first [`HEADER`] bytes and `end` its last [`LENGTH`].
    pub fn new(key: &Key, purpose: Purpose, size: u64, start: &[u8], end: &[u8]) -> Result<Self> {
        let (magic, salt) = start.split_first_chunk().ok_or(Error::Unsealable)?;
        let salt = salt.try_into().map_err(|_| Error::Unsealable)?;
        let body = size.checked_sub(HEADER).ok_or(Error::Unsealable)?;
        if magic == FIRST {
            let len = without_tags(body).ok_or(Error::Unsealable)?;
            return Ok(Self { cipher: cipher(*key.first_sealing_key(salt)), len, filled: len });
        }
        if magic != MAGIC {
            return Err(Error::Unsealable);
        }
        let cipher = cipher(*key.sealing_key(salt, purpose));
        let mut end = end.to_vec();
        let len = cipher.open_in_place(nonce(Piece::Length), Aad::empty(), &mut end).map_err(|_| Error::Unsealable)?;
        let len = u64::from_le_bytes((&*len).try_into().map_err(|_| Error::Unsealable)?);
        let there = body.checked_sub(LENGTH).and_then(without_tags).ok_or(Error::Unsealable)?;
        if there != filled(len) {
            return Err(Error::Unsealable);
        }
        Ok(Self { cipher, len, filled: there })
    }

    /// Which sealed bytes are needed to read `range` of the content.
    pub fn sealed_range(&self, range: &Range<u64>) -> Range<u64> {
        let first = self.first_chunk(range);
        let end = range.end.div_ceil(CHUNK).max(first + 1);
        let start = HEADER + first * (CHUNK + TAG);
        start..HEADER + (end * (CHUNK + TAG)).min(with_tags(self.filled))
    }

    fn first_chunk(&self, range: &Range<u64>) -> u64 {
        (range.start / CHUNK).min(chunks(self.filled) - 1)
    }

    fn open_chunk<'a>(&self, index: u64, chunk: &'a mut [u8]) -> Result<&'a [u8]> {
        let last = index + 1 == chunks(self.filled);
        let opened = self.cipher.open_in_place(nonce(Piece::Chunk { index, last }), Aad::empty(), chunk);
        Ok(opened.map_err(|_| Error::Unsealable)?)
    }

    /// Opens `range`, which may not go beyond the content.
    ///
    /// `sealed` must yield exactly the bytes named by [`Self::sealed_range`].
    pub fn open(self, range: Range<u64>, sealed: ByteStream) -> ByteStream {
        async_stream::try_stream! {
            let mut sealed = sealed;
            let mut buffer = BytesMut::new();
            let mut index = self.first_chunk(&range);
            loop {
                let offset = index * CHUNK;
                let plain_size = (self.filled - offset).min(CHUNK);
                let size = (plain_size + TAG) as usize;
                while buffer.len() < size {
                    let bytes = sealed.try_next().await?.ok_or(Error::Unsealable)?;
                    buffer.extend_from_slice(&bytes);
                }
                let mut chunk = buffer.split_to(size);
                self.open_chunk(index, &mut chunk)?;

                let from = range.start.max(offset) - offset;
                let to = range.end.clamp(offset, offset + plain_size) - offset;
                if from < to {
                    yield chunk.freeze().slice(from as usize..to as usize);
                }
                index += 1;
                if index * CHUNK >= range.end {
                    break;
                }
            }
        }
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(data: &[u8], piece: usize) -> ByteStream {
        let pieces: Vec<_> = data.chunks(piece).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
        futures::stream::iter(pieces).boxed()
    }

    async fn collect(stream: ByteStream) -> Result<Vec<u8>> {
        stream
            .try_fold(Vec::new(), |mut all, b| async move {
                all.extend_from_slice(&b);
                Ok(all)
            })
            .await
    }

    async fn sealed(key: &Key, data: &[u8]) -> Vec<u8> {
        collect(seal(key, "file", stream(data, 65_521)).unwrap()).await.unwrap()
    }

    async fn open(key: &Key, sealed: &[u8], range: Range<u64>) -> Result<Vec<u8>> {
        let (start, end) = (&sealed[..HEADER as usize], &sealed[sealed.len() - LENGTH as usize..]);
        let opener = Opener::new(key, "file", sealed.len() as u64, start, end)?;
        let there = opener.sealed_range(&range);
        let body = stream(sealed.get(there.start as usize..there.end as usize).ok_or(Error::Unsealable)?, 10_007);
        collect(opener.open(range, body)).await
    }

    /// As files were sealed at first.
    fn first_format(key: &Key, data: &[u8]) -> Vec<u8> {
        let salt = [9; 32];
        let sealer = Sealer(cipher(*key.first_sealing_key(&salt)));
        let mut out = [FIRST.as_slice(), &salt].concat();
        let count = chunks(data.len() as u64);
        for index in 0..count {
            let chunk = data.chunks(CHUNK as usize).nth(index as usize).unwrap_or_default();
            let piece = Piece::Chunk { index, last: index + 1 == count };
            out.extend_from_slice(&sealer.seal(piece, BytesMut::from(chunk)).unwrap());
        }
        out
    }

    #[tokio::test]
    async fn any_size_and_any_range() {
        let key = Key::generate().unwrap();
        for len in [0, 1, 600, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK, 3 * CHUNK + 77, 5 * CHUNK - 9000] {
            let data: Vec<u8> = (0..len).map(|i| ((i * 31) >> 3) as u8).collect();
            let new = sealed(&key, &data).await;
            assert_eq!(new.len() as u64, sealed_len(len));
            assert_eq!(seal_small(&key, "file", &data).unwrap().len() as u64, sealed_len(len));
            for sealed in [new, seal_small(&key, "file", &data).unwrap(), first_format(&key, &data)] {
                assert_eq!(open_small(&key, "file", &sealed).unwrap(), data);
                for range in [0..len, 0..len.min(1), len / 2..len, len / 3..len / 2, len.saturating_sub(1)..len] {
                    if range.is_empty() {
                        continue;
                    }
                    let got = open(&key, &sealed, range.clone()).await.unwrap();
                    assert_eq!(got, data[range.start as usize..range.end as usize], "{len} {range:?}");
                }
            }
        }
    }

    #[tokio::test]
    async fn tampering_is_noticed() {
        let key = Key::generate().unwrap();
        let data = vec![7; 2 * CHUNK as usize];
        let good = sealed(&key, &data).await;
        let all = 0..data.len() as u64;
        assert!(open(&key, &good, all.clone()).await.is_ok());

        for i in [0, 3, 4, HEADER as usize + 5, good.len() - LENGTH as usize - 1, good.len() - 1] {
            let mut bad = good.clone();
            bad[i] ^= 1;
            assert!(open(&key, &bad, all.clone()).await.is_err(), "{i}");
            assert!(open_small(&key, "file", &bad).is_err(), "{i}");
        }
        let (h, c, end) = (HEADER as usize, (CHUNK + TAG) as usize, good.len() - LENGTH as usize);
        // Without the last chunk, and with chunks swapped.
        let short = [&good[..h + c], &good[end..]].concat();
        assert!(open(&key, &short, 0..CHUNK).await.is_err());
        let swapped = [&good[..h], &good[h + c..end], &good[h..h + c], &good[end..]].concat();
        assert!(open(&key, &swapped, all.clone()).await.is_err());
        let other = Key::generate().unwrap();
        assert!(open(&other, &good, all).await.is_err());
    }

    #[test]
    fn one_file_does_not_pass_for_another() {
        let key = Key::generate().unwrap();
        let old = seal_small(&key, "catalogue/2026-01-01", b"names").unwrap();
        assert_eq!(open_small(&key, "catalogue/2026-01-01", &old).unwrap(), b"names");
        assert!(open_small(&key, "catalogue/2027-01-01", &old).is_err());
    }

    #[test]
    fn sizes_say_little() {
        // All photos of 3 to 4 MB look as if there were only 17 kinds.
        let sizes: std::collections::HashSet<_> = (3 << 20..4 << 20).map(filled).collect();
        assert_eq!(sizes.len(), 17);
        for len in (0..200_000).chain((1..50).map(|n| n * 123_456_789)) {
            let more = filled(len) - len;
            assert!(len <= 512 || more as f64 <= len as f64 / 16.0, "{len} becomes {more} larger");
            assert_eq!(filled(filled(len)), filled(len));
        }
    }
}

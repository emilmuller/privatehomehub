//! Encryption for every stored file, at home and elsewhere.
//!
//! A sealed file is a 36-byte header (magic and random salt) followed by chunks of
//! 256 KiB, each encrypted with AES-256-GCM under a key made for that file alone. The
//! chunk number and an "is this the last one" flag are part of the nonce, so chunks
//! cannot be reordered, dropped or cut off unnoticed. Because chunks are independent,
//! a video can be played from the middle without fetching what comes before.

use std::ops::Range;

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use bytes::{Bytes, BytesMut};
use futures::{StreamExt, TryStreamExt};

use crate::{ByteStream, Error, Key, Result, key::random};

const MAGIC: &[u8; 4] = b"HHS1";
pub(crate) const HEADER: u64 = 36;
const CHUNK: u64 = 256 * 1024;
const TAG: u64 = 16;

/// How large `len` bytes become once sealed. An empty file still has one empty chunk.
pub(crate) fn sealed_len(len: u64) -> u64 {
    HEADER + len + chunks(len) * TAG
}

/// The reverse of [`sealed_len`]. `None` if no file seals to this size.
pub(crate) fn plain_len(sealed: u64) -> Option<u64> {
    let body = sealed.checked_sub(HEADER)?;
    let len = body.checked_sub(body.div_ceil(CHUNK + TAG) * TAG)?;
    (sealed_len(len) == sealed).then_some(len)
}

fn chunks(len: u64) -> u64 {
    len.div_ceil(CHUNK).max(1)
}

fn nonce(index: u64, last: bool) -> Nonce {
    let mut nonce = [0; 12];
    nonce[0] = u8::from(last);
    nonce[4..].copy_from_slice(&index.to_be_bytes());
    Nonce::assume_unique_for_key(nonce)
}

fn cipher(key: &Key, salt: &[u8; 32]) -> LessSafeKey {
    let key = UnboundKey::new(&AES_256_GCM, &*key.sealing_key(salt)).expect("the key is 32 bytes");
    LessSafeKey::new(key)
}

pub(crate) fn seal(key: &Key, plain: ByteStream) -> Result<ByteStream> {
    let mut salt = [0; 32];
    random(&mut salt)?;
    let cipher = cipher(key, &salt);

    Ok(async_stream::try_stream! {
        let mut plain = plain;
        let mut header = BytesMut::with_capacity(HEADER as usize);
        header.extend_from_slice(MAGIC);
        header.extend_from_slice(&salt);
        yield header.freeze();

        let mut buffer = BytesMut::new();
        let mut index = 0;
        loop {
            // A full chunk may only be sent once we know whether another byte follows.
            while buffer.len() as u64 <= CHUNK {
                match plain.try_next().await? {
                    Some(bytes) => buffer.extend_from_slice(&bytes),
                    None => break,
                }
            }
            let last = buffer.len() as u64 <= CHUNK;
            let mut chunk = buffer.split_to(buffer.len().min(CHUNK as usize));
            chunk.reserve(TAG as usize);
            cipher
                .seal_in_place_append_tag(nonce(index, last), Aad::empty(), &mut chunk)
                .map_err(|_| Error::Unsealable)?;
            yield chunk.freeze();
            if last {
                break;
            }
            index += 1;
        }
    }
    .boxed())
}

/// Seals something small in memory: an index or another key.
pub(crate) fn seal_small(key: &Key, plain: &[u8]) -> Result<Vec<u8>> {
    let mut salt = [0; 32];
    random(&mut salt)?;
    let cipher = cipher(key, &salt);
    let mut out = [MAGIC.as_slice(), &salt].concat();
    // Same layout as a file, so the pieces are the same size.
    let count = chunks(plain.len() as u64);
    for index in 0..count {
        let start = (index * CHUNK) as usize;
        let mut chunk = plain[start..plain.len().min(start + CHUNK as usize)].to_vec();
        cipher
            .seal_in_place_append_tag(nonce(index, index + 1 == count), Aad::empty(), &mut chunk)
            .map_err(|_| Error::Unsealable)?;
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub(crate) fn open_small(key: &Key, sealed: &[u8]) -> Result<Vec<u8>> {
    let len = plain_len(sealed.len() as u64).ok_or(Error::Unsealable)?;
    let (header, body) = sealed.split_at(HEADER as usize);
    let salt = header.strip_prefix(MAGIC).ok_or(Error::Unsealable)?;
    let cipher = cipher(key, salt.try_into().map_err(|_| Error::Unsealable)?);
    let count = chunks(len);
    let mut out = Vec::with_capacity(len as usize);
    for index in 0..count {
        let start = (index * (CHUNK + TAG)) as usize;
        let mut chunk = body[start..body.len().min(start + (CHUNK + TAG) as usize)].to_vec();
        let plain = cipher
            .open_in_place(nonce(index, index + 1 == count), Aad::empty(), &mut chunk)
            .map_err(|_| Error::Unsealable)?;
        out.extend_from_slice(plain);
    }
    Ok(out)
}

fn first_chunk(len: u64, range: &Range<u64>) -> u64 {
    (range.start / CHUNK).min(chunks(len) - 1)
}

/// Which sealed bytes are needed to read `range` of a file of `len` bytes.
pub(crate) fn sealed_range(len: u64, range: &Range<u64>) -> Range<u64> {
    let first = first_chunk(len, range);
    let end = range.end.div_ceil(CHUNK).max(first + 1);
    let start = HEADER + first * (CHUNK + TAG);
    start..(HEADER + end * (CHUNK + TAG)).min(sealed_len(len))
}

/// Opens `range` of a sealed file of `len` original bytes.
///
/// `sealed` must yield exactly the bytes named by [`sealed_range`].
pub(crate) fn unseal(key: &Key, header: &[u8], len: u64, range: Range<u64>, sealed: ByteStream) -> Result<ByteStream> {
    let salt = header.strip_prefix(MAGIC).and_then(|s| <&[u8; 32]>::try_from(s).ok());
    let cipher = cipher(key, salt.ok_or(Error::Unsealable)?);
    let last_index = chunks(len) - 1;

    Ok(async_stream::try_stream! {
        let mut sealed = sealed;
        let mut buffer = BytesMut::new();
        let mut index = first_chunk(len, &range);
        loop {
            let last = index == last_index;
            let plain_size = if last { len - index * CHUNK } else { CHUNK };
            let size = (plain_size + TAG) as usize;
            while buffer.len() < size {
                let bytes = sealed.try_next().await?.ok_or(Error::Unsealable)?;
                buffer.extend_from_slice(&bytes);
            }
            let mut chunk = buffer.split_to(size);
            cipher
                .open_in_place(nonce(index, last), Aad::empty(), &mut chunk)
                .map_err(|_| Error::Unsealable)?;

            let offset = index * CHUNK;
            let from = range.start.max(offset) - offset;
            let to = range.end.clamp(offset, offset + plain_size) - offset;
            if from < to {
                yield Bytes::from(chunk).slice(from as usize..to as usize);
            }
            index += 1;
            if last || index * CHUNK >= range.end {
                break;
            }
        }
    }
    .boxed())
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

    async fn open(key: &Key, sealed: &[u8], len: u64, range: Range<u64>) -> Result<Vec<u8>> {
        let r = sealed_range(len, &range);
        let body = stream(&sealed[r.start as usize..r.end as usize], 10_007);
        collect(unseal(key, &sealed[..HEADER as usize], len, range, body)?).await
    }

    #[tokio::test]
    async fn any_size_and_any_range() {
        let key = Key::generate().unwrap();
        for len in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK, 3 * CHUNK + 77] {
            let data: Vec<u8> = (0..len).map(|i| ((i * 31) >> 3) as u8).collect();
            let sealed = collect(seal(&key, stream(&data, 65_521)).unwrap()).await.unwrap();
            assert_eq!(sealed.len() as u64, sealed_len(len));
            assert_eq!(plain_len(sealed.len() as u64), Some(len));
            assert_eq!(open_small(&key, &sealed).unwrap(), data);
            assert_eq!(open(&key, &seal_small(&key, &data).unwrap(), len, 0..len).await.unwrap(), data);
            for range in [0..len, 0..len.min(1), len / 2..len, len / 3..len / 2, len.saturating_sub(1)..len, len..len] {
                let got = open(&key, &sealed, len, range.clone()).await.unwrap();
                assert_eq!(got, data[range.start as usize..range.end as usize], "{len} {range:?}");
            }
        }
    }

    #[tokio::test]
    async fn tampering_is_noticed() {
        let key = Key::generate().unwrap();
        let data = vec![7; 2 * CHUNK as usize];
        let sealed = collect(seal(&key, stream(&data, 9999)).unwrap()).await.unwrap();
        let len = data.len() as u64;

        for i in [4, HEADER as usize + 5, sealed.len() - 1] {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert!(open(&key, &bad, len, 0..len).await.is_err());
        }
        // Cut off cleanly after the first chunk, pretending the file was shorter.
        let short = &sealed[..(HEADER + CHUNK + TAG) as usize];
        assert!(open(&key, short, CHUNK, 0..CHUNK).await.is_err());
        // Chunks swapped.
        let (h, c) = (HEADER as usize, (CHUNK + TAG) as usize);
        let swapped = [&sealed[..h], &sealed[h + c..], &sealed[h..h + c]].concat();
        assert!(open(&key, &swapped, len, 0..len).await.is_err());
        let other = Key::generate().unwrap();
        assert!(open(&other, &sealed, len, 0..len).await.is_err());
    }
}

//! Sealed pictures that look like pictures.
//!
//! Browsers cut pictures into packets by themselves, and look into them to do so. What is sealed looks like nothing, so
//! it is put into something that looks like H.264: in front of a picture that somebody can begin with there are made-up
//! parameters, and then comes one slice whose contents are the sealed picture. The page of the guest takes it apart again
//! before the browser decompresses anything (`page/seal.js` does the same as this).

/// What the browser and the hub have to know about a sealed frame without opening it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Note {
    /// The seat of whoever it is from. Zero is the guest.
    pub whose: u16,
    /// Which of their streams, as a number of [`crate::Kind`].
    pub kind: u8,
    /// How many pictures back the one is that this one builds on.
    pub back: u8,
    /// When it was recorded. The time that WebRTC writes on its packets is another one.
    pub time: u32,
}

impl Note {
    pub const SIZE: usize = 8;

    /// The note with what is sealed behind it.
    pub fn on(self, sealed: &[u8]) -> Vec<u8> {
        let mut all = Vec::with_capacity(Self::SIZE + sealed.len());
        all.extend(self.whose.to_be_bytes());
        all.extend([self.kind, self.back]);
        all.extend(self.time.to_be_bytes());
        all.extend_from_slice(sealed);
        all
    }

    pub fn read(all: &[u8]) -> Option<(Self, &[u8])> {
        let (&[w1, w2, kind, back, time @ ..], sealed) = all.split_first_chunk::<{ Self::SIZE }>()?;
        Some((Self { whose: u16::from_be_bytes([w1, w2]), kind, back, time: u32::from_be_bytes(time) }, sealed))
    }
}

const START: [u8; 4] = [0, 0, 0, 1];
/// Parameters of a picture of 1280 by 720. Browsers want to see some before they believe in a whole picture.
const SEQUENCE: [u8; 9] = [0x67, 0x42, 0xe0, 0x1f, 0xda, 0x01, 0x40, 0x16, 0xe4];
const PICTURE: [u8; 4] = [0x68, 0xce, 0x38, 0x80];
/// The beginning of a slice that builds on nothing, and of one that builds on the picture before.
const WHOLE: [u8; 3] = [0x65, 0x88, 0x80];
const CHANGE: [u8; 3] = [0x41, 0x9a, 0x02];
/// How every slice ends. Nothing in H.264 may end with a zero.
const END: u8 = 0x80;

/// `is_whole` says whether somebody can begin with this picture.
pub fn put_on(is_whole: bool, contents: &[u8]) -> Vec<u8> {
    let mut all = Vec::with_capacity(contents.len() + contents.len() / 64 + 32);
    if is_whole {
        for part in [&SEQUENCE[..], &PICTURE] {
            all.extend(START);
            all.extend(part);
        }
    }
    all.extend(START);
    all.extend(if is_whole { WHOLE } else { CHANGE });
    // Two zeros and a small number are where something new begins, so a three goes in between.
    let mut zeros = 0;
    for &byte in contents.iter().chain(&[END]) {
        if zeros == 2 && byte <= 3 {
            all.push(3);
            zeros = 0;
        }
        all.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    all
}

/// The contents again, or `None` if there is no slice in it.
pub fn take_off(picture: &[u8]) -> Option<Vec<u8>> {
    let begins = |slice: &[u8]| {
        let (start, slice) = slice.split_first_chunk::<4>()?;
        let head = slice.first_chunk::<3>()?;
        (*start == START && (*head == WHOLE || *head == CHANGE)).then_some(())
    };
    let at = (0..picture.len()).find(|at| begins(&picture[*at..]).is_some())? + START.len() + WHOLE.len();
    let mut contents = Vec::with_capacity(picture.len() - at);
    let mut zeros = 0;
    for &byte in &picture[at..] {
        if zeros == 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        contents.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    (contents.pop()? == END).then_some(contents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anything_can_wear_it() {
        let mut chance = fastrand::Rng::with_seed(7);
        for length in 0..600 {
            // Mostly small numbers, because those are what matters.
            let contents: Vec<u8> = (0..length).map(|_| chance.u8(..5) * chance.u8(..2)).collect();
            for is_whole in [true, false] {
                let picture = put_on(is_whole, &contents);
                assert_eq!(take_off(&picture).unwrap(), contents);
                let starts = picture.windows(3).filter(|three| *three == [0, 0, 1]).count();
                assert_eq!(starts, if is_whole { 3 } else { 1 });
                assert!(!picture.windows(3).any(|three| three == [0, 0, 2]) && picture.last() != Some(&0));
            }
        }
        assert_eq!(take_off(b"something else"), None);
    }

    #[test]
    fn a_note_stays_readable() {
        let note = Note { whose: 300, kind: 4, back: 2, time: 90_000 };
        assert_eq!(Note::read(&note.on(b"sealed")), Some((note, &b"sealed"[..])));
        assert_eq!(Note::read(&[1, 2, 3]), None);
    }
}

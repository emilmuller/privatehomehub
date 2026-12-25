//! Ways to compress pictures, and what one can tell from the compressed ones.

use serde::{Deserialize, Serialize};

/// From worst to best. The best one that both sides can handle is used. The numbers travel with the pictures of a call,
/// so they stay as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coding {
    /// Every computer and phone can do this one.
    H264 = 0,
    /// The same quality in two thirds of the size.
    Hevc = 1,
    /// The same quality in half the size.
    Av1 = 2,
    /// From a newer app.
    #[serde(other)]
    Unknown = 255,
}

impl Coding {
    pub const ALL: [Self; 3] = [Self::Av1, Self::Hevc, Self::H264];

    /// The best that one side can compress and the other can open.
    pub fn best(compresses: &[Self], opens: &[Self]) -> Self {
        Self::ALL.into_iter().find(|it| compresses.contains(it) && opens.contains(it)).unwrap_or(Self::H264)
    }

    pub fn from_number(number: u8) -> Self {
        Self::ALL.into_iter().find(|coding| *coding as u8 == number).unwrap_or(Self::Unknown)
    }
}

/// What role a compressed picture has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Needs no other picture.
    Whole,
    /// Others build on it.
    Step,
    /// Nothing builds on it.
    Loose,
}

/// Parts of an H.264 or HEVC picture, which begin with 0, 0, 1.
fn parts(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let begins = |at: &usize| data[*at..].starts_with(&[0, 0, 1]);
    (0..data.len().saturating_sub(4)).filter(begins).map(|at| &data[at + 3..])
}

/// Parts of an AV1 picture: their kind, and the layer they belong to.
fn obus(mut data: &[u8]) -> impl Iterator<Item = (u8, u8, &[u8])> {
    std::iter::from_fn(move || {
        let (&head, mut rest) = data.split_first()?;
        let mut layer = 0;
        if head & 4 != 0 {
            let (&more, after) = rest.split_first()?;
            (layer, rest) = (more >> 5, after);
        }
        let mut size = rest.len();
        if head & 2 != 0 {
            size = 0;
            for n in 0..8 {
                let (&byte, after) = rest.split_first()?;
                rest = after;
                size |= usize::from(byte & 0x7f) << (n * 7);
                if byte & 0x80 == 0 {
                    break;
                }
            }
        }
        let (body, after) = rest.split_at_checked(size)?;
        data = after;
        Some((head >> 3 & 15, layer, body))
    })
}

fn role(coding: Coding, data: &[u8]) -> Role {
    match coding {
        Coding::H264 | Coding::Unknown => {
            let mut heads = parts(data).map(|part| (part[0] & 31, part[0] >> 5 & 3));
            match heads.find(|(kind, _)| (1..=5).contains(kind)) {
                Some((5, _)) => Role::Whole,
                Some((_, 0)) => Role::Loose,
                _ => Role::Step,
            }
        }
        Coding::Hevc => {
            let mut heads = parts(data).map(|part| (part[0] >> 1 & 63, part[1] & 7));
            match heads.find(|(kind, _)| *kind < 32) {
                Some((16..=21, _)) => Role::Whole,
                Some((_, layer)) if layer > 1 => Role::Loose,
                _ => Role::Step,
            }
        }
        Coding::Av1 => {
            const SEQUENCE: u8 = 1;
            const FRAMES: [u8; 2] = [3, 6];
            let mut is_new = false;
            for (kind, layer, body) in obus(data) {
                is_new |= kind == SEQUENCE;
                if FRAMES.contains(&kind) {
                    // Not one shown again, and a key frame.
                    let is_key = body.first().is_some_and(|first| first >> 5 == 0);
                    return match (is_new && is_key, layer) {
                        (true, _) => Role::Whole,
                        (false, 0) => Role::Step,
                        _ => Role::Loose,
                    };
                }
            }
            Role::Step
        }
    }
}

/// Works out how many pictures back each picture builds on.
#[derive(Debug, Clone, Copy)]
pub struct Chain {
    coding: Coding,
    /// Pictures since the last one that others build on.
    since: u8,
}

impl Chain {
    pub fn new(coding: Coding) -> Self {
        Self { coding, since: 1 }
    }

    /// Zero if the picture needs no other.
    pub fn back(&mut self, data: &[u8]) -> u8 {
        let role = role(self.coding, data);
        let back = if role == Role::Whole { 0 } else { self.since };
        self.since = if role == Role::Loose { self.since.saturating_add(1) } else { 1 };
        back
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_out_what_pictures_build_on() {
        let h264 = |head: u8| vec![0, 0, 0, 1, 9, 16, 0, 0, 1, head, 1, 2, 3];
        let hevc = |kind: u8, layer: u8| vec![0, 0, 1, 70, 1, 80, 0, 0, 1, kind << 1, layer, 1, 2, 3];
        let av1 = |key: bool, layer: u8| {
            let mut data = vec![0x12, 0];
            if key {
                data.extend([0x0a, 2, 7, 7]);
            }
            data.extend([0x36, layer << 5, 3, if key { 0x10 } else { 0x30 }, 1, 2]);
            data
        };
        let all = [
            (Coding::H264, [h264(0x65), h264(0x01), h264(0x41), h264(0x01), h264(0x41), h264(0x41)]),
            (Coding::Hevc, [hevc(19, 1), hevc(0, 2), hevc(1, 1), hevc(0, 2), hevc(1, 1), hevc(1, 1)]),
            (Coding::Av1, [av1(true, 0), av1(false, 1), av1(false, 0), av1(false, 1), av1(false, 0), av1(false, 0)]),
        ];
        for (coding, pictures) in all {
            let mut chain = Chain::new(coding);
            assert_eq!(pictures.map(|picture| chain.back(&picture)), [0, 1, 2, 1, 2, 1], "{coding:?}");
        }
    }

    #[test]
    fn picks_what_both_can_do() {
        use Coding::*;
        assert_eq!(Coding::best(&[Av1, H264], &[H264, Hevc, Av1]), Av1);
        assert_eq!(Coding::best(&[Av1, H264], &[Hevc, H264, Unknown]), H264);
        assert_eq!(Coding::best(&[], &[]), H264);
        assert_eq!(serde_json::from_str::<Vec<Coding>>(r#"["av2","av1"]"#).unwrap(), [Unknown, Av1]);
    }
}

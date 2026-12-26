//! Pictures are too big for one packet, so they travel in pieces, and come back together in order.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::{Duration, Instant},
};

/// What fits into a packet that every network lets through, with everything around it.
pub const PIECE: usize = 1150;

/// How long to wait for a picture that nothing builds on, when the one after it is there.
const MOMENT: Duration = Duration::from_millis(8);

/// Packets that overtake each other are not lost.
const SHUFFLE: Duration = Duration::from_millis(3);

/// How far back the picture is that this one builds on, the number of the picture, the number of the piece and how many there are.
const HEAD: usize = 7;

/// Cuts a sealed picture into what fits into packets. `back` says how many pictures back the one is that it builds on,
/// or zero if it needs no other.
pub fn cut(number: u32, back: u8, sealed: &[u8]) -> impl Iterator<Item = Vec<u8>> {
    let room = PIECE - HEAD;
    let count = sealed.len().div_ceil(room) as u16;
    sealed.chunks(room).enumerate().map(move |(index, chunk)| {
        let mut piece = Vec::with_capacity(HEAD + chunk.len());
        piece.push(back);
        for part in [number as u16, index as u16, count] {
            piece.extend(part.to_be_bytes());
        }
        piece.extend_from_slice(chunk);
        piece
    })
}

/// What a piece says about itself in the open, for whoever passes it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    /// How many pictures back the one is that this picture builds on. Zero for one that somebody can begin with.
    pub back: u8,
    pub picture: u16,
    pub index: u16,
    pub count: u16,
}

impl Piece {
    pub fn read(data: &[u8]) -> Option<Self> {
        let &[back, n1, n2, i1, i2, c1, c2] = data.first_chunk::<HEAD>()?;
        let [picture, index, count] = [[n1, n2], [i1, i2], [c1, c2]].map(u16::from_be_bytes);
        (index < count).then_some(Self { back, picture, index, count })
    }

    pub fn is_last(self) -> bool {
        self.index + 1 == self.count
    }
}

/// A picture that is complete, still sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    /// Only the last 16 bits mean something.
    pub number: u16,
    pub back: u8,
    pub time: u32,
    pub data: Vec<u8>,
}

/// A piece that did not arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Missing {
    picture: u16,
    /// None when nothing of the picture arrived, so nobody knows how many pieces it has.
    piece: Option<u16>,
}

/// What stands for all pieces of a picture. No picture has that many.
const ALL: u16 = u16::MAX;

impl Missing {
    /// How many fit into one packet.
    pub const MOST: usize = 200;

    pub fn write(all: &[Self]) -> Vec<u8> {
        all.iter().flat_map(|one| [one.picture, one.piece.unwrap_or(ALL)]).flat_map(u16::to_be_bytes).collect()
    }

    pub fn is_it(self, picture: u16, piece: u16) -> bool {
        self.picture == picture && self.piece.is_none_or(|missing| missing == piece)
    }

    pub fn read(data: &[u8]) -> impl Iterator<Item = Self> {
        data.as_chunks::<4>().0.iter().map(|&[p1, p2, n1, n2]| {
            let piece = u16::from_be_bytes([n1, n2]);
            Self { picture: u16::from_be_bytes([p1, p2]), piece: (piece != ALL).then_some(piece) }
        })
    }
}

/// What was sent a short time ago, in case somebody misses it.
#[derive(Default)]
pub struct Sent {
    pictures: VecDeque<(Instant, u16, u32, Vec<Vec<u8>>)>,
}

impl Sent {
    pub fn keep(&mut self, now: Instant, number: u32, time: u32, pieces: Vec<Vec<u8>>) {
        while self.pictures.front().is_some_and(|(at, ..)| now > *at + Duration::from_secs(1)) {
            self.pictures.pop_front();
        }
        self.pictures.push_back((now, number as u16, time, pieces));
    }

    /// The time of the picture and the pieces.
    pub fn again(&self, missing: Missing) -> (u32, &[Vec<u8>]) {
        let Some((_, _, time, pieces)) = self.pictures.iter().rev().find(|(_, number, ..)| *number == missing.picture)
        else {
            return (0, &[]);
        };
        let which = missing.piece.map(usize::from).map_or(0..pieces.len(), |piece| piece..piece + 1);
        (*time, pieces.get(which).unwrap_or_default())
    }
}

struct Unfinished {
    back: u8,
    time: u32,
    /// Empty as long as nothing of the picture arrived.
    pieces: Vec<Part>,
    missing: usize,
    since: Instant,
    /// When something of it arrived last.
    touched: Instant,
    finished: Option<Instant>,
    asked: Option<Instant>,
}

#[derive(Clone, Default)]
struct Part {
    data: Option<Vec<u8>>,
    asked: Option<Instant>,
}

impl Unfinished {
    fn unknown(now: Instant) -> Self {
        Self { back: 0, time: 0, pieces: Vec::new(), missing: 1, since: now, touched: now, finished: None, asked: None }
    }
}

/// Puts pictures together and gives them out in order.
///
/// Most pictures only say what changed since another one, and tell how far back that one is. When one is lost for good
/// that nothing builds on, nobody notices. Otherwise a new beginning is needed.
#[derive(Default)]
pub struct Gathering {
    pictures: BTreeMap<u32, Unfinished>,
    /// The numbers of pictures that were given out, as far back as anything can build on them.
    given: BTreeSet<u32>,
    newest: Option<u32>,
    lost: bool,
    asked: Option<Instant>,
}

/// More pictures than this are not kept: two seconds at 60 a second.
const MOST: usize = 120;

impl Gathering {
    pub fn arrived(&mut self, now: Instant, time: u32, piece: &[u8]) {
        let Some((&[back, n1, n2, i1, i2, c1, c2], chunk)) = piece.split_first_chunk::<HEAD>() else { return };
        let short = u16::from_be_bytes([n1, n2]);
        let (index, count) = (usize::from(u16::from_be_bytes([i1, i2])), usize::from(u16::from_be_bytes([c1, c2])));
        // The number begins again at zero after 65,536. The nearest one to the newest is meant. Whoever joins late does
        // not know how often that happened, and only the last 16 bits are ever compared with anything.
        let newest = self.newest.unwrap_or(0x1_0000 + u32::from(short));
        let number = newest.wrapping_add_signed(i32::from(short.wrapping_sub(newest as u16) as i16));
        let old = self.given.last().is_some_and(|last| number <= *last);
        if index >= count || chunk.len() > PIECE - HEAD || old {
            return;
        }
        // What was skipped is missing, or a little late.
        for skipped in newest.max(number.saturating_sub(MOST as u32)) + 1..number {
            self.pictures.entry(skipped).or_insert_with(|| Unfinished::unknown(now));
        }
        self.newest = self.newest.max(Some(number));
        let picture = self.pictures.entry(number).or_insert_with(|| Unfinished::unknown(now));
        if picture.pieces.is_empty() {
            (picture.back, picture.time, picture.missing) = (back, time, count);
            picture.pieces = vec![Part::default(); count];
        }
        if (picture.back, picture.time, picture.pieces.len()) != (back, time, count) {
            return;
        }
        picture.touched = now;
        if picture.pieces[index].data.is_none() {
            picture.pieces[index].data = Some(chunk.to_vec());
            picture.missing -= 1;
            if picture.missing == 0 {
                picture.finished = Some(now);
            }
        }
        while self.pictures.len() > MOST {
            self.pictures.pop_first();
        }
    }

    /// The next picture, if it is there. `patience` is how long to wait for one that is late while others are here.
    pub fn next(&mut self, now: Instant, patience: Duration) -> Option<Sealed> {
        let last = self.given.last().copied();
        let usable = |(number, picture): (&u32, &Unfinished)| {
            let ready = picture.finished?;
            let back = u32::from(picture.back);
            let fits = back == 0 || number.checked_sub(back).is_some_and(|base| self.given.contains(&base));
            // One in between may only be a moment late.
            let in_order = last.is_none_or(|last| *number == last + 1) || now >= ready + MOMENT;
            (fits && in_order).then_some(*number)
        };
        let Some(number) = self.pictures.iter().find_map(usable) else {
            self.lost |= self.pictures.values().next().is_some_and(|oldest| now >= oldest.since + patience);
            return None;
        };
        let picture = self.pictures.remove(&number)?;
        self.pictures = self.pictures.split_off(&number);
        self.given.insert(number);
        self.given = self.given.split_off(&number.saturating_sub(u32::from(u8::MAX)));
        self.lost = false;
        self.asked = None;
        let data = picture.pieces.into_iter().filter_map(|piece| piece.data).flatten().collect();
        Some(Sealed { number: number as u16, back: picture.back, time: picture.time, data })
    }

    /// The picture that was given out last cannot be used after all, so nothing can build on it.
    pub fn broken(&mut self) {
        // The number stays the last one, but what comes before it is as useless.
        self.given = self.given.split_off(&self.given.last().copied().unwrap_or_default());
        self.lost = true;
    }

    /// What to ask for again. Nothing is asked for twice before the answer can be here, and nothing that may still come by
    /// itself: `tail` is how long after a picture its spare packets come.
    pub fn missing(&mut self, now: Instant, round_trip: Duration, tail: Duration) -> Vec<Missing> {
        let mut all = Vec::new();
        // Once the pictures after it are useless anyway, only a new beginning helps.
        if self.lost {
            return all;
        }
        let again = round_trip * 5 / 4 + MOMENT + tail;
        for (number, picture) in self.pictures.iter_mut().filter(|(_, picture)| picture.finished.is_none()) {
            let mut ask = |asked: &mut Option<Instant>, piece| {
                if all.len() < Missing::MOST && asked.is_none_or(|asked| now >= asked + again) {
                    *asked = Some(now);
                    all.push(Missing { picture: *number as u16, piece });
                }
            };
            let quiet = now >= picture.touched + SHUFFLE + tail;
            if picture.pieces.is_empty() {
                if quiet {
                    ask(&mut picture.asked, None);
                }
                continue;
            }
            // The last pieces of the newest picture may still be on their way.
            let end = match picture.pieces.iter().rposition(|piece| piece.data.is_some()) {
                Some(last) if self.newest == Some(*number) => last,
                _ => picture.pieces.len(),
            };
            let end = match quiet {
                true => end,
                false if tail.is_zero() => end.saturating_sub(8),
                false => 0,
            };
            for (index, piece) in picture.pieces[..end].iter_mut().enumerate() {
                if piece.data.is_none() {
                    ask(&mut piece.asked, Some(index as u16));
                }
            }
        }
        all
    }

    /// When to look again, if nothing arrives.
    pub fn wake(&self, now: Instant, patience: Duration) -> Option<Instant> {
        if !self.lost && self.pictures.values().any(|picture| picture.finished.is_none()) {
            return Some(now + SHUFFLE);
        }
        let late = self.pictures.values().next().filter(|_| !self.lost).map(|oldest| oldest.since + patience);
        let ready = self.pictures.values().filter_map(|picture| picture.finished).map(|ready| ready + MOMENT);
        late.into_iter().chain(ready).filter(|at| *at > now).min()
    }

    /// Whether to ask for a whole picture now. Says so again after a while, in case it got lost.
    pub fn should_ask(&mut self, now: Instant, again: Duration) -> bool {
        // As long as nothing arrived at all, there is nothing to look at.
        let begun = self.newest.is_none() || !self.given.is_empty();
        let should = (self.lost || !begun) && self.asked.is_none_or(|asked| now >= asked + again);
        if should {
            self.asked = Some(now);
        }
        should
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATIENCE: Duration = Duration::from_millis(100);

    fn picture(number: u32, flags: u8) -> Vec<Vec<u8>> {
        cut(number, flags, &vec![number as u8; 3000]).collect()
    }

    fn numbers(gathering: &mut Gathering, now: Instant) -> Vec<u16> {
        std::iter::from_fn(|| gathering.next(now, PATIENCE)).map(|picture| picture.number).collect()
    }

    fn arrive(gathering: &mut Gathering, number: u32, back: u8, now: Instant) {
        for piece in picture(number, back) {
            gathering.arrived(now, number, &piece);
        }
    }

    #[test]
    fn puts_pieces_together_in_any_order() {
        let (mut gathering, now) = (Gathering::default(), Instant::now());
        arrive(&mut gathering, 0, 0, now);
        let first = gathering.next(now, PATIENCE).unwrap();
        assert_eq!((first.number, first.data), (0, vec![0; 3000]));
        for number in [2, 1] {
            for piece in picture(number, 1).iter().rev() {
                gathering.arrived(now, number, piece);
            }
        }
        assert_eq!(numbers(&mut gathering, now), [1, 2]);
    }

    #[test]
    fn waits_a_little_and_then_wants_a_whole_picture() {
        let (mut gathering, now) = (Gathering::default(), Instant::now());
        arrive(&mut gathering, 0, 0, now);
        arrive(&mut gathering, 2, 1, now);
        assert_eq!(numbers(&mut gathering, now), [0]);
        assert!(!gathering.should_ask(now, PATIENCE));
        let later = now + PATIENCE;
        assert!(numbers(&mut gathering, later).is_empty());
        assert!(gathering.should_ask(later, PATIENCE) && !gathering.should_ask(later, PATIENCE));
        arrive(&mut gathering, 3, 0, later);
        arrive(&mut gathering, 4, 1, later);
        assert_eq!(numbers(&mut gathering, later + MOMENT), [3, 4]);
        assert!(!gathering.should_ask(later + PATIENCE, PATIENCE));
    }

    #[test]
    fn goes_on_without_a_picture_that_nothing_builds_on() {
        let (mut gathering, now) = (Gathering::default(), Instant::now());
        arrive(&mut gathering, 0, 0, now);
        arrive(&mut gathering, 2, 2, now);
        arrive(&mut gathering, 3, 1, now);
        assert_eq!(numbers(&mut gathering, now), [0]);
        assert_eq!(numbers(&mut gathering, now + MOMENT), [2, 3]);
        assert!(!gathering.should_ask(now + PATIENCE, PATIENCE));
    }

    #[test]
    fn asks_for_what_is_missing_and_gets_it() {
        let (mut gathering, mut sent, now) = (Gathering::default(), Sent::default(), Instant::now());
        for number in 0..4_u32 {
            let pieces = picture(number, number.min(1) as u8);
            for (index, piece) in pieces.iter().enumerate() {
                if number != 2 && (number, index) != (1, 1) {
                    gathering.arrived(now, number, piece);
                }
            }
            sent.keep(now, number, number, pieces);
        }
        assert_eq!(numbers(&mut gathering, now), [0]);
        let later = now + SHUFFLE;
        let missing = gathering.missing(later, PATIENCE, Duration::ZERO);
        let expected = [(1, Some(1)), (2, None)].map(|(picture, piece)| Missing { picture, piece });
        assert_eq!(missing, expected);
        assert!(gathering.missing(later, PATIENCE, Duration::ZERO).is_empty());
        for missing in Missing::read(&Missing::write(&missing)) {
            let (time, pieces) = sent.again(missing);
            pieces.iter().for_each(|piece| gathering.arrived(later, time, piece));
        }
        assert_eq!(numbers(&mut gathering, later), [1, 2, 3]);
    }

    #[test]
    fn counts_on_after_the_short_number_begins_again() {
        let (mut gathering, now) = (Gathering::default(), Instant::now());
        let mut heard = Vec::new();
        for number in 40_000..140_000 {
            for piece in cut(number, u8::from(number > 40_000), &[1]) {
                gathering.arrived(now, number, &piece);
            }
            heard.extend(numbers(&mut gathering, now));
        }
        assert!(heard.into_iter().eq((40_000..140_000).map(|number| number as u16)));
    }
}

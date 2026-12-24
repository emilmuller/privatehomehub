//! Notices within a moment that a line became too narrow.
//!
//! When a line suddenly gets slow, everything that is sent piles up in front of the narrow place, the voice as well.
//! WebRTC finds out how much fits from how the time between packets changes, which is careful and takes seconds. The
//! end where things arrive sees it much sooner: suddenly everything is late together. And what still arrives while it
//! piles up is exactly what fits. So that end says both to the other one, which makes room at once, and sends nearly
//! nothing until the pile is gone.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// What the end where things arrive tells the other one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    /// Everything has to wait for so long on the way, and all that fits through are so many bits per second.
    Jam { waits: Duration, fits: u32 },
    /// Nothing waits anymore.
    Over,
    /// From time to time: things do not wait, but so many percent of them got lost.
    Calm { lost: u8 },
    /// An answer to a [`Peek`]: so many bits per second seem to fit.
    Peeked { fits: u32 },
}

impl Report {
    pub fn write(self) -> Vec<u8> {
        match self {
            Self::Jam { waits, fits } => {
                let waits = waits.as_millis().min(u16::MAX.into()) as u16;
                [&[0][..], &waits.to_be_bytes(), &fits.to_be_bytes()].concat()
            }
            Self::Over => vec![1],
            Self::Calm { lost } => vec![2, lost],
            Self::Peeked { fits } => [&[3][..], &fits.to_be_bytes()].concat(),
        }
    }

    pub fn read(data: &[u8]) -> Option<Self> {
        match data {
            [0, a, b, fits @ ..] => {
                let waits = Duration::from_millis(u16::from_be_bytes([*a, *b]).into());
                Some(Self::Jam { waits, fits: u32::from_be_bytes(*fits.first_chunk()?) })
            }
            [1, ..] => Some(Self::Over),
            [2, lost, ..] => Some(Self::Calm { lost: (*lost).min(100) }),
            [3, fits @ ..] => Some(Self::Peeked { fits: u32::from_be_bytes(*fits.first_chunk()?) }),
            _ => None,
        }
    }
}

/// Everything has to be at least so late. A little less happens on any wireless line.
const LATE: i64 = 60_000;
/// It has to stay late for so long, and for so many packets. A line that pauses for a moment brings everything at once
/// afterwards, and the last of that is not late anymore.
const STAYS: Duration = Duration::from_millis(60);
const PACKETS: u32 = 4;
/// How often the other end hears that all is well, and what that means: in this time something came nearly without
/// waiting.
pub const CALM: Duration = Duration::from_millis(500);
const QUICK: i64 = 15_000;
/// How often the other end hears of a jam, because what it is told gets lost as well sometimes.
const OFTEN: Duration = Duration::from_millis(50);
/// How often it hears that the jam is over.
const OVER: u32 = 3;
/// From what arrived in this time the line knows how much fits.
const RECENT: Duration = Duration::from_millis(400);
/// How long the shortest time on the way counts as the usual one.
const USUAL: Duration = Duration::from_secs(20);
/// If nothing changes for so long although less is sent, this is no jam. The way itself has become longer, for example
/// because somebody left their Wi-Fi.
const PATIENCE: Duration = Duration::from_secs(1);

/// A voice always sends something. If nothing came for so long, there was no connection.
const GONE: Duration = Duration::from_millis(250);
/// What comes later than this after the packets behind it is as good as lost.
const LONGEST_SHUFFLE: Duration = Duration::from_millis(80);

/// The end where things arrive.
#[derive(Default)]
pub struct Watch {
    /// How long the newest packet took, in microseconds. The clocks of both ends differ, so only changes mean something.
    way: Option<i64>,
    /// The shortest times, each shorter than all that came after it.
    shortest: VecDeque<(Instant, i64)>,
    late: Option<Late>,
    told: Option<Instant>,
    /// How many times it still has to be said that a jam is over.
    over: u32,
    usual: Usual,
    calm: Option<Calm>,
    /// When the newest packets came, by number, and how late those are that others overtook.
    newest: VecDeque<(u16, Instant)>,
    shuffle: Duration,
}

/// What came since the last report that all is well.
struct Calm {
    since: Instant,
    /// The shortest wait.
    waits: i64,
    number: u16,
    came: u16,
}

/// How much arrives when nothing is late.
#[derive(Default)]
struct Usual {
    since: Option<Instant>,
    bytes: usize,
    rate: f64,
}

/// A time in which everything was late.
struct Late {
    since: Instant,
    /// When what came lately came, and how large it was on the line. All of it after `from`.
    came: VecDeque<(Instant, usize)>,
    from: Instant,
    packets: u32,
    looked: Look,
}

/// What it looked like a moment ago.
#[derive(Clone, Copy)]
struct Look {
    at: Instant,
    waits: i64,
    /// The number of the newest packet, and how many came since.
    number: u16,
    came: u16,
}

/// The time on the way is only known within a minute, so it is counted on from the one before.
const AROUND: i64 = 64_000_000;

impl Watch {
    /// Something came, whatever it is, so many bytes large on the line. If it is one of the numbered packets, then
    /// [`Watch::packet`] has to hear of it afterwards.
    pub fn came(&mut self, now: Instant, bytes: usize, is_numbered: bool) {
        if let Some(calm) = &mut self.calm {
            calm.came = calm.came.wrapping_add(is_numbered.into());
        }
        if let Some(late) = &mut self.late {
            late.came.push_back((now, bytes));
            late.looked.came = late.looked.came.wrapping_add(is_numbered.into());
            while let Some((at, _)) = late.came.pop_front_if(|(at, _)| now > *at + RECENT) {
                late.from = at;
            }
            return;
        }
        let since = *self.usual.since.get_or_insert(now);
        self.usual.bytes += bytes;
        if now >= since + PATIENCE {
            let rate = self.usual.bytes as f64 * 8. / (now - since).as_secs_f64();
            self.usual = Usual { since: Some(now), bytes: 0, rate };
        }
    }

    /// When a packet was sent, by the clock of the other end, and its number among all that were sent. Returns what the
    /// other end should hear, if anything.
    pub fn packet(&mut self, now: Instant, sent: Instant, number: u16) -> Option<Report> {
        // Nothing came at all for a while. That tells nothing about how much gets lost otherwise.
        if self.newest.back().is_some_and(|(_, at)| now > *at + GONE) {
            self.calm = None;
        }
        self.shuffled(now, number);
        let took = now.saturating_duration_since(sent).as_micros() as i64;
        let way = self.way.map_or(took, |before| before + (took - before + AROUND / 2).rem_euclid(AROUND) - AROUND / 2);
        self.way = Some(way);
        while self.shortest.pop_back_if(|(_, other)| *other >= way).is_some() {}
        self.shortest.push_back((now, way));
        while self.shortest.pop_front_if(|(at, _)| now > *at + USUAL).is_some() {}
        let waits = way - self.shortest.front().map_or(way, |(_, usual)| *usual);
        if waits < LATE {
            self.late = None;
            return self.is_over(now).or_else(|| self.is_calm(now, waits, number));
        }
        let look = Look { at: now, waits, number, came: 0 };
        let late = self.late.get_or_insert_with(|| Late {
            since: now,
            came: VecDeque::new(),
            from: now,
            packets: 0,
            looked: look,
        });
        late.packets += 1;
        if now < late.since + STAYS || late.packets < PACKETS {
            return None;
        }
        if now >= late.looked.at + PATIENCE {
            let is_same = (waits - late.looked.waits).abs() < late.looked.waits / 7;
            let sent = u32::from(number.wrapping_sub(late.looked.number));
            if is_same && u32::from(late.looked.came) * 20 > sent * 19 {
                self.shortest = [(now, way)].into();
                self.late = None;
                return self.is_over(now);
            }
            late.looked = look;
        }
        if self.told.is_some_and(|told| now < told + OFTEN) {
            return None;
        }
        let bits = late.came.iter().map(|(_, bytes)| *bytes as f64 * 8.).sum::<f64>();
        let took = (now - late.from).max(Duration::from_millis(10)).as_secs_f64();
        (self.told, self.over) = (Some(now), OVER);
        self.calm = None;
        let fits = (bits / took).min(f64::from(u32::MAX)) as u32;
        Some(Report::Jam { waits: Duration::from_micros(waits as u64), fits })
    }

    /// How long after others packets still come that were sent before them. Nothing is lost before that.
    pub fn shuffle(&self) -> Duration {
        self.shuffle
    }

    fn shuffled(&mut self, now: Instant, number: u16) {
        let is_after = |other: u16| (1..0x8000).contains(&other.wrapping_sub(number));
        let overtook = self.newest.iter().find(|(other, _)| is_after(*other)).map(|(_, at)| now - *at);
        // It is forgotten within some seconds.
        self.shuffle = overtook.unwrap_or_default().max(self.shuffle - self.shuffle / 512).min(LONGEST_SHUFFLE);
        if self.newest.len() >= 64 {
            self.newest.pop_front();
        }
        self.newest.push_back((number, now));
    }

    /// Whether so many bits a second are only a small part of what came before.
    pub fn is_much_less(&self, fits: u32) -> bool {
        f64::from(fits) < self.usual.rate / 3.
    }

    fn is_over(&mut self, now: Instant) -> Option<Report> {
        if self.over == 0 || self.over < OVER && self.told.is_some_and(|told| now < told + OFTEN) {
            return None;
        }
        self.over -= 1;
        self.told = (self.over > 0).then_some(now);
        Some(Report::Over)
    }

    fn is_calm(&mut self, now: Instant, waits: i64, number: u16) -> Option<Report> {
        let calm = self.calm.get_or_insert(Calm { since: now, waits, number, came: 0 });
        calm.waits = calm.waits.min(waits);
        if now < calm.since + CALM {
            return None;
        }
        let sent = u32::from(number.wrapping_sub(calm.number));
        let lost = sent.saturating_sub(calm.came.into()) * 100 / sent.max(1);
        let is_calm = calm.waits < QUICK;
        self.calm = Some(Calm { since: now, waits, number, came: 0 });
        is_calm.then_some(Report::Calm { lost: lost as u8 })
    }
}

/// Finds out whether a slow line has become better, without filling it: a few small packets are sent at once, and the
/// slower the line is the further apart they arrive. On a line that is still slow this delays nothing that anybody would
/// notice, so it can be done all the time.
pub struct Peek;

impl Peek {
    /// They take so long on a line that is as slow as it was.
    const TAKES: Duration = Duration::from_millis(40);
    const PACKETS: u8 = 3;

    /// What to send at once if so many bits a second fitted before, and so many bytes are around each packet.
    pub fn packets(fits: u32, around: usize) -> impl Iterator<Item = Vec<u8>> {
        let bytes = f64::from(fits) * Self::TAKES.as_secs_f64() / 8. / f64::from(Self::PACKETS);
        let size = (bytes as usize).saturating_sub(around).clamp(8, 1100);
        std::iter::repeat_n(vec![0; size], Self::PACKETS.into())
    }
}

/// The end where they arrive.
#[derive(Default)]
pub struct Peeked {
    /// Which ones these are, when the first came, and how many came. Some overtake others.
    now: Option<(u32, Instant, u8)>,
}

impl Peeked {
    /// One of them came, so many bytes large on the line.
    pub fn came(&mut self, now: Instant, which: u32, bytes: usize) -> Option<Report> {
        let (_, first, came) = match &mut self.now {
            Some(peek) if peek.0 == which => peek,
            peek => peek.insert((which, now, 0)),
        };
        *came += 1;
        if *came != Peek::PACKETS {
            return None;
        }
        let took = (now - *first).as_secs_f64().max(0.0005);
        let bits = bytes as f64 * 8. * f64::from(Peek::PACKETS - 1);
        Some(Report::Peeked { fits: (bits / took).min(f64::from(u32::MAX)) as u32 })
    }
}

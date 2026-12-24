//! Spare packets for pictures, on lines that lose things all the time.
//!
//! A picture is many packets, and it is useless until the last of them is there. If one in five gets lost, nearly every
//! picture misses some, and asking for them takes a whole way there and back, several times. So a few spare packets go
//! along with each picture (Reed-Solomon). It does not matter which packets get lost: as long as enough arrive, whatever
//! they are, the missing ones can be worked out from the others at once.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// So many packets have spare ones together at most. Larger pictures are several bundles.
const BUNDLE: usize = 128;
/// Below this share of lost packets, asking for the few that are missing is better.
const WORTH_IT: f64 = 0.02;
/// Things get lost together. So many at once is common.
const TOGETHER: f64 = 3.;
/// What a bundle is, before what is in a spare packet: the number of its first packet, how many it has, how many spare
/// ones there are and which of them this is.
const HEAD: usize = 5;
/// How long a packet is and which time it belongs to, before what is in it.
const LABEL: usize = 6;
/// How long the other end keeps packets in case spare ones come, after the last that did.
const EXPECTS: Duration = Duration::from_secs(10);
const KEPT: usize = 4 * BUNDLE;
const BUNDLES: usize = 16;

/// How many spare packets so many packets need if this share gets lost.
pub fn needed(packets: usize, lost: f64) -> usize {
    if lost < WORTH_IT {
        return 0;
    }
    let (packets, lost) = (packets as f64, lost.min(0.5));
    let usually = packets * lost / (1. - lost);
    let unluckily = (packets * lost * (1. - lost) * TOGETHER).sqrt();
    (usually + unluckily).ceil().min(packets) as usize
}

/// The end that sends.
#[derive(Default)]
pub struct Spares {
    first: u16,
    bundle: Vec<Vec<u8>>,
}

impl Spares {
    /// A packet is sent. Returns the spare ones that go after it. `is_last` says that a picture ends here.
    pub fn sent(&mut self, number: u16, time: u32, data: &[u8], is_last: bool, lost: f64) -> Vec<Vec<u8>> {
        if lost < WORTH_IT {
            self.bundle.clear();
            return Vec::new();
        }
        if number != self.first.wrapping_add(self.bundle.len() as u16) {
            self.bundle.clear();
        }
        if self.bundle.is_empty() {
            self.first = number;
        }
        self.bundle.push(label(time, data));
        if !is_last && self.bundle.len() < BUNDLE {
            return Vec::new();
        }
        let mut bundle = std::mem::take(&mut self.bundle);
        let (count, spares) = (bundle.len(), needed(bundle.len(), lost).max(1));
        let size = bundle.iter().map(Vec::len).max().unwrap_or_default().next_multiple_of(2);
        bundle.iter_mut().for_each(|packet| packet.resize(size, 0));
        let head = |which: usize| {
            let [a, b] = self.first.to_be_bytes();
            [a, b, count as u8, spares as u8, which as u8]
        };
        match reed_solomon_simd::encode(count, spares, &bundle) {
            Ok(made) => made.iter().enumerate().map(|(which, spare)| [&head(which)[..], spare].concat()).collect(),
            Err(error) => {
                tracing::debug!("No spare packets for {count} of {size} bytes: {error}");
                Vec::new()
            }
        }
    }
}

fn label(time: u32, data: &[u8]) -> Vec<u8> {
    [&(data.len() as u16).to_be_bytes()[..], &time.to_be_bytes(), data].concat()
}

fn read(packet: &[u8]) -> Option<(u32, Vec<u8>)> {
    let (label, data) = packet.split_first_chunk::<LABEL>()?;
    let length = usize::from(u16::from_be_bytes([label[0], label[1]]));
    let time = u32::from_be_bytes([label[2], label[3], label[4], label[5]]);
    Some((time, data.get(..length)?.to_vec()))
}

/// The end where they arrive.
#[derive(Default)]
pub struct Mender {
    expects: Option<Instant>,
    kept: VecDeque<(u16, Vec<u8>)>,
    bundles: VecDeque<Bundle>,
    /// When the last packet came that is no spare one.
    last: Option<Instant>,
    /// How long after the last packet of a picture its spare ones are there.
    tail: Duration,
}

struct Bundle {
    first: u16,
    count: usize,
    all: usize,
    /// Empty once nothing is missing anymore.
    spares: Vec<(usize, Vec<u8>)>,
    is_whole: bool,
}

/// A packet that never came, and the time it belongs to.
pub type Mended = (u32, Vec<u8>);

impl Mender {
    fn is_awake(&self, now: Instant) -> bool {
        self.expects.is_some_and(|until| now < until)
    }

    /// How long to wait after the last packet before anything is missing for sure.
    pub fn tail(&self, now: Instant) -> Duration {
        if self.is_awake(now) { self.tail } else { Duration::ZERO }
    }

    pub fn came(&mut self, now: Instant, number: u16, time: u32, data: &[u8]) -> Vec<Mended> {
        self.last = Some(now);
        if !self.is_awake(now) {
            self.kept.clear();
            return Vec::new();
        }
        self.keep(number, label(time, data));
        let bundle =
            self.bundles.iter().rposition(|bundle| usize::from(number.wrapping_sub(bundle.first)) < bundle.count);
        bundle.map(|bundle| self.mend(bundle)).unwrap_or_default()
    }

    fn keep(&mut self, number: u16, packet: Vec<u8>) {
        if self.kept.len() >= KEPT {
            self.kept.pop_front();
        }
        self.kept.push_back((number, packet));
    }

    pub fn spare(&mut self, now: Instant, data: &[u8]) -> Vec<Mended> {
        self.expects = Some(now + EXPECTS);
        let took = self.last.map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        // Longer than that is no delay but a pause.
        if took < Duration::from_millis(150) {
            self.tail = took.max(self.tail - self.tail / 64);
        }
        let Some((&[a, b, count, all, which], spare)) = data.split_first_chunk::<HEAD>() else { return Vec::new() };
        let first = u16::from_be_bytes([a, b]);
        let (count, all, which) = (usize::from(count), usize::from(all), usize::from(which));
        if count == 0 || count > BUNDLE || which >= all || all > BUNDLE || spare.len() < LABEL || spare.len() % 2 == 1 {
            return Vec::new();
        }
        let is_it = |bundle: &Bundle| (bundle.first, bundle.count, bundle.all) == (first, count, all);
        let bundle = self.bundles.iter().rposition(is_it).unwrap_or_else(|| {
            if self.bundles.len() >= BUNDLES {
                self.bundles.pop_front();
            }
            self.bundles.push_back(Bundle { first, count, all, spares: Vec::new(), is_whole: false });
            self.bundles.len() - 1
        });
        let known = &mut self.bundles[bundle];
        let fits = known.spares.iter().all(|(other, data)| *other != which && data.len() == spare.len());
        if known.is_whole || !fits {
            return Vec::new();
        }
        known.spares.push((which, spare.to_vec()));
        self.mend(bundle)
    }

    fn mend(&mut self, which: usize) -> Vec<Mended> {
        let Self { kept, bundles, .. } = self;
        let bundle = &mut bundles[which];
        let Some(size) = bundle.spares.first().map(|(_, spare)| spare.len()).filter(|_| !bundle.is_whole) else {
            return Vec::new();
        };
        let mut have = vec![None; bundle.count];
        for (number, packet) in kept.iter().filter(|(_, packet)| packet.len() <= size) {
            if let Some(place) = have.get_mut(usize::from(number.wrapping_sub(bundle.first))) {
                *place = Some(packet);
            }
        }
        let missing = have.iter().filter(|packet| packet.is_none()).count();
        if missing > bundle.spares.len() {
            return Vec::new();
        }
        bundle.is_whole = true;
        let spares = std::mem::take(&mut bundle.spares);
        if missing == 0 {
            return Vec::new();
        }
        let have = have.into_iter().enumerate().filter_map(|(at, packet)| {
            let mut packet = packet?.clone();
            packet.resize(size, 0);
            Some((at, packet))
        });
        let mended = match reed_solomon_simd::decode(bundle.count, bundle.all, have, spares) {
            Ok(mended) => mended,
            Err(error) => {
                tracing::debug!("Spare packets do not fit: {error}");
                return Vec::new();
            }
        };
        let mut mended: Vec<_> = mended.into_iter().collect();
        mended.sort_unstable_by_key(|(at, _)| *at);
        mended.iter().filter_map(|(_, packet)| read(packet)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(number: u16) -> (u32, Vec<u8>) {
        (u32::from(number) / 20, vec![number as u8; 1150 - usize::from(number) % 20 * 7])
    }

    /// Sends pictures of 20 packets each and loses some. Returns what the other end has in the end.
    fn arrives(lost: impl Fn(u16, bool) -> bool) -> Vec<(u32, Vec<u8>)> {
        let (mut spares, mut mender, now) = (Spares::default(), Mender::default(), Instant::now());
        let mut all = Vec::new();
        for number in 0..200_u16 {
            let (time, data) = packet(number);
            let made = spares.sent(number, time, &data, number % 20 == 19, 0.2);
            if !lost(number, false) {
                all.extend(mender.came(now, number, time, &data));
                all.push((time, data));
            }
            for (at, spare) in made.iter().enumerate() {
                assert!(spare.len() <= 1161);
                if !lost(at as u16, true) {
                    all.extend(mender.spare(now, spare));
                }
            }
        }
        all.sort();
        all
    }

    #[test]
    fn works_out_what_got_lost() {
        let mut expected: Vec<_> = (0..200).map(packet).collect();
        expected.sort();
        assert_eq!(arrives(|_, _| false), expected);
        // The other end only keeps packets once it saw a spare one, so the first picture has to do without.
        let some = |number: u16, is_spare: bool| !is_spare && number > 20 && number % 20 < 5;
        assert_eq!(arrives(some), expected);
        let most = |number: u16, is_spare: bool| !is_spare && number > 20 && number % 20 < 15;
        assert!(arrives(most).len() < 100);
    }

    #[test]
    fn takes_no_harm_from_nonsense() {
        let (mut mender, now) = (Mender::default(), Instant::now());
        for length in 0..40 {
            for byte in [0, 1, 2, 127, 128, 255] {
                assert!(mender.spare(now, &vec![byte; length]).is_empty());
            }
        }
        assert!(mender.came(now, 0, 0, &[1, 2, 3]).is_empty());
    }

    #[test]
    fn a_line_that_loses_nothing_has_no_spare_packets() {
        assert_eq!(needed(100, 0.01), 0);
        assert!((4..=8).contains(&needed(11, 0.2)));
        assert!(needed(100, 0.2) < 50);
        assert!(Spares::default().sent(0, 0, &[1], true, 0.).is_empty());
    }
}

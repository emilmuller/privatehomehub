//! What a home remembers of its devices over a restart, so that both sides don't have to prove again who they are.
//!
//! That takes two long messages, which are the first to get lost on the way to a device with a battery. With what both
//! have agreed on before, two short ones are enough. A device that has forgotten it just goes the long way once more.

use std::{
    net::SocketAddr,
    num::NonZeroU8,
    time::{Duration, SystemTime},
};

use rs_matter::{
    crypto::CanonAeadKey,
    sc::case::resumption::ResumableSession,
    tlv::{FromTLV, TLVElement, TLVTag, ToTLV},
    transport::session::KeptSession,
    utils::storage::WriteBuf,
};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// More than one of them takes.
const LONGEST: usize = 200;

/// A device that has something to say and hears nothing for so long has given up on the connection.
const GOES_ON: Duration = Duration::from_secs(5 * 60);

/// What was remembered, and what to do when it changes. Whoever has it can take the place of the home, so it belongs in
/// a safe.
pub struct Memory {
    pub known: Zeroizing<Vec<u8>>,
    /// What [`Controller::rest`](crate::Controller::rest) has returned. Whoever keeps it has to forget it before it's used
    /// here: nobody may go on with the same connection twice.
    pub connections: Zeroizing<Vec<u8>>,
    pub keep: Box<dyn Fn(Zeroizing<Vec<u8>>) + Send>,
}

impl Default for Memory {
    /// For a home that forgets everything when it stops.
    fn default() -> Self {
        Self { known: Zeroizing::default(), connections: Zeroizing::default(), keep: Box::new(drop) }
    }
}

/// Each of them with its length in front.
pub(crate) fn write<'a>(all: impl Iterator<Item = &'a ResumableSession>) -> Zeroizing<Vec<u8>> {
    let mut written = Zeroizing::new(Vec::new());
    for one in all {
        let mut buffer = Zeroizing::new([0; LONGEST]);
        let mut to = WriteBuf::new(&mut *buffer);
        if one.to_tlv(&TLVTag::Anonymous, &mut to).is_ok()
            && let Ok(length) = u8::try_from(to.as_slice().len())
        {
            written.push(length);
            written.extend_from_slice(to.as_slice());
        }
    }
    written
}

/// As many of them as can be read. Nothing is lost without one but a little time.
pub(crate) fn read(mut written: &[u8]) -> Vec<ResumableSession> {
    let mut all = Vec::new();
    while let Some((length, rest)) = written.split_first()
        && let Some((one, rest)) = rest.split_at_checked((*length).into())
    {
        all.extend(ResumableSession::from_tlv(&TLVElement::new(one)).ok());
        written = rest;
    }
    all
}

/// The connections as they were when the home ended.
#[derive(Serialize, Deserialize)]
struct Connections {
    at: SystemTime,
    all: Vec<Connection>,
}

#[derive(Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
struct Connection {
    #[zeroize(skip)]
    home: NonZeroU8,
    #[zeroize(skip)]
    groups: [u32; 3],
    from: u64,
    to: u64,
    #[zeroize(skip)]
    address: SocketAddr,
    number: u16,
    their_number: u16,
    receives: [u8; 16],
    sends: [u8; 16],
    next: u32,
    received: (u32, u32),
    pace: (u32, u32, u16),
}

pub(crate) fn write_connections(all: Vec<KeptSession>) -> Zeroizing<Vec<u8>> {
    let connection = |one: KeptSession| Connection {
        home: one.fab_idx,
        groups: one.peer_cat_ids,
        from: one.local_nodeid,
        to: one.peer_nodeid,
        address: one.peer_addr,
        number: one.local_sess_id,
        their_number: one.peer_sess_id,
        receives: *one.dec_key.access(),
        sends: *one.enc_key.access(),
        next: one.msg_ctr,
        received: one.received,
        pace: (one.peer_active_interval_ms, one.peer_idle_interval_ms, one.peer_active_threshold_ms),
    };
    let all = Connections { at: SystemTime::now(), all: all.into_iter().map(connection).collect() };
    serde_json::to_vec(&all).unwrap_or_default().into()
}

/// Those that the devices haven't given up on meanwhile.
pub(crate) fn read_connections(written: &[u8]) -> Vec<KeptSession> {
    let Ok(Connections { at, all }) = serde_json::from_slice(written) else { return Vec::new() };
    if !at.elapsed().is_ok_and(|since| since < GOES_ON) {
        return Vec::new();
    }
    let key = |bytes: &[u8; 16]| {
        let mut key = CanonAeadKey::new();
        key.load_from_array(bytes);
        key
    };
    let session = |one: &Connection| KeptSession {
        fab_idx: one.home,
        peer_cat_ids: one.groups,
        local_nodeid: one.from,
        peer_nodeid: one.to,
        peer_addr: one.address,
        local_sess_id: one.number,
        peer_sess_id: one.their_number,
        dec_key: key(&one.receives),
        enc_key: key(&one.sends),
        msg_ctr: one.next,
        received: one.received,
        peer_active_interval_ms: one.pace.0,
        peer_idle_interval_ms: one.pace.1,
        peer_active_threshold_ms: one.pace.2,
    };
    all.iter().map(session).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_goes_on_with_an_old_connection() {
        let session = KeptSession {
            fab_idx: NonZeroU8::MIN,
            peer_cat_ids: [0; 3],
            local_nodeid: 1,
            peer_nodeid: 2,
            peer_addr: "[fd00::1]:5540".parse().unwrap(),
            local_sess_id: 3,
            peer_sess_id: 4,
            dec_key: CanonAeadKey::new(),
            enc_key: CanonAeadKey::new(),
            msg_ctr: 5,
            received: (6, 7),
            peer_active_interval_ms: 300,
            peer_idle_interval_ms: 5000,
            peer_active_threshold_ms: 4000,
        };
        let written = write_connections(vec![session]);
        let read = read_connections(&written);
        assert_eq!((read[0].peer_nodeid, read[0].msg_ctr, read[0].received), (2, 5, (6, 7)));
        for off_by in [-600_i64, 600] {
            let mut later: serde_json::Value = serde_json::from_slice(&written).unwrap();
            let at = later["at"]["secs_since_epoch"].as_i64().unwrap();
            later["at"]["secs_since_epoch"] = (at + off_by).into();
            assert!(read_connections(later.to_string().as_bytes()).is_empty(), "{off_by}");
        }
        assert!(read_connections(b"[]").is_empty());
    }
}

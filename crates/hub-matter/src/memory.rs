//! What a home remembers of its devices over a restart, so that both sides don't have to prove again who they are.
//!
//! That takes two long messages, which are the first to get lost on the way to a device with a battery. With what both
//! have agreed on before, two short ones are enough. A device that has forgotten it just goes the long way once more.

use rs_matter::{
    sc::case::resumption::ResumableSession,
    tlv::{FromTLV, TLVElement, TLVTag, ToTLV},
    utils::storage::WriteBuf,
};
use zeroize::Zeroizing;

/// More than one of them takes.
const LONGEST: usize = 200;

/// What was remembered, and what to do when it changes. Whoever has it can take the place of the home, so it belongs in
/// a safe.
pub struct Memory {
    pub known: Zeroizing<Vec<u8>>,
    pub keep: Box<dyn Fn(Zeroizing<Vec<u8>>) + Send>,
}

impl Default for Memory {
    /// For a home that forgets everything when it stops.
    fn default() -> Self {
        Self { known: Zeroizing::default(), keep: Box::new(drop) }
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

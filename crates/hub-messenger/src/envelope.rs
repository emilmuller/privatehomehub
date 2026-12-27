//! Sealing something for people instead of devices, so that it opens on any device they will ever sign in on.

use hub_crypto::{locker::Locker, secret::random_bytes};
use hub_protocol::{
    Bytes,
    chats::{Sealed, SealedKey},
};
use openmls_traits::{
    crypto::OpenMlsCrypto,
    types::{HpkeCiphertext, KemOutput},
};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{Error, group::SUITE, identity::Identity, state::Member};

/// What is in the envelope. Something sealed for one purpose does not open for another.
#[derive(Clone, Copy)]
pub enum Purpose {
    Door,
    Copy,
    /// The key to where somebody is.
    Position,
    /// Where somebody is, for the AI of the home.
    ForAi,
}

impl Purpose {
    fn text(self) -> &'static [u8] {
        match self {
            Self::Door => b"private home hub chat door v1",
            Self::Copy => b"private home hub chat copy v1",
            Self::Position => b"private home hub position key v1",
            Self::ForAi => b"private home hub position for the AI v1",
        }
    }
}

pub fn seal<'a>(
    crypto: &impl OpenMlsCrypto,
    purpose: Purpose,
    chat: Uuid,
    members: impl IntoIterator<Item = &'a Member>,
    data: &[u8],
) -> Result<Sealed, Error> {
    let key = Zeroizing::new(random_bytes::<32>());
    let place = [purpose.text(), chat.as_bytes()].concat();
    let keys = members.into_iter().map(|member| {
        let sealing = member.identity.sealing.as_ref();
        let sealed = crypto
            .hpke_seal(SUITE.hpke_config(), sealing, purpose.text(), chat.as_bytes(), key.as_slice())
            .map_err(|_| Error::Keys)?;
        let mut key = sealed.kem_output.as_slice().to_vec();
        key.extend_from_slice(sealed.ciphertext.as_slice());
        Ok(SealedKey { address: member.address, key: key.into() })
    });
    let keys = keys.collect::<Result<_, Error>>()?;
    Ok(Sealed { data: Locker::new(&key).seal(&place, data).into(), keys })
}

/// The ciphertext of X-Wing: 1088 bytes of ML-KEM-768 and 32 of X25519.
pub(crate) const KEM_BYTES: usize = 1120;

pub fn open(
    crypto: &impl OpenMlsCrypto,
    purpose: Purpose,
    chat: Uuid,
    me: &Identity,
    data: &Bytes,
    key: &Bytes,
) -> Result<Vec<u8>, Error> {
    let not_for_me = |_| Error::Forged("an envelope that does not open");
    let (kem, sealed) = key.as_ref().split_at_checked(KEM_BYTES).ok_or(Error::Forged("a short key"))?;
    let sealed = HpkeCiphertext { kem_output: KemOutput::from(kem).into(), ciphertext: sealed.to_vec().into() };
    let key = crypto
        .hpke_open(SUITE.hpke_config(), &sealed, &me.sealing.private, purpose.text(), chat.as_bytes())
        .map_err(not_for_me)?;
    let key = Zeroizing::new(<[u8; 32]>::try_from(key).map_err(|_| Error::Forged("a key of the wrong size"))?);
    let place = [purpose.text(), chat.as_bytes()].concat();
    Locker::new(&key).open(&place, data.as_ref()).map_err(|_| Error::Forged("an envelope that does not open"))
}

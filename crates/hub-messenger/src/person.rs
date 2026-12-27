//! Sealing something for one person outside of any chat, with the same keys as in chats. So whoever has compared their
//! safety number with somebody knows that nobody else can open this either.

use hub_crypto::account::AccountKey;
use hub_protocol::{Bytes, chats::PublicIdentity};
use openmls_libcrux_crypto::CryptoProvider;
use openmls_traits::{
    crypto::OpenMlsCrypto,
    types::{HpkeCiphertext, KemOutput},
};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{
    Error,
    envelope::KEM_BYTES,
    group::SUITE,
    identity::{Address, Identity},
};

/// Something sealed for one `purpose` or about one thing does not open for another.
pub fn seal_for(them: &PublicIdentity, purpose: &str, about: Uuid, data: &[u8]) -> Result<Bytes, Error> {
    let crypto = CryptoProvider::new().map_err(|_| Error::Keys)?;
    let sealed = crypto
        .hpke_seal(SUITE.hpke_config(), them.sealing.as_ref(), purpose.as_bytes(), about.as_bytes(), data)
        .map_err(|_| Error::Keys)?;
    Ok([sealed.kem_output.as_slice(), sealed.ciphertext.as_slice()].concat().into())
}

/// Opens what was sealed for `me`.
pub fn open_as(
    me: Address,
    account_key: &AccountKey,
    purpose: &str,
    about: Uuid,
    sealed: &Bytes,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let crypto = CryptoProvider::new().map_err(|_| Error::Keys)?;
    let me = Identity::new(&crypto, me, account_key)?;
    let (kem, sealed) = sealed.as_ref().split_at_checked(KEM_BYTES).ok_or(Error::Forged("a short envelope"))?;
    let sealed = HpkeCiphertext { kem_output: KemOutput::from(kem).into(), ciphertext: sealed.to_vec().into() };
    crypto
        .hpke_open(SUITE.hpke_config(), &sealed, &me.sealing.private, purpose.as_bytes(), about.as_bytes())
        .map(Zeroizing::new)
        .map_err(|_| Error::Forged("an envelope that does not open"))
}

#[cfg(test)]
mod tests {
    use hub_protocol::HubKey;

    use super::*;

    #[test]
    fn only_the_person_opens_it_and_only_for_what_it_is() {
        let crypto = CryptoProvider::new().unwrap();
        let address = |number| Address { home: HubKey([1; 32]), account: Uuid::from_u128(number) };
        let (anna, emil) = (AccountKey::generate(), AccountKey::generate());
        let public = Identity::new(&crypto, address(1), &anna).unwrap().public();
        let about = Uuid::from_u128(7);
        let sealed = seal_for(&public, "test", about, b"for Anna").unwrap();
        assert_eq!(*open_as(address(1), &anna, "test", about, &sealed).unwrap(), b"for Anna");
        assert!(open_as(address(1), &emil, "test", about, &sealed).is_err());
        assert!(open_as(address(1), &anna, "other", about, &sealed).is_err());
        assert!(open_as(address(1), &anna, "test", Uuid::from_u128(8), &sealed).is_err());
        assert!(open_as(address(1), &anna, "test", about, &Bytes(vec![1; 40])).is_err());
    }
}

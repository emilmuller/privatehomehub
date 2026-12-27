//! X25519 and ML-KEM-768 at once, as TLS 1.3 wants it (X25519MLKEM768): first the part of ML-KEM, then that of X25519.

use libcrux_ml_kem::mlkem768::{self as ml_kem, MlKem768Ciphertext, MlKem768PrivateKey, MlKem768PublicKey};
use rustls::{
    Error, NamedGroup, PeerMisbehaved,
    crypto::{ActiveKeyExchange, CompletedKeyExchange, SharedSecret, SupportedKxGroup, ring::kx_group::X25519},
    ffdhe_groups::FfdheGroup,
};
use zeroize::Zeroizing;

use super::random;

const PUBLIC: usize = 1184;
const WRAPPED: usize = 1088;

#[derive(Debug)]
pub struct X25519MlKem768;

struct Active {
    curve: Box<dyn ActiveKeyExchange>,
    lattice: MlKem768PrivateKey,
    public: Vec<u8>,
}

const BAD: Error = Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare);

fn together(lattice: &[u8], curve: &SharedSecret) -> SharedSecret {
    SharedSecret::from([lattice, curve.secret_bytes()].concat())
}

impl SupportedKxGroup for X25519MlKem768 {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let curve = X25519.start()?;
        let mut seed = Zeroizing::new([0; 64]);
        random(seed.as_mut());
        let (lattice, public) = ml_kem::generate_key_pair(*seed).into_parts();
        let public = [public.as_slice(), curve.pub_key()].concat();
        Ok(Box::new(Active { curve, lattice, public }))
    }

    fn start_and_complete(&self, theirs: &[u8]) -> Result<CompletedKeyExchange, Error> {
        let (lattice, curve) = theirs.split_first_chunk::<PUBLIC>().ok_or(BAD)?;
        let lattice = MlKem768PublicKey::from(lattice);
        if !ml_kem::validate_public_key(&lattice) {
            return Err(BAD);
        }
        let curve = X25519.start_and_complete(curve)?;
        let mut chance = Zeroizing::new([0; 32]);
        random(chance.as_mut());
        let (wrapped, secret) = ml_kem::encapsulate(&lattice, *chance);
        Ok(CompletedKeyExchange {
            group: self.name(),
            pub_key: [wrapped.as_slice(), curve.pub_key.as_slice()].concat(),
            secret: together(&secret, &curve.secret),
        })
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }
}

impl ActiveKeyExchange for Active {
    fn complete(self: Box<Self>, theirs: &[u8]) -> Result<SharedSecret, Error> {
        let (wrapped, curve) = theirs.split_first_chunk::<WRAPPED>().ok_or(BAD)?;
        let secret = ml_kem::decapsulate(&self.lattice, &MlKem768Ciphertext::from(wrapped));
        Ok(together(&secret, &self.curve.complete(curve)?))
    }

    /// The other side may only know the older half. Then that is all there is.
    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        Some((NamedGroup::X25519, self.curve.pub_key()))
    }

    fn complete_hybrid_component(self: Box<Self>, theirs: &[u8]) -> Result<SharedSecret, Error> {
        self.curve.complete(theirs)
    }

    fn pub_key(&self) -> &[u8] {
        &self.public
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }
}

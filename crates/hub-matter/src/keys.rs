//! The keys that make a home. A device belongs to it because the home has signed its certificate, and obeys whoever has
//! one that is signed by the same home, under the number that it was told.
//!
//! So the keys of another program are enough to take over all devices of it. None of them has to be reset or added again.

use std::num::NonZeroU8;

use base64::{Engine, engine::general_purpose::STANDARD};
use rs_matter::{
    Matter,
    cert::{
        CertRef, MAX_CERT_TLV_AND_ASN1_LEN,
        r#gen::{CertGenerator, CertType, IssuerDN, SubjectDN, VALID_FOREVER, encode_serial_asn1},
    },
    crypto::{
        CanonAeadKeyRef, CanonPkcPublicKey, CanonPkcSecretKey, CanonPkcSecretKeyRef, Crypto, PublicKey, SecretKey,
        SigningSecretKey,
    },
    onboard::cac::RcacGenerator,
    tlv::TLVElement,
};
use serde_json::Value as Json;
use zeroize::Zeroizing;

use crate::Random;

/// What the hub calls itself to devices, until it has a number of its own from the makers of Matter. This one is for
/// trying things out, and devices don't look at it.
pub(crate) const VENDOR: u16 = 0xFFF1;
/// The highest number that a node can have.
const LAST_NODE: u64 = 0xFFFF_FFEF_FFFF_FFFF;

/// Why the keys can't be used.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KeysError {
    #[error("This isn't the file with the Matter keys of Home Assistant")]
    NotTheFile,
    #[error("The file has no {0}")]
    Missing(&'static str),
    #[error("The {0} can't be read")]
    Broken(&'static str),
    #[error("The certificate and its key don't belong together")]
    DontMatch,
    #[error("The devices use a group key that isn't in the file")]
    OtherGroupKey,
    #[error("The keys can't be used: {0}")]
    Refused(String),
}

/// All that it takes to be the controller of a home. Whoever has it controls every device there.
#[derive(Clone, PartialEq, Eq)]
pub struct Keys {
    /// The certificate that everything else is signed with, as Matter writes certificates.
    pub(crate) root: Vec<u8>,
    /// The one in between, if there is one.
    pub(crate) intermediate: Vec<u8>,
    /// The key of the intermediate certificate, or of the root if there is none.
    pub(crate) signer: Zeroizing<[u8; 32]>,
    pub(crate) fabric: u64,
    /// The number of this controller. Devices obey this one.
    pub(crate) node: u64,
    /// What all devices of the home know, and which every new one gets.
    pub(crate) group_key: Zeroizing<[u8; 16]>,
}

impl std::fmt::Debug for Keys {
    /// Without any key, so that none ends up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keys").field("fabric", &self.fabric).field("node", &self.node).finish_non_exhaustive()
    }
}

fn refused(error: impl std::fmt::Display) -> KeysError {
    KeysError::Refused(error.to_string())
}

impl Keys {
    /// The keys of a new home.
    pub fn new() -> Result<Self, KeysError> {
        let crypto = crate::crypto();
        let fabric = random_number(u64::MAX);
        let mut buffer = [0; MAX_CERT_TLV_AND_ASN1_LEN];
        let mut generator = RcacGenerator::new(&mut buffer);
        let (signer, root) = generator.generate(&crypto, fabric, VALID_FOREVER).map_err(refused)?;
        let mut group_key = Zeroizing::new([0; 16]);
        hub_primitives::random(&mut *group_key);
        Ok(Self {
            root: root.to_vec(),
            intermediate: Vec::new(),
            signer: Zeroizing::new(*signer.access()),
            fabric,
            node: random_number(LAST_NODE),
            group_key,
        })
    }

    /// The keys of a home that Home Assistant has set up, from the file `chip.json` of its Matter server.
    pub fn from_home_assistant(file: &str) -> Result<Self, KeysError> {
        let file: Json = serde_json::from_str(file).map_err(|_| KeysError::NotTheFile)?;
        let entries = file.get("sdk-config").and_then(Json::as_object).ok_or(KeysError::NotTheFile)?;
        let read = |name: &str, what: &'static str| -> Result<Vec<u8>, KeysError> {
            let text = entries.get(name).and_then(Json::as_str).ok_or(KeysError::Missing(what))?;
            STANDARD.decode(text).map_err(|_| KeysError::Broken(what))
        };
        let root = read("f/1/r", "root certificate")?;
        let intermediate = read("f/1/i", "intermediate certificate").unwrap_or_default();
        let own = read("f/1/n", "certificate of the controller")?;
        let own = CertRef::new(TLVElement::new(&own));
        let broken = |_| KeysError::Broken("certificate of the controller");
        let (fabric, node) = (own.get_fabric_id().map_err(broken)?, own.get_node_id().map_err(broken)?);

        // The public half comes first, then the secret one.
        let name = if intermediate.is_empty() { "ExampleOpCredsCAKey1" } else { "ExampleOpCredsICAKey1" };
        let pair = Zeroizing::new(read(name, "key of the certificate")?);
        let (public, secret) = pair.split_at_checked(65).ok_or(KeysError::Broken("key of the certificate"))?;
        let signer: [u8; 32] = secret.try_into().map_err(|_| KeysError::Broken("key of the certificate"))?;
        let certificate = if intermediate.is_empty() { &root } else { &intermediate };
        if CertRef::new(TLVElement::new(certificate)).pubkey().ok() != Some(public) {
            return Err(KeysError::DontMatch);
        }

        // The file doesn't have the group key itself, only what every device makes of it. Home Assistant uses the one
        // that Matter has for examples.
        let group_key = Zeroizing::new(*b"temporary ipk 01");
        let keys = Self { root, intermediate, signer: Zeroizing::new(signer), fabric, node, group_key };
        let made = keys.made_of_group_key()?;
        let stored = read("f/1/k/0", "group key")?;
        if !stored.windows(made.len()).any(|part| part == *made) {
            return Err(KeysError::OtherGroupKey);
        }
        Ok(keys)
    }

    /// All of it as text. It belongs in a safe.
    pub fn to_text(&self) -> Zeroizing<String> {
        let parts: [&[u8]; 6] = [
            &self.root,
            &self.intermediate,
            &*self.signer,
            &self.fabric.to_be_bytes(),
            &self.node.to_be_bytes(),
            &*self.group_key,
        ];
        let mut text = Zeroizing::new(String::with_capacity(2048));
        for (at, part) in parts.into_iter().enumerate() {
            if at > 0 {
                text.push('.');
            }
            STANDARD.encode_string(part, &mut text);
        }
        text
    }

    /// The other way around.
    pub fn from_text(text: &str) -> Result<Self, KeysError> {
        const WHAT: &str = "text with the keys";
        let parts = text.split('.').map(|part| STANDARD.decode(part).map(Zeroizing::new));
        let parts: Vec<_> = parts.collect::<Result<_, _>>().map_err(|_| KeysError::Broken(WHAT))?;
        let [root, intermediate, signer, fabric, node, group_key] = parts.as_slice() else {
            return Err(KeysError::Broken(WHAT));
        };
        fn exactly<const LENGTH: usize>(part: &[u8]) -> Result<[u8; LENGTH], KeysError> {
            part.try_into().map_err(|_| KeysError::Broken(WHAT))
        }
        Ok(Self {
            root: root.to_vec(),
            intermediate: intermediate.to_vec(),
            signer: Zeroizing::new(exactly(signer)?),
            fabric: u64::from_be_bytes(exactly(fabric)?),
            node: u64::from_be_bytes(exactly(node)?),
            group_key: Zeroizing::new(exactly(group_key)?),
        })
    }

    /// The number that devices know this home by. It is in the names under which they can be found.
    pub fn home(&self) -> Result<u64, KeysError> {
        let matter = crate::matter();
        let index = self.enter(&matter)?;
        Ok(matter.with_state(|state| state.fabrics.get(index).map(|home| home.compressed_fabric_id())).unwrap_or(0))
    }

    /// The number of this controller, which devices obey.
    pub fn node(&self) -> u64 {
        self.node
    }

    fn made_of_group_key(&self) -> Result<Zeroizing<[u8; 16]>, KeysError> {
        let matter = crate::matter();
        let index = self.enter(&matter)?;
        matter.with_state(|state| {
            let home = state.fabrics.get(index).ok_or_else(|| refused("no fabric"))?;
            Ok(Zeroizing::new(*home.ipk().op_key().access()))
        })
    }

    /// Signs a certificate for somebody in this home, as the home itself has the number of the node.
    pub(crate) fn sign(&self, node: u64, public: &CanonPkcPublicKey) -> Result<Vec<u8>, KeysError> {
        let crypto = crate::crypto();
        let is_root = self.intermediate.is_empty();
        let above = CertRef::new(TLVElement::new(if is_root { &self.root } else { &self.intermediate }));
        let signer = crypto.secret_key(CanonPkcSecretKeyRef::new(&self.signer)).map_err(refused)?;
        let mut signer_public = CanonPkcPublicKey::new();
        signer.pub_key().and_then(|key| key.write_canon(&mut signer_public)).map_err(refused)?;
        let mut buffer = [0; MAX_CERT_TLV_AND_ASN1_LEN];
        let length = CertGenerator::new(&mut buffer)
            .generate(
                &crypto,
                CertType::Noc,
                &encode_serial_asn1(node),
                VALID_FOREVER,
                SubjectDN { node_id: Some(node), fabric_id: Some(self.fabric), cat_ids: &[], ca_id: None },
                IssuerDN {
                    ca_id: Some(above.get_ca_id().map_err(refused)?),
                    // Not every program writes it there, and the certificate has to name its issuer exactly.
                    fabric_id: above.get_fabric_id().ok(),
                    is_rcac: is_root,
                },
                public.reference(),
                Some(signer_public.reference()),
                &signer,
            )
            .map_err(refused)?;
        Ok(buffer[..length].to_vec())
    }

    /// Makes this node of Matter the controller of the home. It gets a new certificate each time, which devices accept
    /// because the home has signed it.
    pub(crate) fn enter(&self, matter: &Matter<'_>) -> Result<NonZeroU8, KeysError> {
        self.enter_as(matter, self.node)
    }

    /// The same as another node, such as a device that only exists in memory.
    pub(crate) fn enter_as(&self, matter: &Matter<'_>, node: u64) -> Result<NonZeroU8, KeysError> {
        let crypto = crate::crypto();
        let key = crypto.generate_secret_key().map_err(refused)?;
        let mut secret = CanonPkcSecretKey::new();
        let mut public = CanonPkcPublicKey::new();
        key.write_canon(&mut secret).map_err(refused)?;
        key.pub_key().and_then(|key| key.write_canon(&mut public)).map_err(refused)?;
        let certificate = self.sign(node, &public)?;
        matter.with_state(|state| {
            let home = state.fabrics.add(
                &crypto,
                secret.reference(),
                &self.root,
                &certificate,
                &self.intermediate,
                Some(CanonAeadKeyRef::new(&self.group_key)),
                VENDOR,
                self.node,
            );
            home.map(|home| home.fab_idx()).map_err(refused)
        })
    }
}

/// From 1 to `most`.
fn random_number(most: u64) -> u64 {
    use rand_core::Rng;
    loop {
        let number = Random.next_u64();
        if (1..=most).contains(&number) {
            return number;
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    struct Made {
        certificate: Vec<u8>,
        /// The public half and the secret one, as the file has them.
        pair: Vec<u8>,
        secret: CanonPkcSecretKey,
        public: CanonPkcPublicKey,
    }

    /// A certificate that doesn't say which home it is for, as those of Home Assistant.
    fn certificate(kind: CertType, number: u64, above: Option<(&Made, u64)>) -> Made {
        let crypto = crate::crypto();
        let key = crypto.generate_secret_key().unwrap();
        let (mut secret, mut public) = (CanonPkcSecretKey::new(), CanonPkcPublicKey::new());
        key.write_canon(&mut secret).unwrap();
        key.pub_key().unwrap().write_canon(&mut public).unwrap();
        let signer = crypto.secret_key(above.map_or(&secret, |(above, _)| &above.secret).reference()).unwrap();
        let mut buffer = [0; MAX_CERT_TLV_AND_ASN1_LEN];
        let length = CertGenerator::new(&mut buffer)
            .generate(
                &crypto,
                kind,
                &encode_serial_asn1(number),
                VALID_FOREVER,
                SubjectDN { node_id: None, fabric_id: None, cat_ids: &[], ca_id: Some(number) },
                IssuerDN { ca_id: Some(above.map_or(number, |(_, number)| number)), fabric_id: None, is_rcac: true },
                public.reference(),
                above.map(|(above, _)| above.public.reference()),
                &signer,
            )
            .unwrap();
        let pair = [public.access().as_slice(), secret.access()].concat();
        Made { certificate: buffer[..length].to_vec(), pair, secret, public }
    }

    /// The keys that Home Assistant has, and its file with them.
    fn home_assistant() -> (Keys, Json) {
        let root = certificate(CertType::Rcac, 1, None);
        let between = certificate(CertType::Icac, 2, Some((&root, 1)));
        let keys = Keys {
            root: root.certificate.clone(),
            intermediate: between.certificate.clone(),
            signer: Zeroizing::new(*between.secret.access()),
            fabric: 2,
            node: 112_233,
            group_key: Zeroizing::new(*b"temporary ipk 01"),
        };
        let own = keys.sign(keys.node, &root.public).unwrap();
        let group = [&[0x15, 0x30, 6, 16], keys.made_of_group_key().unwrap().as_slice(), &[0x18]].concat();
        let entries: serde_json::Map<String, Json> = [
            ("f/1/r", &root.certificate),
            ("f/1/i", &between.certificate),
            ("f/1/n", &own),
            ("f/1/k/0", &group),
            ("ExampleOpCredsCAKey1", &root.pair),
            ("ExampleOpCredsICAKey1", &between.pair),
        ]
        .map(|(name, bytes)| (name.to_owned(), Json::String(STANDARD.encode(bytes))))
        .into_iter()
        .collect();
        (keys, json!({ "repl-config": {}, "sdk-config": entries }))
    }

    #[test]
    fn takes_over_the_keys_of_home_assistant() {
        let (keys, file) = home_assistant();
        let read = Keys::from_home_assistant(&file.to_string()).unwrap();
        assert!(read == keys);
        assert_eq!(read.home().unwrap(), keys.home().unwrap());
        assert_eq!(read.node(), 112_233);
    }

    #[test]
    fn come_back_from_the_safe() {
        let (keys, _) = home_assistant();
        let text = keys.to_text();
        assert!(Keys::from_text(&text).unwrap() == keys);
        assert!(Keys::from_text(&text[1..]).is_err());
        assert!(Keys::from_text("").is_err());
    }

    /// The device was added by Home Assistant and has never heard of the hub.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_device_of_home_assistant_obeys() {
        use crate::{Controller, pretend};
        let (theirs, file) = home_assistant();
        let (network, wire) = pretend::Network::new();
        let plug = pretend::Pretend::start(&network, &theirs, 7, pretend::Model::switched("Plug", 0x010A)).unwrap();
        let (say, _heard) = tokio::sync::mpsc::unbounded_channel();
        let ours = Keys::from_home_assistant(&file.to_string()).unwrap();
        let controller = Controller::start(&ours, wire, say).unwrap();
        controller.place(7, Some(plug.place));
        assert_eq!(controller.command((7, 1, 6, 1), crate::Value::NOTHING, false).await, Ok(crate::Value::NOTHING));
    }

    #[test]
    fn says_what_is_wrong_with_the_file() {
        let read = |file: &Json| Keys::from_home_assistant(&file.to_string()).unwrap_err();
        assert_eq!(read(&json!({ "fabric": 1 })), KeysError::NotTheFile);
        let (_, mut file) = home_assistant();
        let (_, others) = home_assistant();
        let good = file.clone();
        file["sdk-config"]["ExampleOpCredsICAKey1"] = others["sdk-config"]["ExampleOpCredsICAKey1"].clone();
        assert_eq!(read(&file), KeysError::DontMatch);
        file = good.clone();
        file["sdk-config"]["f/1/k/0"] = others["sdk-config"]["f/1/k/0"].clone();
        assert_eq!(read(&file), KeysError::OtherGroupKey);
        file = good;
        file["sdk-config"].as_object_mut().unwrap().remove("f/1/r");
        assert_eq!(read(&file), KeysError::Missing("root certificate"));
    }

    #[test]
    fn shows_no_key() {
        let keys = Keys::new().unwrap();
        let shown = format!("{keys:?}");
        assert_eq!(shown, format!("Keys {{ fabric: {}, node: {}, .. }}", keys.fabric, keys.node));
    }
}

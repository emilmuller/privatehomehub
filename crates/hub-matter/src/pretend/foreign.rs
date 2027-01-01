//! The keys of a made-up home that Home Assistant has set up, to try how one moves here.

use base64::{Engine, engine::general_purpose::STANDARD};
use rs_matter::{
    cert::{
        MAX_CERT_TLV_AND_ASN1_LEN,
        r#gen::{CertGenerator, CertType, IssuerDN, SubjectDN, VALID_FOREVER, encode_serial_asn1},
    },
    crypto::{CanonPkcPublicKey, CanonPkcSecretKey, Crypto, PublicKey, SecretKey, SigningSecretKey},
};
use serde_json::{Value as Json, json};
use zeroize::Zeroizing;

use crate::Keys;

struct Made {
    certificate: Vec<u8>,
    /// The public half and the secret one, as the file has them.
    pair: Vec<u8>,
    secret: CanonPkcSecretKey,
    public: CanonPkcPublicKey,
}

/// A certificate that doesn't say which home it is for, as those of Home Assistant.
fn certificate(kind: CertType, number: u64, above: Option<(&Made, u64)>) -> Made {
    const WORKS: &str = "these are always the same";
    let crypto = crate::crypto();
    let key = crypto.generate_secret_key().expect(WORKS);
    let (mut secret, mut public) = (CanonPkcSecretKey::new(), CanonPkcPublicKey::new());
    key.write_canon(&mut secret).expect(WORKS);
    key.pub_key().and_then(|key| key.write_canon(&mut public)).expect(WORKS);
    let signer = crypto.secret_key(above.map_or(&secret, |(above, _)| &above.secret).reference()).expect(WORKS);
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
        .expect(WORKS);
    let pair = [public.access().as_slice(), secret.access()].concat();
    Made { certificate: buffer[..length].to_vec(), pair, secret, public }
}

/// The keys that Home Assistant has, and its file `chip.json` with them.
#[must_use]
pub fn home_assistant() -> (Keys, Json) {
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
    let own = keys.sign(keys.node, &root.public).expect("it was made for this");
    let group = keys.made_of_group_key().expect("it has one");
    let group = [&[0x15, 0x30, 6, 16], group.as_slice(), &[0x18]].concat();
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

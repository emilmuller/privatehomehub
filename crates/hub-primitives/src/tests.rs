//! What a browser makes has to mean the same to a computer, and the other way round.

use std::sync::Arc;

use rustls::{
    ClientConfig, ClientConnection, NamedGroup, ProtocolVersion, ServerConfig, ServerConnection,
    crypto::{CryptoProvider, SupportedKxGroup},
};

use super::{Mismatch, NONCE, browser, native};

#[test]
fn hashes_and_derived_keys_are_the_same() {
    assert_eq!(browser::sha256(b"hello"), native::sha256(b"hello"));
    assert_eq!(browser::sha512(b"hello"), native::sha512(b"hello"));
    for salt in [b"".as_slice(), b"salt"] {
        assert_eq!(browser::derive(salt, b"secret", b"info"), native::derive(salt, b"secret", b"info"));
    }
    assert_ne!(browser::derive(b"", b"secret", b"one"), browser::derive(b"", b"secret", b"other"));
}

#[test]
fn each_opens_what_the_other_has_sealed() {
    let (key, nonce) = ([7; 32], [9; NONCE]);
    let (ours, theirs) = (browser::Siv::new(&key), native::Siv::new(&key));
    for length in [0, 1, 32, 5000] {
        let data = vec![3; length];
        let (mut one, mut other) = (data.clone(), data.clone());
        let tag = ours.seal(nonce, b"here", &mut one);
        assert_eq!(theirs.seal(nonce, b"here", &mut other), tag);
        assert_eq!(one, other);
        one.extend(tag);
        other.extend(tag);
        assert_eq!(theirs.open(nonce, b"here", &mut one).unwrap(), data);
        assert_eq!(ours.open(nonce, b"there", &mut other.clone()), Err(Mismatch));
        assert_eq!(ours.open(nonce, b"here", &mut other).unwrap(), data);
    }
    assert_eq!(ours.open(nonce, b"here", &mut [0; 5]), Err(Mismatch));
}

#[test]
fn signatures_of_one_are_valid_for_the_other() {
    let public = native::ed25519_public(&[5; 32]);
    assert_eq!(browser::ed25519_public(&[5; 32]), public);
    let signature = browser::ed25519_sign(&[5; 32], b"hello");
    assert_eq!(signature, native::ed25519_sign(&[5; 32], b"hello"));
    for verify in [browser::ed25519_verify, native::ed25519_verify] {
        verify(&public, b"hello", &signature).unwrap();
        assert_eq!(verify(&public, b"goodbye", &signature), Err(Mismatch));
    }

    let ours = browser::P256::from_pkcs8(&browser::P256::generate()).unwrap();
    let theirs = native::P256::from_pkcs8(&native::P256::generate()).unwrap();
    native::p256_verify(&ours.public(), b"hello", &ours.sign(b"hello")).unwrap();
    browser::p256_verify(&theirs.public(), b"hello", &theirs.sign(b"hello")).unwrap();
    assert_eq!(browser::p256_verify(&theirs.public(), b"goodbye", &theirs.sign(b"hello")), Err(Mismatch));
    let mut nowhere = ours.public();
    nowhere[64] ^= 1;
    for (point, is_one) in [(ours.public(), true), (nowhere, false), ([0; 65], false), ([4; 65], false)] {
        assert_eq!((browser::is_p256(&point), native::is_p256(&point)), (is_one, is_one));
    }

    let (ours, theirs) = (browser::MlDsa65::from_seed(&[1; 32]), native::MlDsa65::from_seed(&[1; 32]));
    assert_eq!(ours.public(), theirs.public());
    native::ml_dsa_65_verify(&ours.public(), b"hello", &ours.sign(b"hello")).unwrap();
    browser::ml_dsa_65_verify(&ours.public(), b"hello", &theirs.sign(b"hello")).unwrap();
    assert_eq!(browser::ml_dsa_65_verify(&ours.public(), b"goodbye", &theirs.sign(b"hello")), Err(Mismatch));
    assert_eq!(browser::ml_dsa_65_verify(b"short", b"hello", b"short"), Err(Mismatch));
}

#[test]
fn both_agree_on_a_key_that_is_safe_from_quantum_computers() {
    let group = |provider: Arc<CryptoProvider>| -> &'static dyn SupportedKxGroup { provider.kx_groups[0] };
    let (ours, theirs) = (group(browser::tls()), group(native::tls()));
    assert_eq!((ours.name(), theirs.name()), (NamedGroup::X25519MLKEM768, NamedGroup::X25519MLKEM768));
    for (client, server) in [(ours, theirs), (theirs, ours), (ours, ours)] {
        let begun = client.start().unwrap();
        let answer = server.start_and_complete(begun.pub_key()).unwrap();
        let secret = begun.complete(&answer.pub_key).unwrap();
        assert_eq!(secret.secret_bytes(), answer.secret.secret_bytes());
        assert_eq!(secret.secret_bytes().len(), 64);
    }
    assert!(ours.start_and_complete(&[0; 10]).is_err());
    assert!(ours.start_and_complete(&[0xff; 1216]).is_err());
    assert!(ours.start().unwrap().complete(&[0; 10]).is_err());
}

/// A connection as `hub-tls` makes it, only without its rules for who is trusted.
#[test]
fn a_page_connects_to_a_server_with_a_key_of_ml_dsa() {
    let pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).unwrap();
    let certificate = rcgen::CertificateParams::new(vec!["hub.test".into()]).unwrap().self_signed(&pair).unwrap();
    let server = ServerConfig::builder_with_provider(native::tls())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.der().clone()], pair.into())
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(certificate.der().clone()).unwrap();
    let client = ClientConfig::builder_with_provider(browser::tls())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut client = ClientConnection::new(Arc::new(client), "hub.test".try_into().unwrap()).unwrap();
    let mut server = ServerConnection::new(Arc::new(server)).unwrap();
    while client.is_handshaking() || server.is_handshaking() {
        let mut wire = vec![];
        client.write_tls(&mut wire).unwrap();
        server.read_tls(&mut wire.as_slice()).unwrap();
        server.process_new_packets().unwrap();
        let mut wire = vec![];
        while server.wants_write() {
            server.write_tls(&mut wire).unwrap();
        }
        let mut wire = wire.as_slice();
        while !wire.is_empty() {
            client.read_tls(&mut wire).unwrap();
            client.process_new_packets().unwrap();
        }
    }
    assert_eq!(client.protocol_version(), Some(ProtocolVersion::TLSv1_3));
    assert_eq!(client.negotiated_key_exchange_group().unwrap().name(), NamedGroup::X25519MLKEM768);
    let suite = client.negotiated_cipher_suite().unwrap().suite();
    assert_eq!(suite, rustls::CipherSuite::TLS13_CHACHA20_POLY1305_SHA256);
}

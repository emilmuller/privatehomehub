//! A TV with Google TV. Its Google Cast is a device of its own, see [`cast`](super::cast).

use std::collections::BTreeSet;

use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, Error, SignatureScheme,
    client::danger::HandshakeSignatureValid,
    crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, UnixTime},
    server::danger::{ClientCertVerified, ClientCertVerifier},
};
use tokio::io::BufReader;
use tokio_rustls::server::TlsStream;

use super::*;
use crate::{
    android::{field, meet, next, press, secret},
    packets::{Fields, Packet},
};

const NETFLIX: &str = "com.netflix.ninja";
const LAUNCHER: &str = "com.google.android.apps.tv.launcherx";
/// The four last digits of every code that it shows.
const CODE: &str = "1FA0";

/// Who may use its remote control, by their certificates.
type Known = Arc<Mutex<BTreeSet<Vec<u8>>>>;

pub async fn android(name: &str) -> io::Result<Pretended> {
    let (remote, meets) = two_ports().await?;
    let address = remote.local_addr()?;
    let (now, known) = (watch::Sender::new(Now::default()), Known::default());
    let key = rcgen::KeyPair::generate_rsa_for(&rcgen::PKCS_RSA_SHA256, rcgen::RsaKeySize::_2048);
    let key = key.map_err(io::Error::other)?;
    let own = rcgen::CertificateParams::default().self_signed(&key).map_err(io::Error::other)?.der().clone();
    let sealed = |known: Option<Known>| {
        let key = PrivatePkcs8KeyDer::from(key.serialized_der().to_vec());
        let provider = Arc::new(aws_lc_rs::default_provider());
        let config = ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .expect("the provider knows all versions")
            .with_client_cert_verifier(Arc::new(OnlyKnown { known, provider }))
            .with_single_cert(vec![own.clone()], key.into())
            .expect("the key belongs to the certificate");
        TlsAcceptor::from(Arc::new(config))
    };
    let (to_remote, to_meet) = (sealed(Some(known.clone())), sealed(None));
    let (here, there, its_own) = (now.clone(), now.clone(), own.to_vec());
    Ok(Pretended {
        found: Found {
            id: "android/2c64".into(),
            way: Way::Android,
            name: name.into(),
            maker: "Sony".into(),
            model: "BRAVIA 4K".into(),
            is_tv: true,
            address,
            description: None,
            adapters: vec!["64:1c:ae:00:00:04".into()],
            also: Vec::new(),
            cast: None,
        },
        _serves: vec![
            lasting(listen(remote, to_remote, move |line| {
                let now = here.clone();
                async move {
                    let _ = hear(line, now).await;
                }
            })),
            lasting(listen(meets, to_meet, move |line| {
                let (now, known, own) = (there.clone(), known.clone(), its_own.clone());
                async move {
                    let _ = get_to_know(line, &now, &known, &own).await;
                    now.send_modify(|now| now.code = None);
                }
            })),
        ],
        now,
    })
}

async fn listen<D: Future<Output = ()> + Send + 'static>(
    listener: TcpListener,
    tls: TlsAcceptor,
    hear: impl Fn(TlsStream<TcpStream>) -> D + Send + 'static,
) {
    let mut lines = JoinSet::new();
    while let Ok((stream, _)) = listener.accept().await {
        if let Ok(line) = tls.accept(stream).await {
            lines.spawn(hear(line));
        }
    }
}

/// Everybody has to show a certificate. Without a list, nobody is known yet.
#[derive(Debug)]
struct OnlyKnown {
    known: Option<Known>,
    provider: Arc<CryptoProvider>,
}

impl ClientCertVerifier for OnlyKnown {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        match &self.known {
            Some(known) if !known.lock().contains(&**certificate) => Err(CertificateError::UnknownIssuer.into()),
            _ => Ok(ClientCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, certificate, signed, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, certificate, signed, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// Shows a code, and knows whoever works out the same as itself with it.
async fn get_to_know(
    mut line: TlsStream<TcpStream>,
    now: &watch::Sender<Now>,
    known: &Known,
    own: &[u8],
) -> Option<()> {
    let theirs = line.get_ref().1.peer_certificates()?.first()?.to_vec();
    let fits = (0..=255).map(|first| format!("{first:02X}{CODE}")).find(|code| secret(&theirs, own, code).is_ok())?;
    let steps = [
        (meet::REQUEST, meet::REQUEST_HEARD),
        (meet::OPTIONS, meet::OPTIONS),
        (meet::CONFIGURATION, meet::CONFIGURATION_HEARD),
    ];
    let says = |status: u64| Packet::default().number(meet::VERSION, 2).number(meet::STATUS, status);
    for (wanted, answer) in steps {
        let heard = next(&mut line).await.ok()?;
        Fields::read(&heard)?.inside(wanted)?;
        line.write_all(&says(meet::FINE).packet(answer, &Packet::default()).with_length()).await.ok()?;
    }
    tracing::info!(code = fits, "A made-up TV shows this on its screen");
    now.send_modify(|now| now.code = Some(fits.clone()));
    let heard = next(&mut line).await.ok()?;
    let is_right = Fields::read(&heard)?.inside(meet::SECRET)?.bytes(1)? == secret(&theirs, own, &fits).ok()?;
    if is_right {
        known.lock().insert(theirs);
    }
    let answer = if is_right { says(meet::FINE).packet(meet::SECRET_HEARD, &Packet::default()) } else { says(402) };
    line.write_all(&answer.with_length()).await.ok()
}

async fn hear(line: TlsStream<TcpStream>, now: watch::Sender<Now>) -> Option<()> {
    let (from, mut to) = tokio::io::split(line);
    let (mut from, mut changes) = (BufReader::new(from), now.subscribe());
    let (heard, mut hears) = tokio::sync::mpsc::channel(16);
    let _reads = lasting(async move {
        while let Ok(message) = next(&mut from).await {
            if heard.send(message).await.is_err() {
                return;
            }
        }
    });
    let device = Packet::default().bytes(1, "BRAVIA 4K").bytes(2, "Sony").bytes(6, "6.1");
    let about = Packet::default().number(1, 0x26F).packet(2, &device);
    to.write_all(&Packet::default().packet(field::ABOUT, &about).with_length()).await.ok()?;
    let mut is_ready = false;
    loop {
        tokio::select! {
            message = hears.recv() => {
                let message = message?;
                let says = Fields::read(&message)?;
                if says.has(field::ABOUT) {
                    let active = Packet::default().packet(field::ACTIVE, &Packet::default()).with_length();
                    to.write_all(&active).await.ok()?;
                }
                if says.has(field::ACTIVE) {
                    is_ready = true;
                    changes.mark_changed();
                }
                does(&says, &now)?;
            }
            Ok(()) = changes.changed(), if is_ready => {
                let is = changes.borrow_and_update().clone();
                for message in says(&is) {
                    to.write_all(&message.with_length()).await.ok()?;
                }
            }
        }
    }
}

fn says(now: &Now) -> Vec<Packet> {
    let volume = Packet::default().number(6, 50).number(7, now.volume.into()).number(8, now.is_muted.into());
    let app = now.app.as_deref().map_or(LAUNCHER, |_| NETFLIX);
    let app = Packet::default().packet(1, &Packet::default().number(1, 7).bytes(12, app));
    let mut all = vec![
        Packet::default().packet(field::IS_ON, &Packet::default().number(1, now.is_on.into())),
        Packet::default().packet(field::VOLUME, &volume),
        Packet::default().packet(field::APP, &app),
        Packet::default().packet(field::PING, &Packet::default().number(1, 3)),
    ];
    if now.wants_text {
        let status = Packet::default().packet(2, &Packet::default().number(1, 9));
        all.push(Packet::default().packet(field::KEYBOARD, &status));
    }
    all
}

/// Nobody presses anything that it doesn't know.
fn does(says: &Fields<'_>, now: &watch::Sender<Now>) -> Option<()> {
    if let Some(link) = says.inside(field::OPEN) {
        assert_eq!(link.text(1), format!("market://launch?id={NETFLIX}"));
        now.send_modify(|now| now.app = Some("Netflix".into()));
    }
    if let Some(edit) = says.inside(field::EDIT) {
        // Otherwise it would end up in another field.
        assert_eq!((edit.number(1), edit.number(2)), (7, 9));
        now.send_modify(|now| now.typed = edit.inside(3).and_then(|edit| edit.inside(2)).map(|field| field.text(3)));
    }
    let Some(key) = says.inside(field::KEY) else { return Some(()) };
    let how = key.number(2);
    now.send_modify(|now| {
        let name = match how {
            press::SHORT => key.number(1).to_string(),
            press::BEGINS => format!("{} begins", key.number(1)),
            _ => format!("{} ends", key.number(1)),
        };
        now.pressed.push(name);
        match key.number(1) {
            26 => now.is_on = !now.is_on,
            3 => (now.app, now.wants_text) = (None, false),
            23 if now.app.is_some() => now.wants_text = !now.wants_text,
            24 => now.volume = (now.volume + 1).min(50),
            25 => now.volume = now.volume.saturating_sub(1),
            164 => now.is_muted = !now.is_muted,
            _ => {}
        }
    });
    Some(())
}

//! What the relay has to know again after it was started anew.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, ensure};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use instant_acme::AccountCredentials;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

const FILE: &str = "relay.json";

/// Somebody could find out a shorter secret by trying.
const SHORTEST: usize = 16;

/// The folder with what is in it. Only the relay may read that, because of the key of the certificate.
pub struct Kept {
    folder: PathBuf,
    host: String,
    what: What,
}

#[derive(Serialize, Deserialize)]
struct What {
    /// What the address ends in. It stays the same, or no hub finds the relay any more.
    secret: String,
    /// Who the relay is to Let's Encrypt.
    account: Option<AccountCredentials>,
    certificate: Option<Certificate>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Certificate {
    pub host: String,
    pub made: Timestamp,
    /// Both as PEM.
    pub chain: String,
    pub key: String,
}

impl What {
    /// None if there is nothing yet.
    fn read(file: &Path) -> anyhow::Result<Option<Self>> {
        match std::fs::read(file) {
            Ok(text) => {
                serde_json::from_slice(&text).with_context(|| format!("{} is damaged", file.display())).map(Some)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("Couldn't read {}", file.display())),
        }
    }
}

/// Nobody can guess it.
pub fn new_secret() -> String {
    let mut secret = [0; 16];
    hub_primitives::random(&mut secret);
    BASE64_URL_SAFE_NO_PAD.encode(secret)
}

/// The address of a relay that keeps its things in this folder, as soon as it has a certificate.
pub fn known_address(folder: &Path) -> anyhow::Result<Option<String>> {
    let known = What::read(&folder.join(FILE))?;
    Ok(known.and_then(|what| Some(address(&what.certificate?.host, &what.secret))))
}

pub(crate) fn address(host: &str, secret: &str) -> String {
    format!("https://{host}/{secret}/")
}

impl Kept {
    /// `secret` is what the address ends in from now on. Without it, that stays the way it is.
    pub fn open(folder: &Path, host: &str, secret: Option<String>) -> anyhow::Result<Self> {
        let is_name = |byte: u8| byte.is_ascii_alphanumeric() || b".-".contains(&byte);
        let is_address = host.parse::<std::net::Ipv4Addr>().is_ok() || host.contains('.') && host.bytes().all(is_name);
        ensure!(
            is_address,
            "“{host}” isn't a public IP address or a domain name, such as 203.0.113.5 or relay.example.com"
        );
        std::fs::create_dir_all(folder).with_context(|| format!("Couldn't create {}", folder.display()))?;
        let file = folder.join(FILE);
        let known = What::read(&file)?;
        let mut what = known.unwrap_or_else(|| What { secret: new_secret(), account: None, certificate: None });
        if let Some(secret) = secret {
            what.secret = secret;
        }
        let is_secret = what.secret.len() >= SHORTEST
            && what.secret.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte));
        ensure!(
            is_secret,
            "The secret must have at least {SHORTEST} letters, digits, dashes or underscores, and nothing else"
        );
        let kept = Self { folder: folder.to_owned(), host: host.to_ascii_lowercase(), what };
        kept.save()?;
        Ok(kept)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn secret(&self) -> &str {
        &self.what.secret
    }

    pub fn account(&self) -> Option<&AccountCredentials> {
        self.what.account.as_ref()
    }

    pub fn set_account(&mut self, account: AccountCredentials) -> anyhow::Result<()> {
        self.what.account = Some(account);
        self.save()
    }

    /// The one for the host that it has now.
    pub fn certificate(&self) -> Option<&Certificate> {
        self.what.certificate.as_ref().filter(|certificate| certificate.host == self.host)
    }

    pub fn set_certificate(&mut self, certificate: Certificate) -> anyhow::Result<()> {
        self.what.certificate = Some(certificate);
        self.save()
    }

    /// All of it or nothing, also if the power goes. New files of this kind can only be read by whoever made them.
    fn save(&self) -> anyhow::Result<()> {
        let save = || {
            let mut file = tempfile::NamedTempFile::new_in(&self.folder)?;
            file.write_all(&serde_json::to_vec_pretty(&self.what)?)?;
            file.as_file().sync_all()?;
            file.persist(self.folder.join(FILE))?;
            anyhow::Ok(())
        };
        save().with_context(|| format!("Couldn't write into {}", self.folder.display()))
    }
}

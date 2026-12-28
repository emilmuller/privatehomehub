//! What the hub has to know again after it was started anew.

use std::{io::Write, net::IpAddr, path::PathBuf};

use anyhow::Context;
use hub_certificates::{AccountCredentials, Certificate};
use rustls::sign::CertifiedKey;
use serde::{Deserialize, Serialize};

use crate::own::Own;

/// A file with what is in it. Only the hub may read that, because of the keys.
pub struct Kept {
    file: PathBuf,
    what: What,
}

#[derive(Default, Serialize, Deserialize)]
struct What {
    /// Who the hub is to Let's Encrypt, which knows nothing else about it.
    #[serde(default)]
    account: Option<AccountCredentials>,
    /// The one for its address on the internet.
    #[serde(default)]
    certificate: Option<Certificate>,
    #[serde(default)]
    own: Option<Own>,
}

impl Kept {
    /// Nothing in it is worth more than a new one, so a damaged file is like none.
    pub fn open(file: PathBuf) -> Self {
        let what = std::fs::read(&file).ok().and_then(|text| {
            let what = serde_json::from_slice(&text);
            what.inspect_err(|error| tracing::warn!(%error, "the certificates are damaged and made anew")).ok()
        });
        Self { file, what: what.unwrap_or_default() }
    }

    pub fn account(&self) -> anyhow::Result<Option<AccountCredentials>> {
        // There can't be two of them otherwise.
        let copy = self.what.account.as_ref().map(serde_json::to_value).transpose()?;
        Ok(copy.map(serde_json::from_value).transpose()?)
    }

    pub fn set_account(&mut self, account: AccountCredentials) -> anyhow::Result<()> {
        self.what.account = Some(account);
        self.save()
    }

    /// The one for this address on the internet, if it is still good.
    pub fn certificate(&self, host: &str) -> Option<&Certificate> {
        self.what.certificate.as_ref().filter(|certificate| certificate.host == host && certificate.is_good())
    }

    pub fn set_certificate(&mut self, certificate: Certificate) -> anyhow::Result<()> {
        self.what.certificate = Some(certificate);
        self.save()
    }

    /// What somebody installs on a device so that browsers there trust the hub at home, as PEM.
    pub fn authority(&mut self, names: &[String]) -> anyhow::Result<String> {
        if self.what.own.as_ref().is_none_or(|own| !own.knows(names)) {
            self.what.own = Some(Own::new(names)?);
            self.save()?;
        }
        Ok(self.what.own.as_ref().map(|own| own.authority().to_owned()).unwrap_or_default())
    }

    pub(crate) fn is_for(&self, here: IpAddr) -> bool {
        self.what.own.as_ref().is_some_and(|own| own.is_for(here))
    }

    /// The certificate for the network at home, where the hub is at this address.
    pub(crate) fn for_home(&mut self, here: IpAddr, names: &[String]) -> anyhow::Result<CertifiedKey> {
        self.authority(names)?;
        let own = self.what.own.as_mut().context("there is no authority")?;
        if !own.is_for(here) {
            own.make(here)?;
            self.save()?;
        }
        self.what.own.as_ref().context("there is no authority")?.read()
    }

    /// All of it or nothing, also if the power goes. New files of this kind can only be read by whoever made them.
    fn save(&self) -> anyhow::Result<()> {
        let folder = self.file.parent().context("the file has no folder")?;
        let save = || {
            let mut file = tempfile::NamedTempFile::new_in(folder)?;
            file.write_all(&serde_json::to_vec_pretty(&self.what)?)?;
            file.as_file().sync_all()?;
            file.persist(&self.file)?;
            anyhow::Ok(())
        };
        save().with_context(|| format!("Couldn't write into {}", folder.display()))
    }
}

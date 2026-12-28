//! The certificate for the network at home. Nobody on the internet makes one for `192.168.1.7`, so the hub makes it.
//!
//! Browsers warn the first time, unless somebody installs the hub's own authority on the device. That one is only good for
//! addresses at home: with [`NameConstraints`], nobody could use it to pretend to be a website, not even the hub.

use std::net::{IpAddr, Ipv4Addr};

use anyhow::Context;
use hub_certificates::Certificate;
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType, ExtendedKeyUsagePurpose,
    GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints, date_time_ymd,
};
use rustls::sign::CertifiedKey;
use serde::{Deserialize, Serialize};

const NAME: &str = "Private Home Hub at home";
/// Phones accept nothing that is good for longer than 825 days.
const GOOD_FOR: SignedDuration = SignedDuration::from_hours(24 * 820);
const RENEWED_AFTER: SignedDuration = SignedDuration::from_hours(24 * 700);
const AUTHORITY_GOOD_FOR: SignedDuration = SignedDuration::from_hours(24 * 365 * 20);
/// Whoever moves the hub to another network may still go back.
const MOST_ADDRESSES: usize = 12;

#[derive(Serialize, Deserialize)]
pub struct Own {
    /// Both as PEM. Nobody else gets the key.
    authority: String,
    key: String,
    /// What the certificate is for. Browsers remember that somebody trusts it, so it stays the same one while it can.
    #[serde(default)]
    made: Option<Certificate>,
    #[serde(default)]
    addresses: Vec<IpAddr>,
    names: Vec<String>,
}

impl Own {
    pub fn new(names: &[String]) -> anyhow::Result<Self> {
        let key = KeyPair::generate()?;
        let authority = authority(names)?.self_signed(&key)?.pem();
        Ok(Self { authority, key: key.serialize_pem(), made: None, addresses: vec![], names: names.to_vec() })
    }

    /// Whoever installs it on a device sees no warning there anymore.
    pub fn authority(&self) -> &str {
        &self.authority
    }

    /// Its authority is only good for those names that the hub had when it was made.
    pub fn knows(&self, names: &[String]) -> bool {
        self.names == names
    }

    pub fn is_for(&self, here: IpAddr) -> bool {
        let is_new = |made: &Certificate| made.made.duration_until(Timestamp::now()) < RENEWED_AFTER;
        self.addresses.contains(&here) && self.made.as_ref().is_some_and(is_new)
    }

    pub fn read(&self) -> anyhow::Result<CertifiedKey> {
        self.made.as_ref().context("there is no certificate yet")?.read()
    }

    pub fn make(&mut self, here: IpAddr) -> anyhow::Result<()> {
        self.addresses.retain(|known| *known != here);
        self.addresses.insert(0, here);
        self.addresses.truncate(MOST_ADDRESSES);
        let all = self.addresses.iter().map(ToString::to_string).chain(self.names.iter().cloned());
        let mut params = CertificateParams::new(all.collect::<Vec<_>>())?;
        params.distinguished_name = called(NAME);
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.use_authority_key_identifier_extension = true;
        last(&mut params, GOOD_FOR);
        let issuer = Issuer::new(authority(&self.names)?, KeyPair::from_pem(&self.key)?);
        let key = KeyPair::generate()?;
        let made = params.signed_by(&key, &issuer)?;
        let host = here.to_string();
        self.made = Some(Certificate { host, made: Timestamp::now(), chain: made.pem(), key: key.serialize_pem() });
        Ok(())
    }
}

fn authority(names: &[String]) -> anyhow::Result<CertificateParams> {
    let mut params = CertificateParams::new(vec![])?;
    params.distinguished_name = called(NAME);
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    // The same ones as in `is_at_home`.
    let networks = [
        ([10, 0, 0, 0], 8),
        ([172, 16, 0, 0], 12),
        ([192, 168, 0, 0], 16),
        ([169, 254, 0, 0], 16),
        ([100, 64, 0, 0], 10),
        ([127, 0, 0, 0], 8),
    ];
    let networks = networks.map(|(ip, length)| CidrSubnet::from_addr_prefix(Ipv4Addr::from(ip).into(), length));
    let networks = networks.into_iter().map(GeneralSubtree::IpAddress);
    let names = names.iter().cloned().map(GeneralSubtree::DnsName);
    params.name_constraints =
        Some(NameConstraints { permitted_subtrees: networks.chain(names).collect(), excluded_subtrees: vec![] });
    last(&mut params, AUTHORITY_GOOD_FOR);
    Ok(params)
}

fn called(name: &str) -> DistinguishedName {
    let mut all = DistinguishedName::new();
    all.push(DnType::CommonName, name);
    all
}

/// From yesterday on, because the clocks of devices are not all the same.
fn last(params: &mut CertificateParams, for_as_long_as: SignedDuration) {
    let now = Timestamp::now();
    let day = |at: Timestamp| {
        let day = TimeZone::UTC.to_datetime(at).date();
        date_time_ymd(day.year().into(), day.month() as u8, day.day() as u8)
    };
    params.not_before = day(now - SignedDuration::from_hours(24));
    params.not_after = day(now + for_as_long_as);
}

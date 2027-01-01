//! Finds newer software for the devices at home.
//!
//! Whoever makes Matter devices writes each version of their software into a public register, the Distributed Compliance
//! Ledger, with where the file is. Asking there says which products somebody has, and nothing else about the home. The file
//! comes from the maker. A device checks by itself that the maker has signed it, so nobody on the way can change it.

use std::time::Duration;

use base64::{Engine, prelude::BASE64_STANDARD};
use futures::StreamExt;
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use sha2::{Digest, Sha256};

/// Where everybody can read the register.
pub const REGISTER: &str = "https://on.dcl.csa-iot.org";

/// Far more than any device at home has room for.
const LARGEST: u64 = 64 << 20;
/// A maker can take back a version. Before this many of them, one is still good.
const LOOKS_AT: usize = 6;

#[derive(Debug, thiserror::Error)]
pub enum FirmwareError {
    #[error("The register of Matter products can't be reached")]
    Register(#[source] reqwest::Error),
    #[error("The update can't be downloaded from the manufacturer")]
    Maker(#[source] reqwest::Error),
    #[error("The update from the manufacturer is damaged")]
    Damaged,
}

/// A version of the software of a product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// A higher one is newer.
    pub number: u32,
    /// What the maker calls it, such as `3.2.1`.
    pub name: String,
    /// In bytes.
    pub size: Option<u64>,
    /// Where the maker says what is new.
    pub notes: Option<Url>,
    file: Url,
    checksum: Option<Vec<u8>>,
}

impl Version {
    /// Who has the file, such as `updates.example.com`.
    pub fn host(&self) -> &str {
        self.file.host_str().unwrap_or("The manufacturer")
    }
}

/// The register of all Matter products.
#[derive(Debug, Clone)]
pub struct Register {
    web: Client,
    address: Url,
}

impl Register {
    /// `address` is [`REGISTER`], except in tests.
    pub fn new(address: Url) -> reqwest::Result<Self> {
        let web = Client::builder()
            // Says nothing about the home that asks.
            .user_agent("PrivateHomeHub")
            .https_only(address.scheme() == "https")
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self { web, address })
    }

    /// The newest software that a device of this maker and product can get, if it has the version `now`.
    pub async fn newest(&self, (maker, product): (u16, u16), now: u32) -> Result<Option<Version>, FirmwareError> {
        let place = format!("dcl/model/versions/{maker}/{product}");
        let Some(All { all }) = self.look_up::<All>(&place).await? else { return Ok(None) };
        let mut newer: Vec<u32> = all.versions.into_iter().filter(|version| *version > now).collect();
        newer.sort_unstable_by(|one, other| other.cmp(one));
        for number in newer.into_iter().take(LOOKS_AT) {
            let Some(One { one }) = self.look_up::<One>(&format!("{place}/{number}")).await? else { continue };
            if one.is_valid && (one.first..=one.last.unwrap_or(u32::MAX)).contains(&now) {
                // Some are only written down, and come some other way.
                if let Some(version) = one.version() {
                    return Ok(Some(version));
                }
            }
        }
        Ok(None)
    }

    /// None if it isn't there, such as a product that its maker hasn't written down.
    async fn look_up<T: DeserializeOwned>(&self, place: &str) -> Result<Option<T>, FirmwareError> {
        let mut address = self.address.clone();
        address.set_path(place);
        let answer = self.web.get(address).send().await.map_err(FirmwareError::Register)?;
        if answer.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let answer = answer.error_for_status().map_err(FirmwareError::Register)?;
        answer.json().await.map(Some).map_err(FirmwareError::Register)
    }

    /// Gets the file from the maker, and checks that it's the right one.
    pub async fn fetch(&self, version: &Version) -> Result<Vec<u8>, FirmwareError> {
        let answer = self.web.get(version.file.clone()).send().await.and_then(|answer| answer.error_for_status());
        let mut pieces = answer.map_err(FirmwareError::Maker)?.bytes_stream();
        let mut file = Vec::new();
        while let Some(piece) = pieces.next().await {
            file.extend_from_slice(&piece.map_err(FirmwareError::Maker)?);
            if file.len() as u64 > version.size.unwrap_or(LARGEST).min(LARGEST) {
                return Err(FirmwareError::Damaged);
            }
        }
        let is_all = version.size.is_none_or(|size| size == file.len() as u64);
        let is_same = version.checksum.as_ref().is_none_or(|sum| Sha256::digest(&file).as_slice() == sum);
        if is_all && is_same { Ok(file) } else { Err(FirmwareError::Damaged) }
    }
}

#[derive(Deserialize)]
struct All {
    #[serde(rename = "modelVersions")]
    all: Versions,
}

#[derive(Deserialize)]
struct Versions {
    #[serde(rename = "softwareVersions", default)]
    versions: Vec<u32>,
}

#[derive(Deserialize)]
struct One {
    #[serde(rename = "modelVersion")]
    one: Written,
}

/// What the maker has written about a version. There is more of it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Written {
    software_version: u32,
    software_version_string: String,
    #[serde(rename = "softwareVersionValid")]
    is_valid: bool,
    ota_url: String,
    #[serde(deserialize_with = "number")]
    ota_file_size: Option<u64>,
    ota_checksum: String,
    ota_checksum_type: u32,
    #[serde(rename = "minApplicableSoftwareVersion")]
    first: u32,
    #[serde(rename = "maxApplicableSoftwareVersion")]
    last: Option<u32>,
    release_notes_url: String,
}

impl Default for Written {
    fn default() -> Self {
        Self {
            software_version: 0,
            software_version_string: String::new(),
            is_valid: true,
            ota_url: String::new(),
            ota_file_size: None,
            ota_checksum: String::new(),
            ota_checksum_type: 0,
            first: 0,
            last: None,
            release_notes_url: String::new(),
        }
    }
}

impl Written {
    fn version(self) -> Option<Version> {
        const SHA_256: u32 = 1;
        let checksum = BASE64_STANDARD.decode(&self.ota_checksum).ok();
        let notes = self.release_notes_url.parse().ok();
        Some(Version {
            number: self.software_version,
            name: self.software_version_string,
            size: self.ota_file_size.filter(|size| *size > 0),
            // It's a link that people press.
            notes: notes.filter(|notes: &Url| notes.scheme() == "https"),
            file: self.ota_url.parse().ok()?,
            checksum: checksum.filter(|sum| self.ota_checksum_type == SHA_256 && !sum.is_empty()),
        })
    }
}

/// The register writes large numbers as text, because JavaScript can't count that far.
fn number<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Number(u64),
        Text(String),
    }
    Ok(match Option::<Either>::deserialize(from)? {
        Some(Either::Number(number)) => Some(number),
        Some(Either::Text(text)) => text.parse().ok(),
        None => None,
    })
}

#[cfg(test)]
mod tests {
    use axum::{Json, Router, extract::Path, http, routing::get};
    use serde_json::{Value, json};

    use super::*;

    const FILE: &[u8] = b"new software";

    /// A register with one product, whose newest version was taken back, and whose next one only follows version 3.
    async fn register() -> Register {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let here = address.clone();
        let one = async move |Path(number): Path<u32>| {
            Json(json!({ "modelVersion": {
                "vid": 4874, "pid": 81,
                "softwareVersion": number,
                "softwareVersionString": format!("{number}.0"),
                "softwareVersionValid": number != 5,
                "otaUrl": format!("{here}/file"),
                "otaFileSize": FILE.len().to_string(),
                "otaChecksum": BASE64_STANDARD.encode(Sha256::digest(FILE)),
                "otaChecksumType": 1,
                "minApplicableSoftwareVersion": if number == 4 { 3 } else { 0 },
                "maxApplicableSoftwareVersion": number - 1,
                "releaseNotesUrl": "https://example.com/notes",
            }}))
        };
        let all = json!({ "modelVersions": { "vid": 4874, "pid": 81, "softwareVersions": [1, 2, 3, 4, 5] } });
        let nothing = (http::StatusCode::NOT_FOUND, Json(json!({ "code": 5, "message": "not found" })));
        let app = Router::new()
            .route("/dcl/model/versions/4874/81", get(async move || Json::<Value>(all)))
            .route("/dcl/model/versions/4874/81/{number}", get(one))
            .route("/file", get(async || FILE))
            .fallback(async move || nothing);
        tokio::spawn(async move { axum::serve(listener, app).await });
        Register::new(address.parse().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn finds_the_newest_version_that_fits() {
        let register = register().await;
        let newest = async |now| register.newest((4874, 81), now).await.unwrap().map(|version| version.number);
        assert_eq!(newest(3).await, Some(4));
        assert_eq!(newest(1).await, Some(3), "4 only follows 3");
        assert_eq!(newest(4).await, None, "5 was taken back");
        assert!(register.newest((1, 2), 0).await.unwrap().is_none(), "nobody knows this product");
        let version = register.newest((4874, 81), 3).await.unwrap().unwrap();
        assert_eq!((version.name.as_str(), version.size), ("4.0", Some(FILE.len() as u64)));
        assert_eq!(version.notes.as_ref().map(Url::as_str), Some("https://example.com/notes"));
        assert_eq!(register.fetch(&version).await.unwrap(), FILE);
    }

    #[tokio::test]
    async fn a_wrong_file_is_refused() {
        let register = register().await;
        let version = register.newest((4874, 81), 1).await.unwrap().unwrap();
        let another = Version { checksum: Some(vec![1; 32]), ..version.clone() };
        assert!(matches!(register.fetch(&another).await, Err(FirmwareError::Damaged)));
        let longer = Version { size: Some(5), ..version };
        assert!(matches!(register.fetch(&longer).await, Err(FirmwareError::Damaged)));
    }
}

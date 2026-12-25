//! Taking bundles out of Amazon's frozen storage. OpenDAL has no call for this.

use std::time::Duration;

use reqsign_aws_v4::{Credential, RequestSigner, StaticCredentialProvider};
use reqsign_core::{Context, Signer};
use reqsign_crypto_rustcrypto::RustCryptoProvider;
use serde::{Deserialize, Serialize};

use crate::{Error, Result, S3};

/// How quickly a frozen bundle is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    /// Usually within 48 hours, at the lowest price.
    Cheap,
    /// Usually within 12 hours.
    Normal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thaw {
    Frozen,
    InProgress,
    Ready,
}

pub(crate) struct Freezer {
    http: reqwest::Client,
    signer: Signer<Credential>,
    base: String,
}

impl Freezer {
    pub fn new(s3: &S3) -> Result<Self> {
        let endpoint = match &s3.endpoint {
            Some(endpoint) => endpoint.trim_end_matches('/').to_owned(),
            None => format!("https://s3.{}.amazonaws.com", s3.region),
        };
        let base = address_of(&format!("{endpoint}/{}", s3.bucket), &s3.prefix);
        Ok(Self {
            http: reqwest::Client::builder().timeout(Duration::from_secs(60)).build()?,
            signer: Signer::new(
                Context::new().with_crypto(RustCryptoProvider::new()),
                StaticCredentialProvider::new(&s3.access_key_id, s3.secret_access_key.expose()),
                RequestSigner::new("s3", &s3.region),
            ),
            base,
        })
    }

    /// Asks for a readable copy that lasts `days`. Asking twice does no harm.
    pub async fn thaw(&self, path: &str, days: u32, speed: Speed) -> Result<()> {
        let tier = match speed {
            Speed::Cheap => "Bulk",
            Speed::Normal => "Standard",
        };
        let body = format!(
            r#"<RestoreRequest xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Days>{days}</Days><GlacierJobParameters><Tier>{tier}</Tier></GlacierJobParameters></RestoreRequest>"#
        );
        let response = self.send(http::Method::POST, &format!("{path}?restore"), body).await?;
        let status = response.status();
        let text = response.text().await?;
        if status.is_success() || text.contains("RestoreAlreadyInProgress") {
            return Ok(());
        }
        Err(Error::Refused(format!("{status} {}", text.chars().take(300).collect::<String>())))
    }

    pub async fn state(&self, path: &str) -> Result<Thaw> {
        let response = self.send(http::Method::HEAD, path, String::new()).await?;
        if !response.status().is_success() {
            return Err(Error::Refused(response.status().to_string()));
        }
        let header = |name| response.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
        Ok(match header("x-amz-restore") {
            restore if restore.contains(r#"ongoing-request="true""#) => Thaw::InProgress,
            restore if restore.contains(r#"ongoing-request="false""#) => Thaw::Ready,
            _ if matches!(header("x-amz-storage-class"), "DEEP_ARCHIVE" | "GLACIER") => Thaw::Frozen,
            _ => Thaw::Ready,
        })
    }

    async fn send(&self, method: http::Method, path: &str, body: String) -> Result<reqwest::Response> {
        let (mut parts, ()) = http::Request::builder()
            .method(method)
            .uri(format!("{}/{path}", self.base))
            .body(())
            .map_err(|e| Error::Refused(e.to_string()))?
            .into_parts();
        self.signer.sign(&mut parts, None).await.map_err(|e| Error::Refused(e.to_string()))?;
        let request = http::Request::from_parts(parts, body);
        Ok(self.http.execute(request.try_into()?).await?)
    }
}

/// The address of a folder.
pub(crate) fn address_of(base: &str, folder: &str) -> String {
    let mut address = base.to_owned();
    for part in folder.split('/').filter(|part| !part.is_empty()) {
        address.push('/');
        address.extend(percent_encoding::utf8_percent_encode(part, UNSAFE));
    }
    address
}

const UNSAFE: &percent_encoding::AsciiSet =
    &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

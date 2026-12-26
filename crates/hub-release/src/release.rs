use jiff::Timestamp;
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::{
    Download, Error, Fingerprint, Package, Part, ReleaseKey, Result, TARGET, TRUSTED,
    key::{PublicKeys, Signatures},
};

/// Everything about one version.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    pub made: Timestamp,
    /// What is new, in words for the family. One line for each thing.
    #[serde(default)]
    pub news: Vec<String>,
    pub packages: Vec<Package>,
    /// What an app gets only when somebody needs it, such as the picture of a background. See `hub-extras`. A part of its
    /// own for each would not do: programs from before could not read the release then.
    #[serde(default)]
    pub extras: Vec<Download>,
}

/// A release as it travels, in a file called `release.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sealed {
    /// The release as text, because a signature is about every single letter.
    release: String,
    keys: PublicKeys,
    signatures: Signatures,
}

impl Release {
    /// What this computer needs of it.
    pub fn package(&self, part: Part) -> Result<&Package> {
        self.package_for(part, TARGET)
    }

    pub fn package_for(&self, part: Part, target: &str) -> Result<&Package> {
        let fits = |package: &&Package| package.part == part && package.target == target;
        self.packages.iter().find(fits).ok_or(Error::NothingForThisSystem)
    }

    pub fn seal(&self, key: &ReleaseKey) -> Result<Sealed> {
        let release = serde_json::to_string(self).expect("plain data");
        Ok(Sealed { signatures: key.sign(&release)?, keys: key.public(), release })
    }
}

impl Sealed {
    /// The only way to what is inside.
    pub fn open(&self) -> Result<Release> {
        let trusted: Vec<Fingerprint> = TRUSTED.iter().map(|key| key.parse()).collect::<Result<_>>()?;
        self.open_from(&trusted)
    }

    /// Like [`Self::open`], for a release that one of these keys has signed.
    pub fn open_from(&self, trusted: &[Fingerprint]) -> Result<Release> {
        if !trusted.contains(&self.keys.fingerprint()) || !self.keys.have_signed(&self.release, &self.signatures) {
            return Err(Error::NotGenuine);
        }
        // Genuine, but from a time after this program.
        serde_json::from_str(&self.release).map_err(|_| Error::Damaged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> Release {
        Release {
            version: Version::new(1, 2, 3),
            made: "2026-12-24T18:00:00Z".parse().unwrap(),
            news: vec!["Snow on the first page".into()],
            packages: vec![],
            extras: vec![],
        }
    }

    #[test]
    fn only_what_a_trusted_key_has_signed_is_genuine() {
        let (ours, other) = (ReleaseKey::new(&[1; 32]).unwrap(), ReleaseKey::new(&[2; 32]).unwrap());
        let trusted = [ours.fingerprint()];
        let sealed = release().seal(&ours).unwrap();
        assert_eq!(sealed.open_from(&trusted).unwrap().version, Version::new(1, 2, 3));
        assert!(matches!(sealed.open_from(&[]), Err(Error::NotGenuine)));

        let theirs = release().seal(&other).unwrap();
        assert!(matches!(theirs.open_from(&trusted), Err(Error::NotGenuine)));

        let changed = Sealed { release: sealed.release.replace("1.2.3", "9.9.9"), ..sealed.clone() };
        assert!(matches!(changed.open_from(&trusted), Err(Error::NotGenuine)));

        // One good signature is not enough.
        let text = serde_json::to_string(&sealed).unwrap();
        for half in ["ed25519", "ml_dsa_65"] {
            let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
            let forged: serde_json::Value = serde_json::to_value(&theirs).unwrap();
            json["signatures"][half] = forged["signatures"][half].clone();
            let half_forged: Sealed = serde_json::from_value(json).unwrap();
            assert!(matches!(half_forged.open_from(&trusted), Err(Error::NotGenuine)), "{half}");
        }
    }

    #[test]
    fn the_same_secret_is_the_same_key() {
        let fingerprint = |secret: [u8; 32]| ReleaseKey::new(&secret).unwrap().fingerprint();
        assert_eq!(fingerprint([7; 32]), fingerprint([7; 32]));
        assert_eq!(fingerprint([7; 32]).to_string().parse::<Fingerprint>().unwrap(), fingerprint([7; 32]));
    }
}

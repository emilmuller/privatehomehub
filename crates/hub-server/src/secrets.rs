use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, ensure};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use hub_blobs::Key;
use hub_crypto::{account::AccountKey, password::PasswordServer, secret::new_secret};
use hub_safe::Safe;
use hub_tls::HubIdentity;

/// The hub's own secrets, one file each. Created on first use. What people entered for other services is in
/// [`Self::safe`].
#[derive(Clone)]
pub struct Secrets {
    folder: PathBuf,
}

impl Secrets {
    pub fn open(data: &Path) -> anyhow::Result<Self> {
        let folder = data.join("secrets");
        fs::create_dir_all(&folder).with_context(|| format!("{} could not be created", folder.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self { folder })
    }

    pub fn identity(&self) -> anyhow::Result<HubIdentity> {
        let secret = self.get("identity", || Ok(HubIdentity::generate_secret()?.to_vec()))?;
        HubIdentity::from_secret(&secret).context("secrets/identity cannot be used")
    }

    pub fn passwords(&self, identity: &HubIdentity) -> anyhow::Result<PasswordServer> {
        let secret = self.get("passwords", || Ok(PasswordServer::generate_secret().to_vec()))?;
        PasswordServer::new(&secret, identity.key()).context("secrets/passwords is damaged")
    }

    /// The password of one of the hub's database roles.
    pub fn database_password(&self, role: &str) -> anyhow::Result<String> {
        let secret = self.get(&format!("database-{role}"), || Ok(new_secret().into_bytes()))?;
        String::from_utf8(secret).with_context(|| format!("secrets/database-{role} is damaged"))
    }

    /// Where the keys and passwords for other services are, sealed.
    pub fn safe(&self) -> anyhow::Result<Safe> {
        Ok(Safe::open(self.folder.join("safe"), &self.backup_key()?)?)
    }

    /// Which AI the hub uses. The keys of the providers are in the safe.
    pub fn ai_settings(&self) -> PathBuf {
        self.folder.join("ai.json")
    }

    /// Which models the search uses. The keys of their servers are in the safe.
    pub fn search_settings(&self) -> PathBuf {
        self.folder.join("search.json")
    }

    /// The certificates for browsers, with their keys.
    pub fn web(&self) -> PathBuf {
        self.folder.join("web.json")
    }

    /// Opens the keys that all stored files are sealed with. Without it, they are lost.
    pub fn files_key(&self) -> anyhow::Result<Key> {
        self.key("files")
    }

    /// The same for files that people sent each other. They are sealed before they get here, too.
    pub fn chat_files_key(&self) -> anyhow::Result<Key> {
        self.key("chat-files")
    }

    /// Opens all backups. The owner also has it on paper, as the recovery key.
    pub fn backup_key(&self) -> anyhow::Result<Key> {
        self.key("backup")
    }

    /// What the network layer knows this hub by when it talks to other homes. They find it again by this.
    pub fn bridge(&self) -> anyhow::Result<[u8; 32]> {
        Ok(*self.key("bridge")?.as_bytes())
    }

    /// What the network layer knows this hub by when its own devices look for it from elsewhere.
    pub fn away(&self) -> anyhow::Result<[u8; 32]> {
        Ok(*self.key("away")?.as_bytes())
    }

    /// What the codes are worked out from with which phones become a remote control.
    pub fn phones(&self) -> anyhow::Result<[u8; 32]> {
        Ok(*self.key("phones")?.as_bytes())
    }

    /// What the address of the home's own relay ends in, so that only those can use it who know that.
    pub fn relay(&self) -> anyhow::Result<String> {
        Ok(BASE64_URL_SAFE_NO_PAD.encode(&self.key("relay")?.as_bytes()[..16]))
    }

    /// Who the AI is in chats. It has an account key like everybody else.
    pub fn ai_account(&self) -> anyhow::Result<AccountKey> {
        let secret = self.get("ai-account", || Ok(AccountKey::generate().as_bytes().to_vec()))?;
        AccountKey::from_bytes(&secret).context("secrets/ai-account is damaged")
    }

    fn key(&self, name: &str) -> anyhow::Result<Key> {
        let secret = self.get(name, || Ok(Key::generate()?.as_bytes().to_vec()))?;
        Ok(Key::from_bytes(secret.as_slice().try_into().with_context(|| format!("secrets/{name} is damaged"))?))
    }

    fn get(&self, name: &str, create: impl FnOnce() -> anyhow::Result<Vec<u8>>) -> anyhow::Result<Vec<u8>> {
        let path = self.folder.join(name);
        if !path.exists() {
            // Written under another name first, so a power cut cannot leave half a secret behind.
            let new = self.folder.join(format!("{name}.new"));
            let mut file = fs::File::create(&new)?;
            file.write_all(&create()?)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&new, &path)?;
        }
        let secret = fs::read(&path).with_context(|| format!("{} could not be read", path.display()))?;
        ensure!(!secret.is_empty(), "{} is empty", path.display());
        Ok(secret)
    }
}

//! What somebody hears about signing in with a browser: that one is signed in, that somebody on the internet tries
//! passwords, and that their own does not work there. All of it only comes with browser access, see [`crate::site`].

use std::sync::Arc;

use hub_live::{Live, To};
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    DeviceKind,
    notices::{Does, NOTICES, Notice, Press, Pressed, Thing, ThingKind, Weight},
};
use hub_vault::{DEVICES, Vault, VaultError};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::auth::Logins;

pub struct SignIns {
    pub vault: Vault,
    pub logins: Arc<Logins>,
    pub live: Live,
}

impl SignIns {
    async fn notices(&self, asked: &Asked) -> Result<Vec<Notice>, VaultError> {
        let mut all = Vec::new();
        for browser in self.vault.devices(asked.user, Uuid::nil()).await? {
            if browser.kind == DeviceKind::Browser {
                let sign_out = Press { label: "Sign out".into(), does: Does::Touch(json!(browser.id)) };
                let text = "If this wasn't you, sign it out and change your password.";
                let title = format!("New sign-in: {}", browser.name);
                // Also as a notification of the system, because it can't wait if it was somebody else.
                let notice = notice(format!("browser@{}", browser.id), title, text.into(), Weight::Urgent);
                all.push(Notice { at: Some(browser.signed_in_at), presses: vec![sign_out], ..notice });
            }
        }
        if let Some(account) = self.vault.without_device(asked.user).await?
            && let Some(tries) = self.logins.guesses(&account.username)
        {
            let text = format!(
                "There were {tries} attempts to sign in to your account in a browser in the last hour. If you also \
                 use this password elsewhere, change it."
            );
            let id = format!("guesses@{}", asked.today());
            all.push(notice(id, "Someone is trying to guess your password".into(), text, Weight::Matters));
        }
        // Whoever needs a browser has none of their own devices at hand, so then it is too late to change it.
        if self.vault.from_anywhere().await?.browsers {
            let words = match self.vault.password_state(asked.user).await?.is_strong {
                Some(true) => return Ok(all),
                Some(false) => "Yours is easy to guess, so it only works in the app.",
                None => "Your current one only works in the app.",
            };
            let title = "Change your password to sign in with a browser".into();
            let opens = Some(Thing::new(ThingKind::SetUp, "password"));
            all.push(Notice { opens, ..notice("password".into(), title, words.into(), Weight::Matters) });
        }
        Ok(all)
    }

    async fn sign_out(&self, user: Uuid, browser: Uuid) -> Result<(), VaultError> {
        let account = self.vault.without_device(user).await?.ok_or(VaultError::NotFound)?;
        self.vault.sign_out(&account, browser).await?;
        devices_changed(&self.vault, &self.live, user).await
    }
}

/// Said after a device of this account was signed in or out. The parents of a child see its devices as well.
pub async fn devices_changed(vault: &Vault, live: &Live, user: Uuid) -> Result<(), VaultError> {
    for user in vault.who_sees_devices_of(user).await? {
        live.tell(To::User(user), DEVICES);
    }
    live.tell(To::User(user), NOTICES);
    Ok(())
}

fn notice(id: String, title: String, text: String, weight: Weight) -> Notice {
    Notice {
        id,
        kind: "sign-in".into(),
        icon: "🔐".into(),
        title,
        text,
        weight,
        at: None,
        people: vec![],
        // Home only counts what is private until somebody asks for it, and this has to be seen in time.
        private: false,
        about: None,
        opens: None,
        presses: vec![],
    }
}

impl Lookout for SignIns {
    fn id(&self) -> &'static str {
        "sign-ins"
    }

    fn speaks_in_browsers(&self) -> bool {
        false
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async { self.notices(asked).await.map_err(|error| error.to_string()) })
    }

    fn press<'a>(&'a self, asked: &'a Asked, _: &'a Notice, with: &'a Value) -> Answer<'a, Pressed> {
        Box::pin(async {
            let browser: Uuid = serde_json::from_value(with.clone()).map_err(|error| error.to_string())?;
            self.sign_out(asked.user, browser).await.map_err(|error| error.to_string())?;
            Ok(Pressed { said: Some("Signed out".into()), back: None })
        })
    }
}

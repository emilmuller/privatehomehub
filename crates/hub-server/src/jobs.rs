//! Tells whoever runs the hub about a part of it that crashes again and again.

use hub_jobs::Crashes;
use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::notices::{Notice, Weight};
use hub_vault::Vault;

pub struct CrashNotices {
    pub crashes: Crashes,
    pub vault: Vault,
}

fn notice(name: &str, asked: &Asked) -> Notice {
    Notice {
        id: format!("{name}@{}", asked.today()),
        kind: "crash".into(),
        icon: "⚠️".into(),
        title: format!("{name} keeps stopping"),
        text: "This part of the hub has crashed several times. The hub restarts it automatically. If this doesn't go \
               away, install the latest update or restart the hub."
            .into(),
        weight: Weight::Matters,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: None,
        presses: vec![],
    }
}

impl Lookout for CrashNotices {
    fn id(&self) -> &'static str {
        "jobs"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async {
            let unwell = self.crashes.unwell();
            // Almost always.
            if unwell.is_empty() {
                return Ok(vec![]);
            }
            let in_charge = self.vault.in_charge().await.map_err(|error| error.to_string())?;
            // The others can do nothing about it.
            if in_charge.iter().all(|(user, _)| *user != asked.user) {
                return Ok(vec![]);
            }
            Ok(unwell.into_iter().map(|name| notice(name, asked)).collect())
        })
    }
}

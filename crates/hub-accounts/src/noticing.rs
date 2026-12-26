//! Accounts that the hub does not get into any more, in the overview of somebody's day.

use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    accounts::{ConnectedAccount, PartState},
    notices::{Notice, Thing, ThingKind, Weight},
};

use crate::{Connections, Who};

impl Lookout for Connections {
    fn id(&self) -> &'static str {
        "accounts"
    }

    fn look<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Notice>> {
        Box::pin(async move {
            let who = Who { user: asked.user, person: asked.person };
            let accounts = self.all(who).await.map_err(|error| error.to_string())?;
            Ok(accounts.iter().filter_map(notice).collect())
        })
    }
}

fn notice(account: &ConnectedAccount) -> Option<Notice> {
    let mut reasons = account.uses.iter().filter_map(|used| match &used.state {
        PartState::SignIn { reason } => Some(reason),
        _ => None,
    });
    let reason = reasons.next()?;
    Some(Notice {
        id: account.id.to_string(),
        kind: "sign-in".into(),
        icon: "🔑".into(),
        title: format!("Sign in to {} again", account.username),
        text: format!("Your hub no longer has access to this account. {reason}"),
        weight: Weight::Matters,
        at: None,
        people: vec![],
        private: true,
        about: Some(Thing::new(ThingKind::Account, account.id)),
        opens: None,
        presses: vec![],
    })
}

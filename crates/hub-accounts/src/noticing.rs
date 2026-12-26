//! Accounts that the hub does not get into any more, in the overview of somebody's day.

use hub_notice::{Answer, Asked, Lookout};
use hub_protocol::{
    accounts::{ConnectedAccount, PartState},
    notices::{Notice, Thing, ThingKind, Weight},
};

use crate::{Connections, OTHER, Who, web::again};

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
    let (reason, service) = (reasons.next()?, &account.service);
    Some(Notice {
        id: account.id.to_string(),
        kind: "sign-in".into(),
        icon: "🔑".into(),
        title: format!("Sign in to {} again", if service.id == OTHER { &account.username } else { &service.name }),
        text: match *reason == again().to_string() {
            true => format!("Your hub no longer has access to {}.", account.username),
            false => format!("Your hub no longer has access to {}. {reason}", account.username),
        },
        weight: Weight::Matters,
        at: None,
        people: vec![],
        private: true,
        about: Some(Thing::new(ThingKind::Account, account.id)),
        opens: None,
        presses: vec![],
    })
}

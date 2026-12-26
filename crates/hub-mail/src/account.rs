//! Getting into the mail of an account.

use hub_accounts::{Account, Answer, Kept, Knows, OTHER, PartOfHub, Refused, Who, servers_for_mail};
use hub_protocol::{
    accounts::{Part, PartInUse, PartState, Places},
    mail::{MAIL, MailboxState},
};

use crate::{
    Leads, Mail, PART, Servers, Trouble, Use, is_address, lock,
    server::{self, IMAP_PORT, SMTP_PORT, Server},
    servers_of,
    work::Worker,
};

type Result<T, E = hub_accounts::Error> = std::result::Result<T, E>;

fn here(error: impl std::fmt::Display) -> hub_accounts::Error {
    hub_accounts::Error::Here(error.to_string())
}

impl PartOfHub for Mail {
    fn part(&self) -> Part {
        Part::Mail
    }

    fn is_in(&self, account: &Account) -> bool {
        servers_of(account).is_some()
    }

    fn finds<'a>(&'a self, username: &'a str) -> Answer<'a, Knows> {
        Box::pin(async move {
            let email = username.to_lowercase();
            if !is_address(&email) {
                return Knows::Nothing;
            }
            match self.look_for(&email).await {
                Some(Leads::ToService(id)) => Knows::Service(id),
                Some(Leads::To(_)) => Knows::Place,
                None => Knows::Nothing,
            }
        })
    }

    fn try_in<'a>(&'a self, account: &'a Account, places: &'a Places) -> Answer<'a, Result<Kept, Refused>> {
        Box::pin(async move {
            let servers = self.servers_for(account, places).await?;
            match self.let_in(account, servers).await {
                Ok(servers) => Ok(Kept::new(PART, &Use { servers: Some(servers) })),
                Err(Trouble::Wrong) => Err(Refused::SignIn(match account.service.as_str() {
                    OTHER => "The provider didn't accept this email address and password. If you use two-factor \
                              authentication there, you need an app password"
                        .into(),
                    _ => format!(
                        "{} didn't accept this email address and app password. Check the address, or create a new app \
                         password and paste it here",
                        self.accounts().service_with(account).name
                    ),
                })),
                Err(Trouble::SignIn(why)) => Err(Refused::SignIn(why)),
                Err(other) => Err(Refused::Later(other.to_string())),
            }
        })
    }

    fn begin<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<()>> {
        Box::pin(async move {
            let person = self.0.setup.home.person(who.person).await.map_err(here)?;
            let name = person.map(|person| person.name).unwrap_or_default();
            let address = account.username.to_lowercase();
            let store = self.store(who.user).await.map_err(here)?;
            store.add_mailbox(account.id, &address, &name).await.map_err(here)?;
            self.start_over(who.user, account.id);
            self.tell(who.user, MAIL);
            Ok(())
        })
    }

    fn leave(&self, account: &mut Account) {
        account.use_no_more_for(PART);
    }

    fn end<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<()>> {
        Box::pin(async move {
            lock(&self.0.workers).remove(&account.id);
            self.store(who.user).await.map_err(here)?.remove_mailbox(account.id).await.map_err(here)?;
            self.forget_what_was_fetched(who.user, account.id).await;
            self.0.setup.handler.forget(who.user, account.id).await.map_err(here)?;
            self.tell(who.user, MAIL);
            Ok(())
        })
    }

    fn goes<'a>(&'a self, _: Who, account: &'a Account) -> Answer<'a, Result<PartInUse>> {
        Box::pin(async move {
            let state = lock(&self.0.workers).get(&account.id).map(Worker::state);
            let servers = servers_of(account).into_iter().flat_map(|servers| [servers.has.host, servers.sends.host]);
            let mut servers: Vec<_> = servers.collect();
            servers.dedup();
            Ok(PartInUse {
                part: Part::Mail,
                servers,
                names: vec![],
                state: match state.unwrap_or(MailboxState::Fetching { done: 0, all: 0 }) {
                    MailboxState::Current => PartState::Current { synced: None },
                    MailboxState::Fetching { done, all } => PartState::Syncing { done, all },
                    MailboxState::SignIn { reason } => PartState::SignIn { reason },
                    MailboxState::Trouble { reason } => PartState::Trouble { reason },
                },
            })
        })
    }
}

impl Mail {
    async fn look_for(&self, email: &str) -> Option<Leads> {
        if let Some(pretend) = self.0.lines.pretend_for(email) {
            return Some(Leads::To(pretend.clone()));
        }
        let domain = email.rsplit('@').next()?;
        match server::find(&self.0.setup.internet, domain).await {
            Some(found) => Some(found),
            None => self.0.lines.guess(domain).await.map(Leads::To),
        }
    }

    /// The servers of an address at a service that the hub knows.
    fn known_servers(&self, service: &str, email: &str) -> Option<Servers> {
        if let Some(pretend) = self.0.lines.pretend_for(email) {
            return Some(pretend.clone());
        }
        let (has, sends) = servers_for_mail(service)?;
        Some(Servers { has: Server::read(has, IMAP_PORT)?, sends: Server::read(sends, SMTP_PORT)?, login: None })
    }

    /// Where the mail of an account is: where its person says, where it was before, or where the hub finds it.
    async fn servers_for(&self, account: &Account, places: &Places) -> Result<Servers, Refused> {
        let email = account.username.to_lowercase();
        if !is_address(&email) {
            return Err(Refused::SignIn("Enter your whole email address, such as you@example.com".into()));
        }
        let said = |place: &Option<String>| place.clone().filter(|place| !place.trim().is_empty());
        match (said(&places.mail), said(&places.sends)) {
            (Some(has), Some(sends)) => match (Server::read(&has, IMAP_PORT), Server::read(&sends, SMTP_PORT)) {
                (Some(has), Some(sends)) => Ok(Servers { has, sends, login: None }),
                _ => Err(Refused::Place("These server names are invalid. They look like mail.example.com".into())),
            },
            (None, None) => {
                if let Some(servers) = servers_of(account).or_else(|| self.known_servers(&account.service, &email)) {
                    return Ok(servers);
                }
                match self.look_for(&email).await {
                    Some(Leads::To(servers)) => Ok(servers),
                    _ => Err(Refused::Place(
                        "Enter the IMAP and SMTP servers. You can find them on the provider's help pages".into(),
                    )),
                }
            }
            _ => Err(Refused::Place("Enter both servers: IMAP for incoming mail and SMTP for outgoing mail".into())),
        }
    }

    /// Finds out whether the hub gets into the mail of an account, and answers how.
    async fn let_in(&self, account: &Account, servers: Servers) -> Result<Servers, Trouble> {
        let address = account.username.to_lowercase();
        let proof = self.accounts().proof(account).await?;
        let mut ways = vec![servers.clone()];
        if account.service == OTHER && servers.login.is_none() {
            // Smaller services often know people only by the first half of their address.
            ways.push(Servers { login: address.split('@').next().map(str::to_owned), ..servers });
        }
        for servers in ways {
            match self.0.lines.enter(&servers, &address, &proof).await {
                Ok(mut room) => {
                    let _ = room.logout().await;
                    return Ok(servers);
                }
                Err(Trouble::Wrong) => {}
                Err(other) => return Err(other),
            }
        }
        Err(Trouble::Wrong)
    }
}

//! One sign-in for everything the hub does with an account.

use std::{pin::Pin, sync::Arc};

use futures::future::{join_all, try_join_all};
use hub_live::{Live, To};
use hub_protocol::{
    accounts::{
        ACCOUNTS, BeginSignIn, ConnectedAccount, FinishSignIn, FoundService, Helps, NewAccount, OpenedAccount, Part,
        PartInUse, PartProblem, Places, Registration, Service, SignIn, SignInPage,
    },
    notices::NOTICES,
};
use jiff::Timestamp;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::{Account, Accounts, Error, OTHER, Result, typed_name, typed_passwords, web::SignedInTo};

/// Whose account it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Who {
    /// Their account here.
    pub user: Uuid,
    pub person: Uuid,
}

pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A part of the hub that does something with accounts, such as mail.
///
/// What it has to know about an account is in [`Account::used_for`], under a name of its own.
pub trait PartOfHub: Send + Sync + 'static {
    fn part(&self) -> Part;

    /// Whether this account is used for it.
    fn is_in(&self, account: &Account) -> bool;

    /// Finds out where the account of a name is, for one that belongs to no service the hub knows.
    fn finds<'a>(&'a self, username: &'a str) -> Answer<'a, Knows>;

    /// Finds out whether it gets into an account, without changing anything. An account that is in use already knows where
    /// everything is, unless somebody says something else in `places`.
    fn try_in<'a>(&'a self, account: &'a Account, places: &'a Places) -> Answer<'a, Result<Kept, Refused>>;

    /// The account is in the safe, for the first time or with a new way in.
    fn begin<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<()>>;

    /// Takes what it knows out of an account.
    fn leave(&self, account: &mut Account);

    /// Takes away here what came from there. `account` is as it was before the part [left](Self::leave) it.
    fn end<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<()>>;

    /// How it goes with an account that is used for it.
    fn goes<'a>(&'a self, who: Who, account: &'a Account) -> Answer<'a, Result<PartInUse>>;
}

/// What a name says about where the account is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Knows {
    Place,
    /// At a service that the hub knows, although the name does not look like it.
    Service(&'static str),
    Nothing,
}

/// What a part has to know about an account from now on.
pub struct Kept {
    name: &'static str,
    value: Value,
}

impl Kept {
    pub fn new(name: &'static str, what: &impl Serialize) -> Self {
        Self { name, value: serde_json::to_value(what).unwrap_or_default() }
    }
}

/// Why a part did not get into an account, in words for people.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    /// The service does not know this name with this password, or does not let the hub do this.
    #[error("{0}")]
    SignIn(String),
    /// There is nothing where it looked.
    #[error("{0}")]
    Place(String),
    /// It may work later.
    #[error("{0}")]
    Later(String),
}

impl From<Error> for Refused {
    fn from(error: Error) -> Self {
        match error {
            Error::SignIn(words) => Self::SignIn(words),
            Error::Later(words) | Error::Invalid(words) => Self::Later(words),
            error => {
                tracing::warn!("An account cannot be tried: {error}");
                Self::Later("Something went wrong in the hub".into())
            }
        }
    }
}

impl Refused {
    fn into_problem(self, part: Part) -> PartProblem {
        let helps = match self {
            Self::SignIn(_) => Helps::SignIn,
            Self::Place(_) => Helps::Place,
            Self::Later(_) => Helps::Later,
        };
        PartProblem { part, reason: self.to_string(), helps }
    }
}

/// What came of trying several parts.
#[derive(Default)]
struct Tried {
    got_in: Vec<(Part, Kept)>,
    problems: Vec<PartProblem>,
}

impl Tried {
    fn is_in(&self, part: Part) -> bool {
        self.got_in.iter().any(|(other, _)| *other == part)
    }
}

/// All accounts, and everything the hub does with them. Cheap to clone.
#[derive(Clone)]
pub struct Connections {
    accounts: Accounts,
    parts: Arc<[Arc<dyn PartOfHub>]>,
    live: Live,
}

impl Connections {
    pub fn new(accounts: Accounts, parts: Vec<Arc<dyn PartOfHub>>, live: Live) -> Self {
        Self { accounts, parts: parts.into(), live }
    }

    pub fn services(&self) -> Vec<Service> {
        self.accounts.services()
    }

    /// Lets everybody sign in on the page of a service, now that the service knows this hub.
    pub fn register(&self, service: &str, registration: Option<&Registration>) -> Result<()> {
        let is_wrong = |text: &str| text.trim().is_empty() || text.contains(char::is_whitespace);
        if registration.is_some_and(|new| is_wrong(&new.id) || new.secret.as_deref().is_some_and(is_wrong)) {
            return Err(Error::Invalid("These aren't valid. A client ID and secret have no spaces".into()));
        }
        self.accounts.register(service, registration)?;
        // It changes how everybody signs in there.
        self.live.tell(To::Everyone, ACCOUNTS);
        Ok(())
    }

    /// Finds out where the account of a name is, and whether the hub has it already.
    pub async fn find(&self, who: Who, username: &str) -> Result<FoundService> {
        let username = typed_name(username);
        let mut service = match self.accounts.service_of(&username) {
            Some(service) => service,
            None if !username.is_empty() && !username.contains(char::is_whitespace) => {
                self.accounts.service(OTHER).ok_or(Error::NotFound)?
            }
            None => return Err(Error::Invalid("Enter an email address or a username".into())),
        };
        let mut needs_places = vec![];
        if service.id == OTHER {
            let finds = self.parts.iter().map(async |part| (part.part(), part.finds(&username).await));
            for (part, knows) in join_all(finds).await {
                match knows {
                    Knows::Place => {}
                    Knows::Service(id) => service = self.accounts.service(id).unwrap_or(service),
                    Knows::Nothing => needs_places.push(part),
                }
            }
        }
        if service.id != OTHER {
            needs_places.clear();
        }
        let asked = Account::new(who.user, &service.id, &username, "");
        let account = self.accounts.of(who.user)?.into_iter().find(|known| known.is_same_as(&asked));
        Ok(FoundService { service, needs_places, account: account.map(|account| account.id) })
    }

    /// Everything a person has let the hub into.
    pub async fn all(&self, who: Who) -> Result<Vec<ConnectedAccount>> {
        let accounts = self.accounts.of(who.user)?;
        let known = accounts.iter().filter(|account| !self.used(account).is_empty());
        try_join_all(known.map(|account| self.about(who, account))).await
    }

    pub async fn one(&self, who: Who, id: Uuid) -> Result<ConnectedAccount> {
        self.about(who, &self.accounts.get(who.user, id)?).await
    }

    async fn about(&self, who: Who, account: &Account) -> Result<ConnectedAccount> {
        let used = self.parts.iter().filter(|part| part.is_in(account));
        let (seconds, _) = account.id.get_timestamp().map(|at| at.to_unix()).unwrap_or_default();
        Ok(ConnectedAccount {
            id: account.id,
            service: self.accounts.service_with(account),
            username: account.username.clone(),
            has_password: account.has_password(),
            since: Timestamp::from_second(seconds as i64).unwrap_or_default(),
            uses: try_join_all(used.map(|part| part.goes(who, account))).await?,
        })
    }

    /// What an account is used for.
    fn used(&self, account: &Account) -> Vec<Part> {
        self.parts.iter().filter(|part| part.is_in(account)).map(|part| part.part()).collect()
    }

    fn part(&self, part: Part) -> Result<&dyn PartOfHub> {
        self.parts.iter().find(|one| one.part() == part).map(|part| &**part).ok_or(Error::NotFound)
    }

    /// Leaves out what the service does not have.
    fn wanted(&self, service: &Service, mut parts: Vec<Part>) -> Result<Vec<Part>> {
        parts.retain(|part| service.parts.contains(part));
        parts.sort();
        parts.dedup();
        if parts.is_empty() {
            return Err(Error::Invalid(format!("Choose what to use your {} account for", service.name)));
        }
        Ok(parts)
    }

    /// Tries what somebody wants an account for, all of it at once.
    async fn try_in(&self, account: &Account, parts: &[Part], places: &Places) -> Tried {
        let name = self.accounts.service_with(account).name;
        let tries = parts.iter().map(async |part| {
            let answer = match self.part(*part) {
                Ok(_) if !account.allows(*part) => Err(Refused::SignIn(format!(
                    "{name} hasn't given the hub access to {}. Sign in again, and keep this permission selected",
                    part.yours()
                ))),
                Ok(one) => one.try_in(account, places).await,
                Err(error) => Err(error.into()),
            };
            (*part, answer)
        });
        let mut tried = Tried::default();
        for (part, answer) in join_all(tries).await {
            match answer {
                Ok(kept) => tried.got_in.push((part, kept)),
                Err(refused) => tried.problems.push(refused.into_problem(part)),
            }
        }
        tried
    }

    /// Lets the hub into an account with a password, or again if it is here already.
    pub async fn open(&self, who: Who, new: &NewAccount) -> Result<OpenedAccount> {
        let username = typed_name(&new.username);
        let passwords = typed_passwords(&new.password);
        if username.is_empty() || passwords.is_empty() {
            return Err(Error::Invalid("Enter a username and a password".into()));
        }
        let service = self.accounts.service(&new.service);
        let service = service.ok_or_else(|| Error::Invalid("The hub doesn't support this provider".into()))?;
        if !matches!(service.sign_in, SignIn::Password { .. }) {
            return Err(Error::Invalid("This provider doesn't allow signing in with a password".into()));
        }
        let parts = self.wanted(&service, new.parts.clone())?;
        let mut last = None;
        for password in passwords {
            let account = Account::new(who.user, &service.id, &username, &password);
            let attempt = self.try_known(account, &parts, &new.places).await?;
            // The next one may be what they meant.
            if attempt.is_wrong() {
                last.get_or_insert(attempt);
                continue;
            }
            return self.keep(who, attempt).await;
        }
        Err(last.map_or(Error::NotFound, Attempt::into_error))
    }

    /// Prepares the page on which somebody signs in.
    pub fn begin_sign_in(&self, who: Who, wanted: &BeginSignIn) -> Result<SignInPage> {
        let service = self.accounts.service(&wanted.service).ok_or(Error::NotFound)?;
        let mut parts = wanted.parts.clone();
        let known = match (wanted.account, &wanted.username) {
            (Some(id), _) => Some(self.accounts.get(who.user, id)?),
            (None, Some(name)) => {
                let asked = Account::new(who.user, &wanted.service, name, "");
                self.accounts.of(who.user)?.into_iter().find(|known| known.is_same_as(&asked))
            }
            (None, None) => None,
        };
        // The new key takes the place of the one from before, so it has to be good for all of it.
        parts.extend(known.iter().flat_map(|account| self.used(account)));
        let again = known.filter(|_| wanted.account.is_some()).map(|account| account.username);
        self.accounts.begin(who.user, wanted, self.wanted(&service, parts)?, again)
    }

    /// Somebody signed in on the page of a service.
    pub async fn finish_sign_in(&self, who: Who, finish: &FinishSignIn) -> Result<OpenedAccount> {
        let SignedInTo { account, parts } = self.accounts.finish(who.user, finish).await?;
        let attempt = self.try_known(account, &parts, &Places::default()).await?;
        self.keep(who, attempt).await
    }

    /// Tries a new way into an account. If the hub knows the account, that has to work for everything it is used for.
    async fn try_known(&self, account: Account, parts: &[Part], places: &Places) -> Result<Attempt> {
        let known = self.accounts.of(account.user)?.into_iter().filter(|known| known.is_same_as(&account));
        // Somebody can have one password for mail and another one for calendars.
        let known = known.max_by_key(|known| parts.iter().filter(|part| self.used(known).contains(part)).count());
        let Some(mut candidate) = known else {
            let tried = self.try_in(&account, parts, places).await;
            return Ok(Attempt { account, is_known: false, used: vec![], wanted: parts.into(), tried });
        };
        let used = self.used(&candidate);
        candidate.sign_in_like(&account);
        let mut all = parts.to_vec();
        all.extend(used.iter().filter(|part| !parts.contains(part)));
        let mut tried = self.try_in(&candidate, &all, places).await;
        let is_locked_out = |part: &&Part| {
            let is_it = |problem: &PartProblem| problem.part == **part && problem.helps == Helps::SignIn;
            tried.problems.iter().any(is_it)
        };
        match used.iter().find(is_locked_out).filter(|_| !tried.got_in.is_empty()) {
            None => Ok(Attempt { account: candidate, is_known: true, used, wanted: parts.into(), tried }),
            // It is only good for something new, so the hub keeps both.
            Some(_) if !parts.iter().any(|part| used.contains(part)) => {
                tried.got_in.retain(|(part, _)| parts.contains(part));
                Ok(Attempt { account, is_known: false, used: vec![], wanted: parts.into(), tried })
            }
            Some(part) => Err(Error::Invalid(format!(
                "This gives the hub no access to {}, which it also syncs with this account. Sign in with access to both",
                part.yours()
            ))),
        }
    }

    /// Keeps an account if it is good for something.
    async fn keep(&self, who: Who, attempt: Attempt) -> Result<OpenedAccount> {
        if !attempt.wanted.iter().any(|part| attempt.tried.is_in(*part)) {
            return Err(attempt.into_error());
        }
        let Attempt { mut account, is_known, used, wanted, tried } = attempt;
        let mut begun: Vec<Part> = tried.got_in.iter().map(|(part, _)| *part).collect();
        begun.extend(used.iter().filter(|part| !tried.is_in(**part)));
        let keep = |account: &mut Account| {
            for (_, kept) in tried.got_in {
                account.uses.insert(kept.name.into(), kept.value);
            }
        };
        if is_known {
            account = self.accounts.change(who.user, account.id, |known| {
                known.sign_in_like(&account);
                keep(known);
                known.clone()
            })?;
        } else {
            keep(&mut account);
            self.accounts.add(&account)?;
        }
        for part in begun {
            self.part(part)?.begin(who, &account).await?;
        }
        self.tell(who.user);
        let problems = tried.problems.into_iter().filter(|problem| wanted.contains(&problem.part)).collect();
        Ok(OpenedAccount { account: self.about(who, &account).await?, problems })
    }

    /// Does something more with an account, with the way in that the hub has.
    pub async fn turn_on(&self, who: Who, id: Uuid, part: Part, places: &Places) -> Result<OpenedAccount> {
        let mut account = self.accounts.get(who.user, id)?;
        let one = self.part(part)?;
        if one.is_in(&account) && *places == Places::default() {
            return Ok(OpenedAccount { account: self.about(who, &account).await?, problems: vec![] });
        }
        let service = self.accounts.service_with(&account);
        if !service.parts.contains(&part) {
            return Err(Error::Invalid(format!("The hub can't sync {} with {}", part.yours(), service.name)));
        }
        let mut tried = self.try_in(&account, &[part], places).await;
        let is_refused = tried.problems.iter().any(|problem| problem.helps == Helps::SignIn);
        // A key can end before its time. The next one may still work.
        if is_refused && account.allows(part) && self.accounts.was_refused(&account)? {
            account = self.accounts.get(who.user, id)?;
            tried = self.try_in(&account, &[part], places).await;
        }
        let Some((_, kept)) = tried.got_in.pop() else {
            return Ok(OpenedAccount { account: self.about(who, &account).await?, problems: tried.problems });
        };
        account = self.accounts.change(who.user, id, |account| {
            account.uses.insert(kept.name.into(), kept.value);
            account.clone()
        })?;
        one.begin(who, &account).await?;
        self.tell(who.user);
        Ok(OpenedAccount { account: self.about(who, &account).await?, problems: vec![] })
    }

    /// Stops doing something with an account. What came from there disappears here, and nothing changes there. When it was
    /// the last thing, the hub forgets the account.
    pub async fn turn_off(&self, who: Who, id: Uuid, part: Part) -> Result<()> {
        let account = self.accounts.get(who.user, id)?;
        let one = self.part(part)?;
        if one.is_in(&account) {
            self.let_go(who, &account, &[part]).await?;
        }
        Ok(())
    }

    /// Forgets an account, and takes away what came from there.
    pub async fn remove(&self, who: Who, id: Uuid) -> Result<()> {
        let account = self.accounts.get(who.user, id)?;
        self.let_go(who, &account, &self.used(&account)).await
    }

    async fn let_go(&self, who: Who, account: &Account, parts: &[Part]) -> Result<()> {
        // First, so that nobody takes the end of a calendar here for the end of its events there.
        let left = self.accounts.change(who.user, account.id, |account| {
            self.parts.iter().filter(|part| parts.contains(&part.part())).for_each(|part| part.leave(account));
            account.clone()
        })?;
        let is_over = self.used(&left).is_empty();
        if is_over {
            self.accounts.remove(who.user, account.id)?;
        }
        for part in parts {
            self.part(*part)?.end(who, account).await?;
        }
        if is_over {
            self.accounts.give_back(&left).await;
        }
        self.tell(who.user);
        Ok(())
    }

    fn tell(&self, user: Uuid) {
        tell(&self.live, user);
    }
}

/// Tells somebody's apps that something about their accounts is different, or how it goes with one of them.
pub fn tell(live: &Live, user: Uuid) {
    for topic in [ACCOUNTS, NOTICES] {
        live.tell(To::User(user), topic);
    }
}

/// A new way into an account, and what it is good for.
struct Attempt {
    account: Account,
    /// Whether the account is here already.
    is_known: bool,
    /// What it is used for so far.
    used: Vec<Part>,
    wanted: Vec<Part>,
    tried: Tried,
}

impl Attempt {
    /// Whether the service let nobody in, and gave no other reason.
    fn is_wrong(&self) -> bool {
        self.tried.got_in.is_empty() && self.tried.problems.iter().any(|problem| problem.helps == Helps::SignIn)
    }

    /// What to tell somebody who got nothing of what they wanted.
    fn into_error(self) -> Error {
        let mut problems = self.tried.problems;
        problems.retain(|problem| self.wanted.contains(&problem.part));
        // A wrong password is wrong for everything, and says most.
        if let Some(wrong) = problems.iter().position(|problem| problem.helps == Helps::SignIn) {
            return Error::Invalid(problems.swap_remove(wrong).reason);
        }
        let mut reasons: Vec<String> = problems.into_iter().map(|problem| problem.reason).collect();
        reasons.dedup();
        Error::Invalid(reasons.join(". "))
    }
}

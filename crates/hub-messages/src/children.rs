//! A child is only in a chat with people outside the home if whoever manages the child has allowed them.
//!
//! A child who starts such a chat is refused, and the hub asks for permission. But somebody else can bring a child into a
//! chat too, or a stranger into a chat with a child, and it may be the hub of another home that keeps the chat. So all of
//! it goes on for the others, and the chat is locked for the child: it is there, but nothing of what is said in it leaves
//! the hub, and the child can't say anything. Once there is permission, the child gets everything that it has missed.
//!
//! Permission is for one person of another home, or for everybody there. Somebody who lets a home find the child, see
//! [`PEOPLE`](hub_protocol::homes::PEOPLE), has given it, too.

use std::collections::{HashMap, HashSet};

use hub_homes::FromHome;
use hub_live::To;
use hub_protocol::{
    HubKey,
    chats::{Address, CHATS, Change},
    children::{ChildArea, Lasts},
};
use hub_vault::{May, VaultError, Wish};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    Messages, MessagesError, Result, Sender,
    chats::{hold_archives, members_of},
    hub_key,
};

/// For how many people a child can ask at the same time.
const MOST_AT_ONCE: usize = 200;

/// What this home knows about those who are not part of it.
struct Outsiders {
    homes: HashMap<HubKey, FromHome>,
    /// People, with what they are called.
    names: HashMap<Address, String>,
    assistants: HashSet<Address>,
}

/// Somebody outside the home, as a permission has them.
struct Outsider {
    /// The hub knows it by this.
    key: String,
    what: String,
    details: String,
}

impl Outsiders {
    fn outsider(&self, who: Address) -> Outsider {
        let home = self.homes.get(&who.home).map(|home| &home.name);
        match (self.names.get(&who), home) {
            (Some(name), Some(home)) => Outsider {
                key: format!("{}/{}", who.home, who.account),
                what: format!("chat with {name}"),
                details: format!("From the home “{home}”"),
            },
            (_, Some(home)) => Outsider {
                key: who.home.to_string(),
                what: format!("chat with people from the home “{home}”"),
                details: "Their names aren't visible to your home".into(),
            },
            (_, None) => Outsider {
                key: who.home.to_string(),
                what: "chat with people from a home that isn't connected to yours".into(),
                details: String::new(),
            },
        }
    }
}

impl Outsider {
    fn wish(&self) -> Wish<'_> {
        Wish {
            area: ChildArea::Contacts,
            key: &self.key,
            what: &self.what,
            details: &self.details,
            lasts: Lasts::Always,
        }
    }
}

/// Keeps back what is in the archive of a child from the chats that are locked for it. What isn't locked any more goes to
/// the end, because its devices only ask for what is new.
pub(crate) async fn withhold(tx: &mut PgConnection, account: Uuid, locked: &[Uuid]) -> Result<()> {
    if locked.is_empty() {
        let is_free = sqlx::query_scalar("select not exists (select from archive where account = $1 and withheld)");
        if is_free.bind(account).fetch_one(&mut *tx).await? {
            return Ok(());
        }
    }
    // Nothing may come in between, or a device would think that it has it.
    hold_archives(&mut *tx, vec![account]).await?;
    for change in [
        "update archive set withheld = true where account = $1 and chat = any($2) and not withheld",
        "update archive set withheld = false, running = default where account = $1 and chat <> all($2) and withheld",
    ] {
        sqlx::query(change).bind(account).bind(locked).execute(&mut *tx).await?;
    }
    Ok(())
}

impl Messages {
    async fn outsiders(&self) -> Result<Outsiders> {
        let people = self.0.homes.people_elsewhere().await?.into_iter();
        let names = people.filter_map(|(home, person)| {
            let account = person.account?;
            Some((Address { home: home.key, account }, person.name))
        });
        let assistants: Vec<(Vec<u8>, Uuid)> =
            sqlx::query_as("select home, account from assistants").fetch_all(&self.0.pool).await?;
        let assistants = assistants.into_iter().map(|(home, account)| Address { home: hub_key(home), account });
        Ok(Outsiders {
            homes: self.0.homes.connected().into_iter().map(|home| (home.key, home)).collect(),
            names: names.collect(),
            assistants: assistants.collect(),
        })
    }

    /// The same, and asks homes about those that nobody here has heard of. One of them may be an assistant.
    async fn outsiders_in(&self, all: &[Address]) -> Result<Outsiders> {
        let outsiders = self.outsiders().await?;
        let is_new = |who: &&Address| !outsiders.names.contains_key(who) && !outsiders.assistants.contains(who);
        let homes: HashSet<HubKey> = all.iter().filter(is_new).map(|who| who.home).collect();
        for home in homes.iter().filter_map(|home| outsiders.homes.get(home)) {
            if let Err(error) = self.meet_people(home.id).await {
                tracing::debug!("The home of somebody in a chat with a child doesn't say who they are: {error}");
            }
        }
        if homes.is_empty() { Ok(outsiders) } else { self.outsiders().await }
    }

    /// Whether this child may be in a chat with somebody from outside. Asks nobody.
    async fn may_meet(&self, child: Uuid, who: Address, outsiders: &Outsiders) -> Result<bool> {
        if outsiders.assistants.contains(&who) {
            return Ok(true);
        }
        if let Some(home) = outsiders.homes.get(&who.home)
            && self.can_be_found(home.id, child).await?
        {
            return Ok(true);
        }
        // Also if their home has shown their name only since, or no longer does.
        for key in [format!("{}/{}", who.home, who.account), who.home.to_string()] {
            if self.0.vault.may(child, ChildArea::Contacts, &key).await? == May::Yes {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The chats in which a child has to wait for permission, of all of them or of one.
    pub async fn locked(&self, me: Address, only: Option<Uuid>) -> Result<HashSet<Uuid>> {
        if !self.lives_here(me) || !self.0.vault.is_child(me.account).await? {
            return Ok(HashSet::new());
        }
        let others: Vec<(Uuid, Vec<u8>, Uuid)> = sqlx::query_as(
            "select chat, home, account from members where home <> $1 and ($3 is null or chat = $3)
                 and chat in (select chat from members where home = $1 and account = $2)",
        )
        .bind(&me.home.0[..])
        .bind(me.account)
        .bind(only)
        .fetch_all(&self.0.pool)
        .await?;
        if others.is_empty() {
            return Ok(HashSet::new());
        }
        let outsiders = self.outsiders().await?;
        let mut known: HashMap<Address, bool> = HashMap::new();
        let mut locked = HashSet::new();
        for (chat, home, account) in others {
            let who = Address { home: hub_key(home), account };
            let may = match known.get(&who) {
                Some(may) => *may,
                None => self.may_meet(me.account, who, &outsiders).await?,
            };
            known.insert(who, may);
            if !may {
                locked.insert(chat);
            }
        }
        Ok(locked)
    }

    /// Before somebody here starts or changes a chat. A child has to have permission for everybody whom that brings
    /// together with it. Whoever manages a child gives it by adding the child or the other one.
    pub(crate) async fn may_bring_together(&self, me: Sender, chat: Uuid, change: &Change) -> Result<()> {
        let (here, elsewhere): (Vec<Address>, Vec<Address>) =
            change.members.iter().partition(|who| self.lives_here(**who));
        if elsewhere.is_empty() {
            return Ok(());
        }
        let before = members_of(&mut *self.0.pool.acquire().await?, chat).await?;
        let is_new = |one: &Address, other: &Address| !before.contains(one) || !before.contains(other);
        let mut outsiders = None;
        for child in here {
            if !self.0.vault.is_child(child.account).await? {
                continue;
            }
            let decides = self.0.vault.decides_for_account(me.address.account, child.account).await?;
            if child != me.address && !decides {
                continue;
            }
            let outsiders = match &mut outsiders {
                Some(known) => known,
                unknown => unknown.insert(self.outsiders().await?),
            };
            let mut refused = Ok(());
            for who in elsewhere.iter().filter(|who| is_new(&child, who)) {
                if self.may_meet(child.account, *who, outsiders).await? {
                    continue;
                }
                let outsider = outsiders.outsider(*who);
                if decides {
                    let (area, key) = (ChildArea::Contacts, &outsider.key);
                    self.0.vault.allow_child(me.address.account, child.account, area, key, &outsider.what).await?;
                    continue;
                }
                // An app tries again by itself, so this does not ask again after a no.
                match self.0.vault.may_or_ask(child.account, outsider.wish()).await? {
                    May::Yes => {}
                    // Goes on, to ask for all of them at once.
                    May::Ask => refused = refused.and(Err(VaultError::NeedsPermission)),
                    May::No => refused = Err(VaultError::NoPermission),
                }
            }
            refused?;
        }
        Ok(())
    }

    /// After somebody has come into a chat. Asks for the children in it.
    pub(crate) async fn ask_for_children(&self, chat: Uuid) -> Result<()> {
        let (here, elsewhere): (Vec<Address>, Vec<Address>) =
            self.members(chat).await?.into_iter().partition(|who| self.lives_here(*who));
        if elsewhere.is_empty() {
            return Ok(());
        }
        let mut outsiders = None;
        for child in here {
            if !self.0.vault.is_child(child.account).await? {
                continue;
            }
            let outsiders = match &mut outsiders {
                Some(known) => known,
                unknown => unknown.insert(self.outsiders_in(&elsewhere).await?),
            };
            for who in &elsewhere {
                if !self.may_meet(child.account, *who, outsiders).await? {
                    self.0.vault.may_or_ask(child.account, outsiders.outsider(*who).wish()).await?;
                }
            }
        }
        Ok(())
    }

    /// A child asks for permission to chat with these people, also if somebody has said no some time ago.
    pub async fn ask_for_contacts(&self, me: Sender, people: &[Address]) -> Result<()> {
        if people.len() > MOST_AT_ONCE {
            return Err(MessagesError::bad("These are too many people"));
        }
        let outsiders = self.outsiders().await?;
        let mut answer = Ok(());
        for who in people.iter().copied().filter(|who| !self.lives_here(*who)) {
            if self.may_meet(me.address.account, who, &outsiders).await? {
                continue;
            }
            match self.0.vault.child_may(me.address.account, outsiders.outsider(who).wish()).await {
                Ok(()) | Err(VaultError::NeedsPermission) => {}
                Err(error) => answer = Err(MessagesError::Vault(error)),
            }
        }
        answer
    }

    /// Guests come in with a link, so nobody knows who they are.
    pub(crate) async fn may_invite_guests(&self, me: Sender, chat: Uuid) -> Result<()> {
        if !self.lives_here(me.address) {
            return Ok(());
        }
        let wish = Wish {
            area: ChildArea::Contacts,
            key: &format!("guests/{chat}"),
            what: "invite guests to a call",
            details: "Anyone with the link can ask to join the call",
            lasts: Lasts::Hours,
        };
        Ok(self.0.vault.child_may(me.address.account, wish).await?)
    }

    /// Permissions of this child are different now.
    pub async fn permissions_changed(&self, child: Uuid) {
        self.0.live.tell(To::User(child), CHATS);
    }
}

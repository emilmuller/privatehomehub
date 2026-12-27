//! Hands new mail to the assistant, in the mailboxes where the person has turned on that it handles it.
//!
//! This part only says what came in and what the hub knows about it. What happens then is up to the assistant, and so is
//! telling the person: for these mailboxes the hub does not say by itself that something is new.

use std::collections::{BTreeMap, HashMap};

use futures::future::BoxFuture;
use hub_protocol::{
    ai::Autonomy,
    mail::{Doubt, FindNews, Kind, MailFile, MailNews},
};
use jiff::Timestamp;
use sqlx::{AssertSqlSafe, FromRow};
use uuid::Uuid;

use crate::{
    Mail, Reader, Result,
    store::{MAIL, MailRow, MailboxRow, Store, from_word},
    who::Who,
};

/// So many at once.
const MOST: i64 = 100;

/// The assistant, as far as it does something with mail by itself.
pub trait Handler: Send + Sync {
    /// How much it does by itself with the mail in this mailbox. From [`Autonomy::Suggests`] on it reads and sorts what is
    /// new and says what there is to do. Where it works freely, it handles each new mail.
    fn autonomy(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<Autonomy>>;

    /// Since when it does that in this mailbox. None if it does not.
    fn since(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<Option<Timestamp>>>;

    /// It gets a mail at most once, also if it is handed over again.
    fn take(&self, user: Uuid, mailbox: Uuid, mails: Vec<Handed>) -> BoxFuture<'_, anyhow::Result<()>>;

    /// The assistant has marked these mails as read, or somebody wants to have them unread after all.
    fn marked(&self, user: Uuid, mails: Vec<Uuid>, is_read: bool) -> BoxFuture<'_, anyhow::Result<()>>;

    /// They have marked mail from this address as unread again and again.
    fn wants_unread(&self, user: Uuid, mailbox: Uuid, address: String) -> BoxFuture<'_, anyhow::Result<()>>;

    /// The mailbox is gone.
    fn forget(&self, user: Uuid, mailbox: Uuid) -> BoxFuture<'_, anyhow::Result<()>>;
}

/// A new mail, for the assistant.
#[derive(Debug, Clone)]
pub struct Handed {
    pub mail: Uuid,
    pub thread: Uuid,
    /// Whom it is from, for people.
    pub from: String,
    /// Where it came from. They can choose any name for themselves.
    pub address: String,
    /// The same for a model, with what the hub knows about them.
    pub written_by: String,
    pub subject: String,
    pub text: String,
    /// What the hub knows about it, each in a line.
    pub facts: Vec<String>,
    pub at: Timestamp,
    /// Something speaks against whoever sent it.
    pub is_doubtful: bool,
    pub is_seen: bool,
    /// It would be worth a notification without the assistant.
    pub is_news: bool,
}

/// A mail that nobody has handed over yet, and how the hub has sorted its conversation.
#[derive(FromRow)]
struct New {
    #[sqlx(flatten)]
    mail: MailRow,
    kind: String,
    gist: Option<String>,
    is_in_inbox: bool,
    has_wrote: bool,
    has_invitation: bool,
}

impl New {
    fn handed(self, mailbox: &MailboxRow, known: &Who) -> Handed {
        let New { mail, kind, gist, has_wrote, has_invitation, .. } = self;
        let kind = from_word(&kind).unwrap_or(Kind::ForYou);
        let written_by = known.wrote(&mail);
        let mut facts = vec![match (mail.receivers.len() + mail.copied.len()).saturating_sub(1) {
            0 => format!("It came to {}.", mailbox.address),
            others => format!("It came to {} and {others} others.", mailbox.address),
        }];
        if !mail.files.is_empty() {
            let id = |file: &MailFile| format!("{}/{}", mail.id, file.index);
            let files = mail.files.iter().map(|file| format!("{} ({}, id {})", file.name, file.mime, id(file)));
            facts.push(format!("Files: {}", files.collect::<Vec<_>>().join(", ")));
        }
        if has_wrote {
            facts.push("The person has written in this conversation themselves.".into());
        }
        if has_invitation {
            facts.push(
                "It has an invitation for the calendar. The hub shows it, and puts it into the calendar once the person \
                 accepts, so that needs nothing more."
                    .into(),
            );
        }
        facts.push(
            match kind {
                Kind::ForYou => {
                    "The hub has sorted it as something for them. What they have to do because of it gets onto their to-do \
                     list by itself."
                }
                Kind::Updates => "The hub has sorted it as an update.",
                Kind::News => "The hub has sorted it as a newsletter or an offer.",
            }
            .into(),
        );
        facts.extend(gist.map(|gist| format!("In short: {gist}")));
        let doubts = if mail.is_vouched { &[] } else { mail.doubts.as_slice() };
        facts.extend(doubts.iter().map(|doubt| format!("Warning: {}", doubt.in_words())));
        let is_doubtful = doubts.iter().any(Doubt::is_grave);
        let mut sender = mail.sender.0.clone();
        if !is_doubtful {
            known.introduce([&mut sender]);
        }
        let mut text = mail.body;
        if !mail.quoted.trim().is_empty() {
            text += &format!("\n\nEarlier emails that it repeats:\n{}", mail.quoted);
        }
        Handed {
            mail: mail.id,
            thread: mail.thread,
            address: sender.address.clone(),
            written_by,
            // Whoever may be somebody else gets no name.
            from: if is_doubtful { sender.address } else { sender.called().to_owned() },
            subject: mail.subject,
            text,
            facts,
            at: mail.at.to_jiff(),
            is_doubtful,
            is_seen: mail.seen,
            is_news: kind == Kind::ForYou,
        }
    }
}

impl Store {
    /// Those that went through the rules, the oldest first.
    async fn to_hand_over(&self) -> Result<Vec<New>> {
        let query = format!(
            "select {MAIL}, t.kind, t.gist, t.roles @> '{{inbox}}' as is_in_inbox,
                 exists (select from mails e where e.thread = m.thread and e.is_mine and e.at < m.at) as has_wrote,
                 exists (select from invitations i where i.mail = m.id) as has_invitation
             from mails m join threads t on t.id = m.thread
             where m.is_to_hand_over and not m.is_fresh order by m.at limit $1"
        );
        Ok(sqlx::query_as(AssertSqlSafe(query)).bind(MOST).fetch_all(&self.pool).await?)
    }

    async fn is_handed_over(&self, mails: &[Uuid]) -> Result<()> {
        sqlx::query("update mails set is_to_hand_over = false where id = any($1)")
            .bind(mails)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

/// Whether a mail came in after the assistant was asked to handle what comes into its mailbox. This goes by when the hub got
/// it, because a mail can take hours, and says itself when it was sent.
pub(crate) fn is_handled(handled: &HashMap<Uuid, Timestamp>, mailbox: Uuid, mail: Uuid) -> bool {
    let got = mail.get_timestamp().map(|got| got.to_unix());
    let got = got.and_then(|(seconds, nanos)| Timestamp::new(seconds as i64, nanos as i32).ok());
    handled.get(&mailbox).is_some_and(|since| got.is_some_and(|got| got >= *since))
}

impl Mail {
    /// The mailboxes in which the assistant looks at what is new without being asked.
    pub(crate) async fn reads_by_itself(&self, user: Uuid, store: &Store) -> anyhow::Result<Vec<Uuid>> {
        let mut all = Vec::new();
        for mailbox in store.mailboxes().await? {
            let handler = &self.0.setup.handler;
            if mailbox.assistant && handler.autonomy(user, mailbox.id).await? > Autonomy::OnlyWhenAsked {
                all.push(mailbox.id);
            }
        }
        Ok(all)
    }

    /// Somebody wants the assistant to do more or less by itself. What it handles from now on begins at this moment.
    pub fn levels_changed(&self, user: Uuid) {
        if !self.is_used_by(user) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let store = this.store(user).await;
            let handled = async { anyhow::Ok(this.handled(user, &store?).await?) };
            if let Err(error) = handled.await {
                tracing::warn!("Mail does not know how much the assistant does by itself: {error:#}");
            }
            this.sort_soon(user);
        });
    }

    /// Since when the assistant handles new mail, for each mailbox where it does.
    async fn handled(&self, user: Uuid, store: &Store) -> anyhow::Result<HashMap<Uuid, Timestamp>> {
        let mut handled = HashMap::new();
        for mailbox in store.mailboxes().await? {
            if mailbox.assistant
                && let Some(since) = self.0.setup.handler.since(user, mailbox.id).await?
            {
                handled.insert(mailbox.id, since);
            }
        }
        Ok(handled)
    }

    pub(crate) async fn has_read_for_them(&self, user: Uuid, mails: Vec<Uuid>) {
        if !mails.is_empty()
            && let Err(error) = self.0.setup.handler.marked(user, mails, true).await
        {
            tracing::warn!("The assistant does not know what it has marked as read: {error:#}");
        }
    }

    /// Lets the assistant know what somebody would rather have seen themselves, so that it leaves such mail unread next time.
    pub(crate) async fn unread_again(&self, user: Uuid, store: &Store) {
        let tell = async {
            let mails = store.unread_again().await?;
            if !mails.is_empty() {
                self.0.setup.handler.marked(user, mails.clone(), false).await?;
                for (mailbox, address) in store.is_unread_again(&mails).await? {
                    self.0.setup.handler.wants_unread(user, mailbox, address).await?;
                }
            }
            anyhow::Ok(())
        };
        if let Err(error) = tell.await {
            tracing::warn!("The assistant does not know yet what is unread again: {error:#}");
        }
    }

    /// Everything that is new goes to the assistant, or is left alone where it does not handle it.
    pub(crate) async fn hand_over(&self, user: Uuid) -> anyhow::Result<()> {
        if !self.is_used_by(user) {
            return Ok(());
        }
        let store = self.store(user).await?;
        self.unread_again(user, &store).await;
        loop {
            let new = store.to_hand_over().await?;
            if new.is_empty() {
                return Ok(());
            }
            let all: Vec<Uuid> = new.iter().map(|one| one.mail.id).collect();
            let handled = self.handled(user, &store).await?;
            let known = self.who_for(user).await;
            let mailboxes: HashMap<Uuid, MailboxRow> =
                store.mailboxes().await?.into_iter().map(|mailbox| (mailbox.id, mailbox)).collect();
            let mut by_mailbox: BTreeMap<Uuid, Vec<Handed>> = BTreeMap::new();
            for one in new {
                let id = one.mail.mailbox;
                let is_new = is_handled(&handled, id, one.mail.id);
                // What a rule has put away needs nobody, and people know what they have sent to themselves.
                let Some(mailbox) = mailboxes.get(&id).filter(|_| is_new && one.is_in_inbox) else { continue };
                if one.mail.sender.address != mailbox.address {
                    by_mailbox.entry(id).or_default().push(one.handed(mailbox, &known));
                }
            }
            for (mailbox, mails) in by_mailbox {
                self.0.setup.handler.take(user, mailbox, mails).await?;
            }
            store.is_handed_over(&all).await?;
        }
    }

    pub async fn news(&self, reader: Reader, find: &FindNews) -> Result<MailNews> {
        let store = self.open(reader).await?;
        let handled = self.handled(reader.user, &store).await.unwrap_or_else(|error| {
            // Then they rather hear of something twice.
            tracing::warn!("Nobody knows whether the assistant handles new mail: {error:#}");
            HashMap::new()
        });
        let mut news = store.news(find, &handled).await?;
        if !news.mails.is_empty() {
            let who = self.who(reader).await;
            for mail in news.mails.iter_mut().filter(|mail| !mail.is_doubtful) {
                mail.from.known = who.of(&mail.from.address);
            }
        }
        Ok(news)
    }
}

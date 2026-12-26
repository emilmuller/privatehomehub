//! Finds mail whose sender pretends to be somebody else: from what the service of the mailbox says about it, and from whom
//! the person has had mail with before. The AI looks at the words of a mail when it sorts it.
//!
//! Nothing here is certain, so nothing happens with such a mail. The app only says what is wrong with it.

use std::{collections::BTreeSet, sync::LazyLock};

use hub_protocol::mail::{Author, Did, Doubt, Party};
use hub_sites::{are_alike, site_of_mail};
use regex_lite::Regex;
use sqlx::{FromRow, PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    Result,
    history::{By, note},
    store::{Store, refresh},
};

/// Whoever wrote this often is no stranger.
const OFTEN: i64 = 3;

/// Somebody the person has had mail with.
#[derive(Debug, Clone, FromRow)]
pub struct Known {
    address: String,
    name: String,
    /// Whether the person wrote to them.
    is_friend: bool,
}

static ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\w.+-]+@(?:[\w-]+\.)+[\w-]+").expect("the pattern is right"));

/// The words of a name, in whatever order somebody writes them.
fn words_of(name: &str) -> BTreeSet<String> {
    name.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect()
}

/// Whether anybody can have an address at a site, so that the same site does not mean the same people.
fn is_for_everybody(site: &str) -> bool {
    const SERVICES: [&str; 27] = [
        "aol",
        "fastmail",
        "gmail",
        "gmx",
        "googlemail",
        "hey",
        "hotmail",
        "icloud",
        "live",
        "mac",
        "mail",
        "me",
        "msn",
        "online",
        "outlook",
        "pm",
        "proton",
        "protonmail",
        "t-online",
        "tuta",
        "tutanota",
        "web",
        "yahoo",
        "yandex",
        "ymail",
        "zoho",
        "comcast",
    ];
    SERVICES.contains(&site.split('.').next().unwrap_or_default())
}

/// What speaks against a mail, the worst first. `known` are those the person has had more than a little mail with.
fn doubts(from: &Party, is_proven: Option<bool>, is_automatic: bool, is_vouched: bool, known: &[Known]) -> Vec<Doubt> {
    let Some(site) = site_of_mail(&from.address) else { return vec![] };
    let mut doubts = vec![];
    if is_proven == Some(false) {
        doubts.push(Doubt::Forged { site: site.clone() });
    }
    // Whoever is known has the address that the person knows.
    if is_vouched || known.iter().any(|one| one.address == from.address) {
        return doubts;
    }
    let is_proven = is_proven == Some(true);
    // Services that send for others say so.
    if let Some(shown) = ADDRESS.find(&from.name).filter(|_| !(is_proven && from.name.contains(" via ")))
        && site_of_mail(shown.as_str()).is_some_and(|other| other != site)
    {
        doubts.push(Doubt::OtherName { shown: shown.as_str().to_lowercase() });
    }
    let mut sites = known.iter().filter_map(|one| site_of_mail(&one.address));
    if let Some(other) = sites.find(|other| are_alike(&site, other)) {
        doubts.push(Doubt::LooksLike { site: site.clone(), known: other });
    }
    let name = words_of(&from.name);
    // Companies have many addresses, and prove that they are theirs.
    if doubts.is_empty() && !name.is_empty() && !(is_automatic && is_proven) {
        let is_same = |one: &&Known| {
            let is_near = site_of_mail(&one.address).is_some_and(|other| other == site) && !is_for_everybody(&site);
            // Many people are called Kari. Only few of them are somebody the person writes to.
            !is_near && (name.len() > 1 || one.is_friend) && words_of(&one.name) == name
        };
        if let Some(one) = known.iter().filter(is_same).max_by_key(|one| one.is_friend) {
            doubts.push(Doubt::NewAddress { known: one.address.clone() });
        }
    }
    doubts.sort();
    doubts
}

/// What is looked at closely, and what was found the last time.
#[derive(FromRow)]
struct Recent {
    id: Uuid,
    thread: Uuid,
    sender: Json<Party>,
    is_proven: Option<bool>,
    is_automatic: bool,
    doubts: Json<Vec<Doubt>>,
    /// Whether the person said that this address is fine.
    is_fine: bool,
}

impl Store {
    /// Everybody whose mail is nothing new. Whoever only came with a wrong name or a wrong address is not among them, not
    /// even after the person fell for it and answered.
    async fn acquainted(&self) -> Result<Vec<Known>> {
        Ok(sqlx::query_as(
            "with strangers as (
                 select lower(sender ->> 'address') as address, min(at) as since from mails
                 where doubts <> '[]' and not is_vouched and not is_mine
                     and doubts @? '$[*] ? (@.why == \"looks_like\" || @.why == \"other_name\" || @.why == \"new_address\")'
                 group by 1
             )
             select address, (array_agg(name order by name <> '' desc, last_at desc))[1] as name,
                 sum(written) > 0 as is_friend
             from acquaintances left join strangers using (address)
             group by address, since
             having (sum(written) > 0 or sum(heard) >= $1) and (since is null or min(first_at) < since)",
        )
        .bind(OFTEN)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Looks closely at the mail of the last days, and says whether anything about it is different now. The hub knows whom
    /// the person knows only after all mail of a new mailbox is here, so it looks more than once.
    /// `contacts` are the names and addresses of whom the person knows, whether they ever had mail with them or not.
    pub async fn look_closely(&self, contacts: &[(String, String)]) -> Result<bool> {
        let recent: Vec<Recent> = sqlx::query_as(
            "select id, thread, sender, is_proven, is_automatic, doubts,
                 exists (select from vouched where address = lower(sender ->> 'address')) as is_fine
             from mails where not is_mine and not is_vouched and at > now() - interval '3 days'",
        )
        .fetch_all(&self.pool)
        .await?;
        if recent.is_empty() {
            return Ok(false);
        }
        let mut known = self.acquainted().await?;
        let contacts = contacts.iter().cloned();
        known.extend(contacts.map(|(name, address)| Known { address, name, is_friend: true }));
        let mut tx = self.pool.begin().await?;
        let mut threads = vec![];
        for mail in recent {
            let from = Party { address: mail.sender.address.to_lowercase(), ..mail.sender.0 };
            let mut found = doubts(&from, mail.is_proven, mail.is_automatic, mail.is_fine, &known);
            // That comes from the AI.
            if mail.doubts.contains(&Doubt::Scam) {
                found.insert(0, Doubt::Scam);
            }
            if found == mail.doubts.0 {
                continue;
            }
            let words: Vec<String> = found.iter().map(Doubt::in_words).collect();
            let deed = By::new(Author::Hub).because(words.join(" ")).did(vec![Did::Suspected(!found.is_empty())]);
            sqlx::query("update mails set doubts = $2 where id = $1")
                .bind(mail.id)
                .bind(Json(found))
                .execute(&mut *tx)
                .await?;
            note(&mut tx, &[mail.thread], &deed).await?;
            threads.push(mail.thread);
        }
        refresh(&mut tx, &threads).await?;
        tx.commit().await?;
        Ok(!threads.is_empty())
    }

    /// Whether a draft would go to somebody who most likely pretends to be somebody else: it answers such a mail, or goes to
    /// the address of one. Whose address was only used by somebody else is fine.
    pub async fn goes_to_suspicious(&self, answers: Option<Uuid>, to: &[String]) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "select exists (
                 select from mails m, jsonb_array_elements(m.doubts) d
                 where not m.is_mine and not m.is_vouched and (
                     m.id = $1 and d ->> 'why' <> 'new_address'
                     or lower(m.sender ->> 'address') = any($2) and d ->> 'why' not in ('new_address', 'forged')))",
        )
        .bind(answers)
        .bind(to.iter().map(|address| address.to_lowercase()).collect::<Vec<_>>())
        .fetch_one(&self.pool)
        .await?)
    }
}

/// The AI thinks that the newest mail of others in a conversation is a scam.
pub async fn is_scam(tx: &mut PgConnection, thread: Uuid) -> Result<()> {
    sqlx::query(
        "update mails set doubts = $2 || doubts
         where id = (select id from mails where thread = $1 and not is_mine order by at desc limit 1)
             and not doubts @> $2",
    )
    .bind(thread)
    .bind(Json([Doubt::Scam]))
    .execute(&mut *tx)
    .await?;
    refresh(tx, &[thread]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Vec<Known> {
        let known =
            |address: &str, name: &str, is_friend| Known { address: address.into(), name: name.into(), is_friend };
        vec![
            known("rose@bergs.example", "Mormor Rose", true),
            known("kari.holm@gmail.com", "Kari Holm", true),
            known("no-reply@posten.no", "Posten", false),
            known("office@nordvang.no", "Nordvang School", false),
            known("mamma@gmail.com", "Mamma", true),
        ]
    }

    fn found(name: &str, address: &str) -> Vec<Doubt> {
        doubts(&Party::new(name, address), None, false, false, &known())
    }

    #[test]
    fn somebody_with_a_known_name_has_a_new_address() {
        let rose = Doubt::NewAddress { known: "rose@bergs.example".into() };
        assert_eq!(found("Mormor Rose", "rose1948@gmail.com"), [rose.clone()]);
        assert_eq!(found("Rose, Mormor", "rose1948@gmail.com"), [rose]);
        // Two people at a service that is for everybody are not the same.
        assert_eq!(
            found("Kari Holm", "karl.holm@gmail.com"),
            [Doubt::NewAddress { known: "kari.holm@gmail.com".into() }]
        );
        // This is how it often begins.
        assert_eq!(found("Mamma", "a81723@outlook.com"), [Doubt::NewAddress { known: "mamma@gmail.com".into() }]);
        for (name, address) in [
            ("Mormor Rose", "rose@bergs.example"),
            ("Nordvang School", "3b@nordvang.no"),
            // Many companies have a name of one word, and the person never writes to them.
            ("Posten", "info@bring.no"),
            ("Tove Nygård", "tove@skogveien.no"),
            ("", "somebody@gmail.com"),
        ] {
            assert_eq!(found(name, address), [], "{name} {address}");
        }
    }

    #[test]
    fn sites_and_names_that_only_look_right() {
        let alike = Doubt::LooksLike { site: "p0sten.no".into(), known: "posten.no".into() };
        assert_eq!(found("Posten", "no-reply@p0sten.no"), [alike]);
        let other = Doubt::OtherName { shown: "support@bank.no".into() };
        assert_eq!(found("Support@bank.no", "x81@mailer.xyz"), [other]);
        assert_eq!(found("kari@bank.no", "kari@mail.bank.no"), []);
    }

    #[test]
    fn what_the_service_says_counts_even_for_friends() {
        let from = |address: &str| Party::new("Mormor Rose", address);
        let forged = Doubt::Forged { site: "bergs.example".into() };
        assert_eq!(doubts(&from("rose@bergs.example"), Some(false), false, true, &known()), [forged]);
        assert_eq!(doubts(&from("rose1948@gmail.com"), Some(true), false, true, &known()), []);
        // A company that proves who it is may write from wherever it likes.
        assert_eq!(doubts(&from("news@rose.example"), Some(true), true, false, &known()), []);
        // Services that send for others.
        let docs = Party::new("kari@holm.no via Documents", "share@docs.example");
        assert_eq!(doubts(&docs, Some(true), true, false, &known()), []);
        assert_eq!(doubts(&docs, None, true, false, &known()), [Doubt::OtherName { shown: "kari@holm.no".into() }]);
    }
}

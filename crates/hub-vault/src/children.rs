//! What a child account may do without permission, and what it has asked for.
//!
//! The parts of the hub call [`Vault::child_may`] before a child does something that somebody else may have to decide.
//! It asks for permission by itself, so no app needs a form for it. This is not in the family's data, because it says
//! who may decide for somebody, and the AI cannot change that.

use hub_live::To;
use hub_protocol::{
    Role,
    children::{
        AreaRule, ChildAnswer, ChildArea, ChildPermissions, ChildRequest, ChildRule, HOURS, Lasts, PERMISSIONS,
    },
    notices::NOTICES,
};
use jiff::Timestamp;
use jiff_sqlx::Timestamp as SqlTimestamp;
use sqlx::FromRow;
use uuid::Uuid;

use crate::{Result, SignedInDevice, Vault, VaultError, event, role_from};

/// More of it is not on any page.
const LONGEST_WHAT: usize = 200;
const LONGEST_DETAILS: usize = 1000;

/// Something that a child wants to do.
#[derive(Debug, Clone, Copy)]
pub struct Wish<'a> {
    pub area: ChildArea,
    /// What the hub knows it by. As long as there is an answer for it, nobody is asked again.
    pub key: &'a str,
    /// For after "Leo wants to", see [`ChildRequest::what`].
    pub what: &'a str,
    pub details: &'a str,
    pub lasts: Lasts,
}

/// Whether somebody may do something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum May {
    Yes,
    /// Whoever manages them has to decide first.
    Ask,
    No,
}

/// How the database writes an area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AreaText(ChildArea);

impl From<String> for AreaText {
    fn from(text: String) -> Self {
        Self(ChildArea::ALL.into_iter().find(|area| area_text(*area) == text).unwrap_or(ChildArea::Other))
    }
}

fn area_text(area: ChildArea) -> &'static str {
    match area {
        ChildArea::Contacts => "contacts",
        ChildArea::Sharing => "sharing",
        ChildArea::Connections => "connections",
        ChildArea::Websites => "websites",
        ChildArea::Devices => "devices",
        ChildArea::Other => "other",
    }
}

fn rule_text(rule: ChildRule) -> &'static str {
    match rule {
        ChildRule::Ask => "ask",
        ChildRule::Allow => "allow",
        ChildRule::Deny => "deny",
    }
}

/// Anything unknown gets the least rights.
fn rule_from(text: &str) -> ChildRule {
    match text {
        "allow" => ChildRule::Allow,
        "ask" => ChildRule::Ask,
        _ => ChildRule::Deny,
    }
}

fn lasts_text(lasts: Lasts) -> &'static str {
    match lasts {
        Lasts::Once => "once",
        Lasts::Hours => "hours",
        Lasts::Always => "always",
    }
}

fn lasts_from(text: &str) -> Lasts {
    match text {
        "always" => Lasts::Always,
        "hours" => Lasts::Hours,
        _ => Lasts::Once,
    }
}

/// Somebody has to look after a child now.
#[derive(Debug, Clone, FromRow)]
pub struct SentAlert {
    pub id: Uuid,
    /// What is the matter, in the word of whoever sent it.
    pub danger: String,
    #[sqlx(try_from = "SqlTimestamp")]
    pub sent_at: Timestamp,
}

#[derive(FromRow)]
struct RequestRow {
    id: Uuid,
    #[sqlx(try_from = "String")]
    area: AreaText,
    what: String,
    details: String,
    lasts: String,
    asked_at: SqlTimestamp,
    is_allowed: Option<bool>,
    answered_by: Option<Uuid>,
    answered_at: Option<SqlTimestamp>,
    until: Option<SqlTimestamp>,
}

impl From<RequestRow> for ChildRequest {
    fn from(row: RequestRow) -> Self {
        let answer = row.is_allowed.zip(row.answered_at).map(|(is_allowed, at)| ChildAnswer {
            is_allowed,
            by: row.answered_by,
            at: at.to_jiff(),
            until: row.until.map(SqlTimestamp::to_jiff),
        });
        Self {
            id: row.id,
            area: row.area.0,
            what: row.what,
            details: row.details,
            lasts: lasts_from(&row.lasts),
            at: row.asked_at.to_jiff(),
            answer,
        }
    }
}

/// What stands in the way of a wish, or nothing.
#[derive(FromRow)]
struct Standing {
    role: String,
    rule: Option<String>,
    /// The answer to the last request, if it still counts.
    is_allowed: Option<bool>,
    waits: bool,
    /// Whether it was answered so long ago that the child can ask again.
    is_old: bool,
}

impl Standing {
    fn rule(&self) -> ChildRule {
        self.rule.as_deref().map(rule_from).unwrap_or_default()
    }

    /// What somebody has said about this one thing counts more than the rule for all of its kind.
    fn may(&self) -> May {
        if role_from(&self.role) != Role::Child || self.is_allowed == Some(true) {
            return May::Yes;
        }
        match self.rule() {
            ChildRule::Allow => May::Yes,
            ChildRule::Deny => May::No,
            ChildRule::Ask if self.is_allowed == Some(false) => May::No,
            ChildRule::Ask => May::Ask,
        }
    }
}

fn shortened(text: &str, longest: usize) -> String {
    match text.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

impl Vault {
    async fn standing(&self, user: Uuid, area: ChildArea, key: &str) -> Result<Standing> {
        sqlx::query_as(
            "select role, rule,
                    case when until is null or until > now() then is_allowed end as is_allowed,
                    request.id is not null and answered_at is null as waits,
                    coalesce(answered_at < now() - make_interval(hours => $4), false) as is_old
             from accounts
             left join child_rules rule on rule.user_id = accounts.id and rule.area = $2
             left join child_requests request on request.user_id = accounts.id and request.area = $2 and key = $3
             where accounts.id = $1",
        )
        .bind(user)
        .bind(area_text(area))
        .bind(key)
        .bind(HOURS as i32)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(VaultError::NotFound)
    }

    pub async fn is_child(&self, user: Uuid) -> Result<bool> {
        let is_child = sqlx::query_scalar("select exists (select from accounts where id = $1 and role = 'child')");
        Ok(is_child.bind(user).fetch_one(&self.pool).await?)
    }

    /// Whether somebody may do this. Everybody may, except for children. Asks nobody.
    pub async fn may(&self, user: Uuid, area: ChildArea, key: &str) -> Result<May> {
        Ok(self.standing(user, area, key).await?.may())
    }

    /// The same, and asks whoever manages the child if it is up to them. For what others do with the child, such as adding
    /// it to a chat. A no stays a no.
    pub async fn may_or_ask(&self, user: Uuid, wish: Wish<'_>) -> Result<May> {
        let standing = self.standing(user, wish.area, wish.key).await?;
        let may = standing.may();
        if may == May::Ask && !standing.waits {
            self.ask(user, wish).await?;
        }
        Ok(may)
    }

    /// The same for something that somebody is about to do, where nothing but a yes is good enough. The error tells them
    /// what is the matter. A day after a no, they can ask again.
    pub async fn child_may(&self, user: Uuid, wish: Wish<'_>) -> Result<()> {
        let standing = self.standing(user, wish.area, wish.key).await?;
        match standing.may() {
            May::Yes => return Ok(()),
            May::No if !(standing.is_old && standing.rule() == ChildRule::Ask) => return Err(VaultError::NoPermission),
            May::Ask if standing.waits => {}
            May::Ask | May::No => self.ask(user, wish).await?,
        }
        Err(VaultError::NeedsPermission)
    }

    /// Takes the place of the last request for the same.
    async fn ask(&self, user: Uuid, wish: Wish<'_>) -> Result<()> {
        sqlx::query(
            "insert into child_requests (id, user_id, area, key, what, details, lasts)
             values ($1, $2, $3, $4, $5, $6, $7)
             on conflict (user_id, area, key) do update set id = excluded.id, what = excluded.what,
                 details = excluded.details, lasts = excluded.lasts, asked_at = now(), is_allowed = null,
                 answered_by = null, answered_at = null, until = null",
        )
        .bind(Uuid::now_v7())
        .bind(user)
        .bind(area_text(wish.area))
        .bind(wish.key)
        .bind(shortened(wish.what, LONGEST_WHAT))
        .bind(shortened(wish.details, LONGEST_DETAILS))
        .bind(lasts_text(wish.lasts))
        .execute(&self.pool)
        .await?;
        self.permissions_changed(user).await
    }

    /// Rules and requests of a child, without alerts. Everybody else has none.
    pub async fn child_permissions(&self, person: Uuid) -> Result<ChildPermissions> {
        let user = self.child(person).await?;
        let rules: Vec<(String, String)> = sqlx::query_as("select area, rule from child_rules where user_id = $1")
            .bind(user)
            .fetch_all(&self.pool)
            .await?;
        let rule = |area| {
            let rule = rules.iter().find(|(its, _)| its == area_text(area));
            AreaRule { area, rule: rule.map(|(_, rule)| rule_from(rule)).unwrap_or_default() }
        };
        let requests: Vec<RequestRow> = sqlx::query_as(
            "select child_requests.id, area, what, details, lasts, asked_at, is_allowed, answered_at, until,
                    accounts.person_id as answered_by
             from child_requests left join accounts on accounts.id = answered_by
             where user_id = $1 and (until is null or until > now()) order by asked_at desc, child_requests.id desc",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await?;
        Ok(ChildPermissions {
            person,
            rules: ChildArea::ALL.map(rule).to_vec(),
            requests: requests.into_iter().map(ChildRequest::from).collect(),
            alerts: Vec::new(),
        })
    }

    /// The people with a child account that somebody manages.
    pub async fn children_of(&self, user: Uuid) -> Result<Vec<Uuid>> {
        let children: Vec<Uuid> =
            sqlx::query_scalar("select person_id from accounts where role = 'child' order by created_at, id")
                .fetch_all(&self.pool)
                .await?;
        let managed = self.decides_for(user, &children).await?;
        Ok(children.into_iter().filter(|child| managed.contains(child)).collect())
    }

    /// The accounts of those who decide for a child.
    pub async fn deciders(&self, child: Uuid) -> Result<Vec<Uuid>> {
        let named: Vec<Uuid> = sqlx::query_scalar(
            "select carer.id from accounts child join carers on carers.person_id = child.person_id
             join accounts carer on carer.id = carers.user_id where child.id = $1 order by carer.created_at, carer.id",
        )
        .bind(child)
        .fetch_all(&self.pool)
        .await?;
        if !named.is_empty() {
            return Ok(named);
        }
        // The same who decide then in `decides_for`.
        let in_charge = "select id from accounts where role in ('owner', 'administrator') order by created_at, id";
        Ok(sqlx::query_scalar(in_charge).fetch_all(&self.pool).await?)
    }

    /// Also answers what the child has asked for of this kind. Returns the account of the child.
    pub async fn set_child_rule(
        &self,
        by: &SignedInDevice,
        person: Uuid,
        area: ChildArea,
        rule: ChildRule,
    ) -> Result<Uuid> {
        let user = self.managed_child(by, person).await?;
        if !ChildArea::ALL.contains(&area) {
            return Err(VaultError::NotFound);
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "insert into child_rules (user_id, area, rule) values ($1, $2, $3)
             on conflict (user_id, area) do update set rule = excluded.rule",
        )
        .bind(user)
        .bind(area_text(area))
        .bind(rule_text(rule))
        .execute(&mut *tx)
        .await?;
        if rule != ChildRule::Ask {
            let waiting = "delete from child_requests where user_id = $1 and area = $2 and answered_at is null";
            sqlx::query(waiting).bind(user).bind(area_text(area)).execute(&mut *tx).await?;
        }
        event(&mut tx, user, "child rule", &format!("{} {} by {}", area_text(area), rule_text(rule), by.username))
            .await?;
        tx.commit().await?;
        self.permissions_changed(user).await?;
        Ok(user)
    }

    /// Somebody who manages the child allows or denies what it has asked for. An earlier answer is replaced.
    /// Returns the account of the child.
    pub async fn answer_child(
        &self,
        by: &SignedInDevice,
        person: Uuid,
        request: Uuid,
        is_allowed: bool,
    ) -> Result<Uuid> {
        let user = self.managed_child(by, person).await?;
        let mut tx = self.pool.begin().await?;
        let (area, key): (String, String) = sqlx::query_as(
            "update child_requests set is_allowed = $3, answered_by = $4, answered_at = now(),
                    until = case when lasts = 'always' then null else now() + make_interval(hours => $5) end
             where user_id = $1 and id = $2 returning area, key",
        )
        .bind(user)
        .bind(request)
        .bind(is_allowed)
        .bind(by.user_id)
        .bind(HOURS as i32)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VaultError::NotFound)?;
        let answer = if is_allowed { "child request allowed" } else { "child request denied" };
        event(&mut tx, user, answer, &format!("{area} {key} by {}", by.username)).await?;
        tx.commit().await?;
        self.permissions_changed(user).await?;
        Ok(user)
    }

    /// Allows something for good that the child has not asked for, such as a chat that somebody who manages it has added
    /// it to.
    pub async fn allow_child(&self, by: Uuid, child: Uuid, area: ChildArea, key: &str, what: &str) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "insert into child_requests (id, user_id, area, key, what, details, lasts, is_allowed, answered_by, answered_at)
             values ($1, $2, $3, $4, $5, '', 'always', true, $6, now())
             on conflict (user_id, area, key) do update set is_allowed = true, lasts = 'always',
                 answered_by = excluded.answered_by, answered_at = now(), until = null",
        )
        .bind(Uuid::now_v7())
        .bind(child)
        .bind(area_text(area))
        .bind(key)
        .bind(shortened(what, LONGEST_WHAT))
        .bind(by)
        .execute(&mut *tx)
        .await?;
        event(&mut tx, child, "child request allowed", &format!("{} {key} by {by}", area_text(area))).await?;
        tx.commit().await?;
        self.permissions_changed(child).await
    }

    /// The child does not want it any more. An answer stays.
    pub async fn withdraw_child_request(&self, child: Uuid, request: Uuid) -> Result<()> {
        let withdrawn = "delete from child_requests where user_id = $1 and id = $2 and answered_at is null";
        let withdrawn = sqlx::query(withdrawn).bind(child).bind(request).execute(&self.pool).await?;
        if withdrawn.rows_affected() == 0 {
            return Err(VaultError::NotFound);
        }
        self.permissions_changed(child).await
    }

    /// It has happened, or nobody waits for an answer any more. What was allowed for one time is not for another one.
    pub async fn wish_is_over(&self, child: Uuid, area: ChildArea, key: &str) -> Result<()> {
        let over = sqlx::query(
            "delete from child_requests where user_id = $1 and area = $2 and key = $3
                 and (answered_at is null or is_allowed and lasts = 'once')",
        );
        let over = over.bind(child).bind(area_text(area)).bind(key).execute(&self.pool).await?;
        if over.rows_affected() > 0 {
            self.permissions_changed(child).await?;
        }
        Ok(())
    }

    /// Alerts whoever manages a child. False if they had the same alert a moment ago. They may have calmed the child and
    /// gone away since, so the moment is short: one alert too many costs less than one that is missing.
    pub async fn alert_about_child(&self, child: Uuid, danger: &str) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let sent = sqlx::query(
            "insert into child_alerts (id, user_id, danger)
             select $1, id, $3 from accounts where id = $2 and role = 'child' and not exists (
                 select from child_alerts where user_id = $2 and danger = $3 and sent_at > now() - interval '10 minutes')",
        );
        let sent = sent.bind(Uuid::now_v7()).bind(child).bind(danger).execute(&mut *tx).await?;
        if sent.rows_affected() == 0 {
            return Ok(false);
        }
        event(&mut tx, child, "child alert", danger).await?;
        tx.commit().await?;
        self.permissions_changed(child).await?;
        Ok(true)
    }

    /// The alerts of the last week, the newest first.
    pub async fn alerts_about_child(&self, person: Uuid) -> Result<Vec<SentAlert>> {
        let alerts = "select child_alerts.id, danger, sent_at from child_alerts join accounts on accounts.id = user_id
                      where person_id = $1 and sent_at > now() - interval '7 days' order by sent_at desc";
        Ok(sqlx::query_as(alerts).bind(person).fetch_all(&self.pool).await?)
    }

    /// The account of somebody, if it is a child's.
    pub(crate) async fn child(&self, person: Uuid) -> Result<Uuid> {
        sqlx::query_scalar("select id from accounts where person_id = $1 and role = 'child'")
            .bind(person)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(VaultError::NotFound)
    }

    async fn managed_child(&self, by: &SignedInDevice, person: Uuid) -> Result<Uuid> {
        let user = self.child(person).await?;
        // Nobody decides for a child account but others, so this keeps out the child, too.
        if self.decides_for(by.user_id, &[person]).await?.is_empty() { Err(VaultError::NotFound) } else { Ok(user) }
    }

    async fn permissions_changed(&self, child: Uuid) -> Result<()> {
        self.tell_about_permissions(self.deciders(child).await?.into_iter().chain([child]));
        Ok(())
    }

    pub(crate) fn tell_about_permissions(&self, users: impl Iterator<Item = Uuid>) {
        for user in users {
            self.live.tell(To::User(user), PERMISSIONS);
            self.live.tell(To::User(user), NOTICES);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standing(role: &str, rule: Option<&str>, is_allowed: Option<bool>) -> May {
        let rule = rule.map(Into::into);
        Standing { role: role.into(), rule, is_allowed, waits: false, is_old: false }.may()
    }

    #[test]
    fn only_children_need_permission() {
        assert_eq!(standing("member", Some("deny"), None), May::Yes);
        assert_eq!(standing("child", None, None), May::Ask);
        assert_eq!(standing("child", Some("allow"), None), May::Yes);
        assert_eq!(standing("child", Some("deny"), None), May::No);
    }

    #[test]
    fn an_answer_counts_more_than_the_rule() {
        assert_eq!(standing("child", Some("deny"), Some(true)), May::Yes);
        assert_eq!(standing("child", None, Some(false)), May::No);
        assert_eq!(standing("child", Some("allow"), Some(false)), May::Yes, "it was allowed for all since");
    }
}

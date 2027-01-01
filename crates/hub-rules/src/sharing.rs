//! Who can see an automation. Whoever made it can choose somebody else, and it moves there with all of its versions.

use futures::future::BoxFuture;
use hub_home::{Moving, may_move, move_between, why_stays};
use hub_homes::{HomesError, Shareable, Sharer, Thing};
use hub_protocol::{Audience, homes::AUTOMATIONS};
use uuid::Uuid;

use crate::{Automations, Kept, Result, RulesError, Who, compile, may_change, store};

impl Automations {
    /// The names of these, and who can see each. Those that are gone or not for this person are missing.
    pub async fn named(&self, user: Uuid, person: Uuid, ids: &[Uuid]) -> Result<Vec<(Audience, Uuid, String)>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let who = self.somebody(user, person, false, false).await?;
        let all = self.all(&who).await?.into_iter().filter(|kept| ids.contains(&kept.row.automation));
        Ok(all.map(|Kept { audience, row, .. }| (audience, row.automation, row.name)).collect())
    }

    async fn sharer(&self, Sharer { account, person }: Sharer) -> Result<Who> {
        let is_child = self.0.vault.is_child(account).await.map_err(|error| RulesError::Refused(error.to_string()))?;
        self.somebody(account, person, is_child, false).await
    }

    /// Lets these people see an automation from now on, and nobody else.
    async fn move_to(&self, sharer: Sharer, id: Uuid, audience: Audience) -> Result<()> {
        let _changing = self.0.changing.lock().await;
        let who = self.sharer(sharer).await?;
        let kept = self.one(&who, id).await?;
        if kept.audience == audience {
            return Ok(());
        }
        may_change(&who, kept.audience)?;
        may_change(&who, audience)?;
        let (_, to) = who.sees.iter().find(|(its, _)| *its == audience).ok_or(RulesError::NotFound)?;
        let made_by = store::made_by(&kept.home, id).await?;
        may_move(self.0.private.circles(), made_by, sharer.person, kept.audience, audience)?;
        self.fits(&who, &kept, self.owner(&who, audience).await?).await?;
        let moving = Moving { rows: vec![("house_automations", "automation", id)], ..Moving::default() };
        move_between(&kept.home, to, &moving).await?;
        self.sync().await
    }

    /// Whether it finds everything there that it uses, and nothing is left without it that uses it.
    async fn fits(&self, who: &Who, Kept { row, .. }: &Kept, there: Option<Uuid>) -> Result<()> {
        let all = self.everything().await?;
        let known = self.all(who).await?;
        // What somebody else has for themselves stays unknown.
        let called = |id| known.iter().find(|kept| kept.row.automation == id).map(|kept| kept.row.name.as_str());
        let imports = |code: &str| compile(code, |_| true).map(|compiled| compiled.imports).unwrap_or_default();
        let sees = |owner: Option<Uuid>, other: Option<Uuid>| other.is_none() || other == owner;
        let uses = imports(&row.code);
        for (owner, other) in all.iter().filter(|(_, other)| other.automation != row.automation) {
            if uses.contains(&other.file) && !sees(there, *owner) {
                let name = called(other.automation).unwrap_or(&other.file);
                return Err(RulesError::Refused(format!("It uses “{name}”, so change who can see that first")));
            }
            if imports(&other.code).contains(&row.file) && !sees(*owner, there) {
                let name = called(other.automation).map(|name| format!("“{name}”"));
                let name = name.unwrap_or_else(|| "A private automation of someone else".into());
                return Err(RulesError::Refused(format!("{name} uses it and wouldn't work any more")));
            }
        }
        Ok(())
    }
}

impl From<RulesError> for HomesError {
    fn from(error: RulesError) -> Self {
        match error {
            RulesError::NotFound => Self::NotFound,
            RulesError::Refused(why) | RulesError::Home(hub_home::HomeError::Stays(why)) => Self::Refused(why),
            other => Self::Thing(other.into()),
        }
    }
}

impl Shareable for Automations {
    fn area(&self) -> &'static str {
        AUTOMATIONS
    }

    fn thing<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<Thing>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let who = self.sharer(sharer).await?;
            let kept = match self.one(&who, id).await {
                Err(RulesError::NotFound) => return Ok(None),
                found => found?,
            };
            Ok(Some(Thing {
                can_move: may_change(&who, kept.audience).is_ok(),
                name: kept.row.name,
                icon: None,
                ways: vec![],
                audience: kept.audience,
                state: String::new(),
                shows: vec![],
            }))
        })
    }

    fn why_stays<'a>(&'a self, sharer: Sharer, item: &'a str) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        Box::pin(async move {
            let Ok(id) = item.parse() else { return Ok(None) };
            let kept = self.one(&self.sharer(sharer).await?, id).await?;
            Ok(why_stays(store::made_by(&kept.home, id).await?, sharer.person).map(str::to_owned))
        })
    }

    fn show_to<'a>(
        &'a self,
        sharer: Sharer,
        item: &'a str,
        audience: Audience,
    ) -> BoxFuture<'a, hub_homes::Result<()>> {
        Box::pin(async move {
            let id = item.parse().map_err(|_| HomesError::NotFound)?;
            Ok(self.move_to(sharer, id, audience).await?)
        })
    }
}

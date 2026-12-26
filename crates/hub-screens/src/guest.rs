//! Pages that another home has sent as a copy, and that run here.
//!
//! Such a program is a guest in the databases it works with, see [`Limits`](hub_home::Limits): PostgreSQL gives it what
//! somebody has allowed and nothing else, whatever the program does. It has no devices, it doesn't see what others have
//! under the same name, and what it shows goes through [`homes`](crate::homes), so it cannot speak to the assistant or open
//! anything here. The mark that it is a guest belongs to the program and stays with every later version. Without its limits,
//! it doesn't run at all.

use hub_home::{Home, Limits};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{Brings, Element, Reach, Row, ScreenError};

/// An element that came along with a program, for that program alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Brought {
    pub id: Uuid,
    pub name: String,
    pub code: String,
    pub element: Element,
}

/// What a program from another home gets to while it runs.
pub struct Guest {
    pub(crate) own: Home,
    pub(crate) family: Option<Home>,
    elements: Vec<Brought>,
    /// What it is called, for whoever is asked before it opens something.
    pub(crate) name: String,
    /// Whether it may know of events, and so also show them.
    pub(crate) has_events: bool,
}

impl Guest {
    /// `None` if the program was made here.
    pub async fn of(reach: &Reach<'_>, row: &Row) -> Result<Option<Self>, ScreenError> {
        let Some(id) = row.add_on() else { return Ok(None) };
        let there = |found: Option<(Home, Limits)>| {
            found.ok_or_else(|| {
                ScreenError::Refused(format!("“{}” is from another home, and nobody has allowed it anything", row.name))
            })
        };
        let elements = brought(reach.own, id).await?;
        let (own, limits) = there(reach.own.guest(id).await?)?;
        let family = match reach.family {
            Some(family) => Some(there(family.guest(id).await?)?.0),
            None => None,
        };
        let has_events = limits.lent.iter().any(|lent| lent.kinds.iter().any(|kind| kind == "event"));
        Ok(Some(Self { own, family, elements, name: row.name.clone(), has_events }))
    }

    /// The elements that it can use: its own, and nobody else's.
    pub(crate) fn elements(&self) -> impl Iterator<Item = Row> + '_ {
        self.elements.iter().map(|one| {
            let brings = Brings { element: Some(one.element.clone()), ..Brings::default() };
            Row::made_of(one.id, &one.name, &one.code, brings)
        })
    }
}

/// Keeps what came along with a program. Goes with [`Home::let_in`], in the same transaction.
pub async fn bring(connection: &mut PgConnection, id: Uuid, elements: &[Brought]) -> sqlx::Result<()> {
    let query = "update hub.guests set brought = $2 where id = $1";
    sqlx::query(query).bind(id).bind(Json(elements)).execute(connection).await?;
    Ok(())
}

async fn brought(home: &Home, id: Uuid) -> Result<Vec<Brought>, ScreenError> {
    let query = "select brought from hub.guests where id = $1 and brought is not null";
    let found = sqlx::query_scalar(query).bind(id).fetch_optional(&mut *home.connection().await?).await?;
    Ok(found.map_or_else(Vec::new, |Json(elements)| elements))
}

//! What another home can do here: send an add-on, or say what it would like to have.

use axum::{
    Router,
    extract::{DefaultBodyLimit, FromRef, State},
    http::StatusCode,
    routing::post,
};
use hub_homes::{FromHome, Homes};
use hub_protocol::add_ons::{LARGEST_PACKAGE, LONGEST_NOTE};
use hub_web::{ApiError, Body};
use uuid::Uuid;

use crate::{AddOns, Result, Sent, requests};

/// So many of one home wait here at once.
const MOST: i64 = 50;

#[derive(Clone, FromRef)]
struct BetweenHomes {
    add_ons: AddOns,
    homes: Homes,
}

pub fn between_homes(add_ons: AddOns, homes: Homes) -> Router {
    Router::new()
        .route("/add-ons", post(arrive))
        .route("/add-ons/requests", post(requests::arrive))
        .layer(DefaultBodyLimit::max(LARGEST_PACKAGE + 64 * 1024))
        .with_state(BetweenHomes { add_ons, homes })
}

async fn arrive(State(add_ons): State<AddOns>, home: FromHome, Body(sent): Body<Sent>) -> Result<StatusCode, ApiError> {
    let id = sent.package["id"].as_str().and_then(|id| id.parse::<Uuid>().ok());
    let id = id.ok_or_else(|| ApiError::bad_request("a package needs an id"))?;
    add_ons.arrived(&home, id, sent).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl AddOns {
    /// It waits until somebody has looked at it. A newer version takes the place of the one that waits. The same one can
    /// arrive twice, and is no news then.
    async fn arrived(&self, home: &FromHome, package: Uuid, sent: Sent) -> Result<()> {
        let note: String = sent.note.chars().filter(|c| !c.is_control() || *c == '\n').take(LONGEST_NOTE).collect();
        let query = "select id from received where home = $1 and package_id = $2 and (package <> $3 or note <> $4)";
        let older: Option<Uuid> = sqlx::query_scalar(query)
            .bind(home.id)
            .bind(package)
            .bind(&sent.package)
            .bind(&note)
            .fetch_optional(self.pool())
            .await?;
        if let Some(older) = older {
            // Whoever tries the older one would go on with something that is not there any more.
            self.end_trials_of(older).await?;
            sqlx::query("delete from received where id = $1").bind(older).execute(self.pool()).await?;
        }
        sqlx::query(
            "insert into received (home, home_name, package_id, package, note) values ($1, $2, $3, $4, $5)
             on conflict (home, package_id) do nothing",
        )
        .bind(home.id)
        .bind(&home.name)
        .bind(package)
        .bind(&sent.package)
        .bind(&note)
        .execute(self.pool())
        .await?;
        let too_many = "select id from received where home = $1 order by at desc offset $2";
        let too_many: Vec<Uuid> = sqlx::query_scalar(too_many).bind(home.id).bind(MOST).fetch_all(self.pool()).await?;
        for id in too_many {
            self.forget(id).await?;
        }
        self.tell();
        Ok(())
    }
}

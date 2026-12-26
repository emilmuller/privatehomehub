//! Days that lie ahead, in whatever people keep track of.
//!
//! The AI makes a table for passports, one for the car and one for the library books, and in each of them some day matters:
//! when it runs out, is due or has to be back. This finds them without knowing any of these tables.

use std::collections::HashMap;

use hub_home::Home;
use hub_search::Thing;
use jiff::{civil::Date, tz::TimeZone};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use crate::home::{PAPERWORK, as_text, quoted, tables, things};

/// A column with more days than this is a timetable, and only what is next in it matters.
const MOST_OF_A_KIND: usize = 6;

/// A day that somebody wrote down.
#[derive(Debug, Clone, PartialEq)]
pub struct Ahead {
    pub on: Date,
    /// What the day is, such as `expires on`.
    pub what: String,
    /// What it is about.
    pub thing: Thing,
}

/// The days in the database of a home from one day until before another, the next one first. The tables that are left out
/// are those that somebody else tells about.
pub async fn ahead(
    home: &Home,
    (from, until): (Date, Date),
    zone: &TimeZone,
    left_out: &[&str],
) -> anyhow::Result<Vec<Ahead>> {
    let mut connection = home.connection().await?;
    let tables = tables(&mut connection).await?;
    let mut queries = Vec::new();
    for table in tables.iter().filter(|table| table.has_things() && !left_out.contains(&table.name.as_str())) {
        for column in table.columns.iter().filter(|column| !column.left_out) {
            let name = quoted(&column.name);
            let day = match column.kind.as_str() {
                _ if PAPERWORK.contains(&column.name.as_str()) => continue,
                "date" | "timestamp without time zone" => format!("{name}::date"),
                "timestamp with time zone" => format!("({name} at time zone $3)::date"),
                _ => continue,
            };
            queries.push(format!(
                "(select {} as what, {day}::text as day, id from {}
                  where {day} >= $1::text::date and {day} < $2::text::date order by {day} limit {MOST_OF_A_KIND})",
                as_text(&column.name),
                quoted(&table.name)
            ));
        }
    }
    if queries.is_empty() {
        return Ok(Vec::new());
    }
    let query = format!("select * from ({}) days order by day, what, id", queries.join(" union all "));
    let days: Vec<(String, String, Uuid)> = sqlx::query_as(AssertSqlSafe(query))
        .bind(from.to_string())
        .bind(until.to_string())
        .bind(zone.iana_name().unwrap_or("UTC"))
        .fetch_all(&mut *connection)
        .await?;
    let ids: Vec<Uuid> = days.iter().map(|(_, _, id)| *id).collect();
    let things = things(&mut connection, &tables, &ids, zone).await?;
    let things: HashMap<Uuid, Thing> = things.into_iter().map(|thing| (thing.key.id, thing)).collect();
    let ahead = days.into_iter().filter_map(|(what, day, id)| {
        Some(Ahead { on: day.parse().ok()?, what: what.replace('_', " "), thing: things.get(&id)?.clone() })
    });
    Ok(ahead.collect())
}

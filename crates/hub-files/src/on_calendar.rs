//! Photos in the calendar: on every day the best ones that were taken then. Everybody sees those that they may see
//! anyway, also in a calendar of the whole family.

use std::{collections::BTreeMap, time::Duration};

use hub_calendar::{Answer, Asked, Provided, Provider};
use hub_live::{Live, To};
use hub_protocol::{
    Audience, WallPhoto,
    calendar::{Look, OptionChoice, OptionKind, ProviderAbout, ProviderOption, When},
};
use jiff::{ToSpan, civil::Date};
use jiff_sqlx::{Timestamp as SqlTimestamp, ToSqlx};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer, home_photos::is_screenshot};

const ALBUM: &str = "album";
const PERSON: &str = "person";

/// Of each day, when somebody looks at many of them. A large screen has room for so many beside each other.
const FEW: usize = 12;
/// When somebody looks at one day. More than this in a day is a photographer.
const MOST: usize = 1000;
/// Among how many of the best ones of a day the model looks for what does not belong there.
const LOOKED_AT: usize = 24;
/// While somebody adds a thousand photos, the calendars do not have to follow every single one.
const PAUSE: Duration = Duration::from_secs(3);

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    audience: Uuid,
    name: String,
    blob: Vec<u8>,
    video: bool,
    seconds: Option<f32>,
    width: Option<i32>,
    height: Option<i32>,
    taken_at: SqlTimestamp,
    glimpse: Vec<u8>,
    sharp: Option<f32>,
    hearts: i64,
    people: i64,
    moves: bool,
    focus_x: Option<f32>,
    focus_y: Option<f32>,
}

impl Provider for Files {
    fn id(&self) -> &'static str {
        "photos"
    }

    fn about(&self, _: hub_calendar::Viewer) -> Answer<'_, Vec<ProviderAbout>> {
        let about = ProviderAbout {
            id: "photos".into(),
            name: "Photos".into(),
            about: "The best photos of each day".into(),
            icon: "📷".into(),
            options: vec![],
            offer: Some(Audience::Home),
            to_add: None,
        };
        Box::pin(async move { Ok(vec![about]) })
    }

    fn options<'a>(&'a self, viewer: hub_calendar::Viewer, _: &'a str) -> Answer<'a, Vec<ProviderOption>> {
        Box::pin(async move { self.choices(viewer).await.map_err(in_words) })
    }

    fn days<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Provided>> {
        Box::pin(async move {
            // What there is depends on who looks.
            let Some(viewer) = asked.viewer else { return Ok(vec![]) };
            let viewer = self.viewer(viewer.user, viewer.person, false).await.map_err(in_words)?;
            self.photo_days(&viewer, asked).await.map_err(in_words)
        })
    }
}

fn in_words(error: FilesError) -> String {
    tracing::warn!(%error, "photos cannot be shown in a calendar");
    "The photos can't be read right now".into()
}

impl Files {
    async fn choices(&self, viewer: hub_calendar::Viewer) -> Result<Vec<ProviderOption>> {
        let viewer = self.viewer(viewer.user, viewer.person, false).await?;
        let choice = |(id, name): (Uuid, String)| OptionChoice { id: id.to_string(), name };
        let albums = self.albums(&viewer).await?.into_iter().map(|album| choice((album.id, album.name))).collect();
        let mut people: Vec<_> =
            self.0.home.people().await?.into_iter().map(|person| choice((person.id, person.name))).collect();
        people.extend(self.contacts_to_find(&viewer).await?.into_iter().map(choice));
        let option = |id: &str, name: &str, any: &str, choices| ProviderOption {
            id: id.into(),
            name: name.into(),
            about: String::new(),
            kind: OptionKind::Choice { any: any.into(), choices },
        };
        Ok(vec![option(ALBUM, "Album", "All photos", albums), option(PERSON, "With", "Everyone", people)])
    }

    async fn photo_days(&self, viewer: &Viewer, asked: &Asked) -> Result<Vec<Provided>> {
        let start = |day: Date| asked.zone.to_timestamp(day.at(0, 0, 0, 0));
        let (Ok(from), Ok(to)) = (start(asked.from), start(asked.to)) else { return Ok(vec![]) };
        let chosen = |id: &str| asked.options.get(id).and_then(Value::as_str).map(str::parse::<Uuid>);
        let (album, person) = match (chosen(ALBUM).transpose(), chosen(PERSON).transpose()) {
            (Ok(album), Ok(person)) => (album, person),
            _ => return Ok(vec![]),
        };
        let sees_contact = match person {
            Some(person) => self.sees_contact(viewer, person).await?,
            None => false,
        };
        let rows: Vec<Row> = sqlx::query_as(
            "select i.id, i.audience, i.name, i.blob, i.kind = 'video' as video, i.seconds, i.width, i.height, i.taken_at,
                    p.glimpse, l.sharp, (select count(*) from hearts h where h.item = i.id) as hearts,
                    (select count(*) from tags t where t.item = i.id) as people,
                    i.motion is not null or i.motion_at is not null as moves,
                    coalesce(f.x::real, l.focus_x) as focus_x, coalesce(f.y::real, l.focus_y) as focus_y
             from items i join previews p on p.source = i.blob and p.size = 'small' and p.glimpse is not null
             left join looks l on l.source = i.blob
             left join lateral (select (min(t.face_x) + max(t.face_x + t.face_w)) / 2 as x,
                                       (min(t.face_y) + max(t.face_y + t.face_h)) / 2 as y
                                from tags t where t.item = i.id) f on true
             where i.audience = any($1) and i.kind in ('photo', 'video') and i.trashed_at is null
               and i.taken_at >= $2 and i.taken_at < $3
               and i.sort is null and (i.stack is null or i.stack = i.id) and i.id not in (select id from motions)
               and (i.parent = any(array(select id from out_of_photos))) is not true
               and ($4::uuid is null or exists (
                       select from album_items ai join albums a on a.id = ai.album
                       where ai.album = $4 and ai.item = i.id and a.audience = any($1)))
               and ($5::uuid is null or exists (
                       select from tags t where t.item = i.id and t.person = $5 and t.home is null)
                    or $6 and exists (select from contact_tags t where t.item = i.id and t.contact = $5))",
        )
        .bind(viewer.audiences())
        .bind(from.to_sqlx())
        .bind(to.to_sqlx())
        .bind(album)
        .bind(person)
        .bind(sees_contact)
        .fetch_all(&self.0.pool)
        .await?;

        let mut days: BTreeMap<Date, Vec<Row>> = BTreeMap::new();
        for row in rows {
            days.entry(asked.zone.to_datetime(row.taken_at.to_jiff()).date()).or_default().push(row);
        }
        for rows in days.values_mut() {
            rows.sort_by(|a, b| b.worth().total_cmp(&a.worth()).then(a.taken_at.to_jiff().cmp(&b.taken_at.to_jiff())));
        }
        let looked_at = days.values().flat_map(|rows| rows.iter().take(LOOKED_AT));
        let taste = self.taste(looked_at.map(|row| row.blob.as_slice()).collect()).await?;
        let is_one_day = asked.from.saturating_add(1.day()) >= asked.to;
        let days = days.into_iter().filter_map(|(day, rows)| {
            let count = rows.len();
            let mut best: Vec<Row> = Vec::new();
            let mut others = Vec::new();
            for (index, row) in rows.into_iter().enumerate() {
                let is_good = index < LOOKED_AT
                    && best.len() < FEW
                    && !is_screenshot(&row.name)
                    && taste.is_nice(&row.blob)
                    && !best.iter().any(|other| taste.is_same(&row.blob, &other.blob));
                if is_good { best.push(row) } else { others.push(row) }
            }
            // A day with nothing but receipts is not worth a picture.
            if best.is_empty() {
                return None;
            }
            // Among many days, nobody looks for screenshots or for the same thing twice. The count includes them.
            let others = others.into_iter().take(if is_one_day { MOST - best.len() } else { 0 });
            let photos = best.into_iter().chain(others).map(|row| row.show(viewer)).collect();
            let title = if count == 1 { "1 photo".into() } else { format!("{count} photos") };
            let look = Look::Photos { photos, count: count as u32 };
            Some(Provided { look, ..Provided::new(title, When::Days { first: day, last: day }) })
        });
        Ok(days.collect())
    }
}

impl Row {
    /// Loved ones first, then sharp ones with people that the family knows. A video says little as a still picture.
    fn worth(&self) -> f32 {
        let known = 0.1 * self.people.min(3) as f32;
        let loved = 0.4 * self.hearts.min(3) as f32;
        self.sharp.unwrap_or(0.3).min(0.6) + known + loved - if self.video { 1. } else { 0. }
    }

    fn show(self, viewer: &Viewer) -> WallPhoto {
        WallPhoto {
            id: self.id,
            space: viewer.space(self.audience),
            video: self.video,
            seconds: self.seconds,
            width: self.width.map(|n| n as u32),
            height: self.height.map(|n| n as u32),
            taken_at: self.taken_at.to_jiff(),
            glimpse: Some(self.glimpse.into()),
            moves: self.moves,
            alike: 0,
            away: false,
            within: None,
            focus: self.focus_x.zip(self.focus_y),
        }
    }
}

/// Has calendars look again when photos have changed, for as long as the hub runs.
pub(crate) async fn pass_on(mut changes: UnboundedReceiver<To>, live: &Live) {
    while let Some(first) = changes.recv().await {
        let mut concerned = vec![first];
        tokio::time::sleep(PAUSE).await;
        while let Ok(next) = changes.try_recv() {
            if !concerned.contains(&next) {
                concerned.push(next);
            }
        }
        for to in concerned {
            live.tell(to, "calendars");
        }
    }
}

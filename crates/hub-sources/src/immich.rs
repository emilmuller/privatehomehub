//! Immich, from version 2 on. See <https://api.immich.app>.

use std::collections::BTreeMap;

use futures::{StreamExt, future::BoxFuture};
use hub_protocol::History;
use jiff::Timestamp;
use reqwest::{Client, Method, RequestBuilder, header::CONTENT_TYPE};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::service::{Answer, Content, News, Part, Service, Thing, Trouble, check};

/// As many as Immich gives out at once.
const PAGE: u32 = 1000;

pub(crate) struct Immich {
    client: Client,
    address: String,
    key: String,
}

/// Where to go on.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Cursor {
    /// The newest change that was seen.
    until: Option<Timestamp>,
    /// When each album last changed.
    albums: BTreeMap<String, Timestamp>,
}

#[derive(Deserialize)]
struct User {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Album {
    id: String,
    album_name: String,
    updated_at: Timestamp,
}

#[derive(Deserialize)]
struct Page {
    assets: Assets,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assets {
    items: Vec<Asset>,
    /// Until version 3.
    #[serde(default)]
    next_page: Option<String>,
    /// Since version 4.
    #[serde(default)]
    next_cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Asset {
    id: String,
    owner_id: String,
    original_file_name: String,
    file_created_at: Timestamp,
    updated_at: Timestamp,
    #[serde(default)]
    is_favorite: bool,
    #[serde(default)]
    is_trashed: bool,
    /// Immich knows of it, but the file is gone.
    #[serde(default)]
    is_offline: bool,
    #[serde(default)]
    is_edited: bool,
    #[serde(default)]
    live_photo_video_id: Option<String>,
    #[serde(default)]
    exif_info: Option<Exif>,
    #[serde(default)]
    people: Vec<Person>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Exif {
    date_time_original: Option<Timestamp>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Person {
    #[serde(default)]
    name: Option<String>,
}

impl Asset {
    fn thing(self) -> Thing {
        let stem = self.original_file_name.rsplit_once('.').map_or(self.original_file_name.as_str(), |(stem, _)| stem);
        let mut parts = Vec::new();
        if self.is_edited {
            parts.push(Part { name: self.original_file_name.clone(), file: self.id.clone() });
        }
        if let Some(video) = &self.live_photo_video_id {
            parts.push(Part { name: format!("{stem}.mov"), file: video.clone() });
        }
        let exif = self.exif_info.unwrap_or_default();
        let mut people: Vec<String> =
            self.people.into_iter().filter_map(|person| person.name).filter(|name| !name.trim().is_empty()).collect();
        people.sort_unstable();
        people.dedup();
        Thing {
            file: if self.is_edited { format!("{}?edited=true", self.id) } else { self.id.clone() },
            theirs: self.id,
            parts,
            history: History {
                taken_at: Some(exif.date_time_original.unwrap_or(self.file_created_at)),
                place: exif.latitude.zip(exif.longitude),
                caption: exif.description.unwrap_or_default().trim().to_owned(),
                loved: self.is_favorite,
                people,
                is_complete: true,
                ..History::default()
            },
            name: self.original_file_name,
        }
    }
}

impl Immich {
    pub const PORT: u16 = 2283;

    pub fn new(client: Client, address: &str, key: &str) -> Self {
        Self { client, address: address.into(), key: key.into() }
    }

    /// The address without what people copy along, if Immich answers there. Nothing secret is sent.
    pub async fn is_at(client: &Client, address: &str) -> Option<String> {
        #[derive(Deserialize)]
        struct Ping {
            res: String,
        }
        let mut url = reqwest::Url::parse(address).ok()?;
        url.set_query(None);
        url.set_fragment(None);
        let whole = url.to_string();
        let whole = whole.trim_end_matches('/');
        // The address of a page in it, such as `/photos`, or of the interface itself.
        let origin = url.origin().ascii_serialization();
        for base in [whole.trim_end_matches("/api"), &origin] {
            let reply = client.get(format!("{base}/api/server/ping")).send().await;
            if let Ok(reply) = reply
                && let Ok(ping) = reply.json::<Ping>().await
                && ping.res == "pong"
            {
                return Some(base.to_owned());
            }
        }
        None
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.client.request(method, format!("{}/api{path}", self.address)).header("x-api-key", &self.key)
    }

    async fn ask<T: DeserializeOwned>(&self, request: RequestBuilder, permission: &str) -> Answer<T> {
        let reply = request.send().await?;
        check(reply.status(), permission)?;
        Ok(reply.json().await?)
    }

    async fn me(&self) -> Answer<User> {
        self.ask(self.request(Method::GET, "/users/me"), "user.read").await
    }

    /// A page of the photos that fit, and what to ask with for the next one.
    async fn search(&self, mut what: Value) -> Answer<(Vec<Asset>, Option<Value>)> {
        what["size"] = PAGE.into();
        let request = self.request(Method::POST, "/search/metadata").json(&what);
        let Page { assets } = self.ask(request, "asset.read").await?;
        match (assets.next_cursor, assets.next_page.and_then(|page| page.parse::<u32>().ok())) {
            (Some(cursor), _) => what["cursor"] = cursor.into(),
            (None, Some(page)) => what["page"] = page.into(),
            (None, None) => return Ok((assets.items, None)),
        }
        Ok((assets.items, Some(what)))
    }

    async fn everything_new(&self, cursor: Value, news: mpsc::Sender<News>) -> Answer<Value> {
        let mut cursor: Cursor = serde_json::from_value(cursor).unwrap_or_default();
        let me = self.me().await?;
        let nobody = |_| Trouble::Other("Nobody listens any more".into());

        // First, so that a photo comes over once with everything known about it.
        let albums: Vec<Album> = self.ask(self.request(Method::GET, "/albums"), "album.read").await?;
        let mut seen = BTreeMap::new();
        for album in albums {
            if cursor.albums.get(&album.id) != Some(&album.updated_at) {
                let mut next = Some(json!({ "albumIds": [album.id] }));
                while let Some(what) = next {
                    let (assets, more) = self.search(what).await?;
                    // Others may have put photos into a shared album. They are not this person's to bring.
                    let mine = assets.into_iter().filter(|asset| asset.owner_id == me.id).map(|asset| asset.id);
                    news.send(News::Album(album.album_name.clone(), mine.collect())).await.map_err(nobody)?;
                    next = more;
                }
            }
            seen.insert(album.id, album.updated_at);
        }
        cursor.albums = seen;

        let since = cursor.until;
        // Older versions leave out the archive unless asked for it.
        for visibility in ["timeline", "archive"] {
            let mut what = json!({ "visibility": visibility, "withExif": true, "withPeople": true });
            if let Some(since) = since {
                what["updatedAfter"] = since.to_string().into();
            }
            let mut next = Some(what);
            while let Some(what) = next {
                let (assets, more) = self.search(what).await?;
                cursor.until = cursor.until.max(assets.iter().map(|asset| asset.updated_at).max());
                let mine = assets.into_iter().filter(|it| it.owner_id == me.id && !it.is_trashed && !it.is_offline);
                news.send(News::Things(mine.map(Asset::thing).collect())).await.map_err(nobody)?;
                next = more;
            }
        }
        serde_json::to_value(cursor).map_err(|error| Trouble::Other(error.to_string()))
    }
}

impl Service for Immich {
    fn hello(&self) -> BoxFuture<'_, Answer<String>> {
        Box::pin(async {
            let me = self.me().await?;
            // What the key may do shows now and not in the middle of the night.
            let _: Vec<Album> = self.ask(self.request(Method::GET, "/albums"), "album.read").await?;
            let one = self.request(Method::POST, "/search/metadata").json(&json!({ "size": 1 }));
            let page: Page = self.ask(one, "asset.read").await?;
            if let Some(asset) = page.assets.items.first() {
                let reply = self.request(Method::GET, &format!("/assets/{}/original", asset.id)).send().await?;
                // Whether this one is there does not matter.
                if let Err(error @ (Trouble::Key | Trouble::Permission(_))) = check(reply.status(), "asset.download") {
                    return Err(error);
                }
            }
            Ok(if me.email.is_empty() { me.name } else { me.email })
        })
    }

    fn look(&self, cursor: Value, news: mpsc::Sender<News>) -> BoxFuture<'_, Answer<Value>> {
        Box::pin(self.everything_new(cursor, news))
    }

    fn content<'a>(&'a self, file: &'a str) -> BoxFuture<'a, Answer<Content>> {
        Box::pin(async move {
            let (id, query) = file.split_once('?').map_or((file, String::new()), |(id, more)| (id, format!("?{more}")));
            let reply = self.request(Method::GET, &format!("/assets/{id}/original{query}")).send().await?;
            check(reply.status(), "asset.download")?;
            let mime = reply.headers().get(CONTENT_TYPE).and_then(|mime| mime.to_str().ok()).unwrap_or_default();
            Ok(Content { mime: mime.to_owned(), size: reply.content_length(), bytes: reply.bytes_stream().boxed() })
        })
    }
}

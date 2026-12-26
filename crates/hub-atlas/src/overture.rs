//! Every address and every business of the world, from the open data of the Overture Maps Foundation.
//!
//! It is a few hundred Parquet files on S3, a new set each month. They are cut into groups of rows that lie close to each
//! other, and the end of each file says where on Earth each group is. So the hub reads the ends once, keeps that as an
//! index, and then only fetches the few groups for a town. The index is the whole world, so asking for it says nothing.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, ensure};
use bytes::{Buf, Bytes};
use futures::{StreamExt, TryStreamExt, stream};
use hub_map::{Business, Exact, House, Spot, Street, Tile, Town, World};
use parquet::{
    errors::{ParquetError, Result as ParquetResult},
    file::{
        metadata::{ParquetMetaData, ParquetMetaDataReader, RowGroupMetaData},
        reader::{ChunkReader, FileReader, Length},
        serialized_reader::SerializedFileReader,
        statistics::Statistics,
    },
    schema::types::Type,
};
use reqwest::{Client, StatusCode, header::RANGE};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::Mutex;

const DATA: &str = "https://overturemaps-us-west-2.s3.amazonaws.com";
const AT_ONCE: usize = 8;
/// How sure Overture has to be that a business exists, from 0 to 1.
const SURE: f64 = 0.55;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum Theme {
    Addresses,
    Places,
}

impl Theme {
    fn folder(self) -> &'static str {
        match self {
            Self::Addresses => "theme=addresses/type=address",
            Self::Places => "theme=places/type=place",
        }
    }

    /// The columns that say something here. The others are not even fetched.
    fn columns(self) -> &'static [&'static str] {
        match self {
            Self::Addresses => &["street", "number", "postcode", "postal_city", "address_levels", "country", "bbox"],
            Self::Places => &[
                "confidence",
                "websites",
                "phones",
                "addresses",
                "names",
                "operating_status",
                "basic_category",
                "taxonomy",
                "bbox",
            ],
        }
    }
}

/// Where everything is in one month's data.
#[derive(Serialize, Deserialize)]
struct Index {
    release: String,
    files: Vec<File>,
}

#[derive(Serialize, Deserialize)]
struct File {
    theme: Theme,
    key: String,
    size: u64,
    /// West, south, east and north of each group of rows.
    groups: Vec<[f32; 4]>,
}

/// The month's data was taken away for newer data.
#[derive(Debug, thiserror::Error)]
#[error("the addresses were replaced by newer ones")]
struct Gone;

pub struct Overture {
    http: Client,
    file: PathBuf,
    index: Mutex<Option<Arc<Index>>>,
}

impl Overture {
    /// `file` is where the index is kept.
    pub fn new(file: PathBuf) -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent("PrivateHomeHub")
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self { http, file, index: Mutex::default() })
    }

    /// Everything known about the houses in this square.
    pub async fn town(&self, square: Tile) -> anyhow::Result<Town> {
        match self.try_town(square).await {
            Err(error) if error.is::<Gone>() => {
                *self.index.lock().await = None;
                let _ = fs::remove_file(&self.file);
                self.try_town(square).await
            }
            other => other,
        }
    }

    async fn try_town(&self, square: Tile) -> anyhow::Result<Town> {
        let index = self.index().await?;
        let area = Area::of(square);
        let (addresses, places) = tokio::try_join!(
            self.rows::<Address>(&index, Theme::Addresses, area),
            self.rows::<Place>(&index, Theme::Places, area),
        )?;
        Ok(tokio::task::spawn_blocking(move || put_together(addresses, places, area)).await?)
    }

    async fn rows<T: DeserializeOwned + Send + 'static>(
        &self,
        index: &Index,
        theme: Theme,
        area: Area,
    ) -> anyhow::Result<Vec<T>> {
        let files = index.files.iter().filter(|file| file.theme == theme).filter_map(|file| {
            let groups = file.groups.iter().enumerate().filter(|(_, group)| area.touches(group));
            let groups: Vec<usize> = groups.map(|(number, _)| number).collect();
            (!groups.is_empty()).then_some((file, groups))
        });
        let files: Vec<_> = files.collect();
        let mut all = Vec::new();
        // One file after the other, because a small device has little memory.
        for (file, groups) in files {
            let end = self.end(&file.key, file.size).await?;
            let about = Arc::new(ParquetMetaDataReader::decode_metadata(&end[..end.len() - 8])?);
            for group in groups {
                let ranges = ranges(about.row_group(group), theme.columns());
                let parts = stream::iter(ranges)
                    .map(|(from, to)| async move { anyhow::Ok((from, self.read(&file.key, from, to).await?)) });
                let parts: BTreeMap<u64, Bytes> = parts.buffered(AT_ONCE).try_collect().await?;
                let about = about.clone();
                let sparse = Sparse { size: file.size, parts: parts.into() };
                let end = (file.size - end.len() as u64, end.clone());
                let rows = move || read_rows::<T>(sparse.with(end), &about, group, theme.columns(), area);
                all.extend(tokio::task::spawn_blocking(rows).await??);
            }
        }
        Ok(all)
    }

    async fn read(&self, key: &str, from: u64, to: u64) -> anyhow::Result<Bytes> {
        let request = self.http.get(format!("{DATA}/{key}")).header(RANGE, format!("bytes={from}-{}", to - 1));
        let answer = request.send().await?;
        if answer.status() == StatusCode::NOT_FOUND {
            return Err(Gone.into());
        }
        let bytes = answer.error_for_status()?.bytes().await?;
        ensure!(bytes.len() as u64 == to - from, "a part of the addresses is too short");
        Ok(bytes)
    }

    /// The end of a file, which says what is where in it. Its last eight bytes say how long that is.
    async fn end(&self, key: &str, size: u64) -> anyhow::Result<Bytes> {
        let last = self.read(key, size - 8, size).await?;
        ensure!(last.ends_with(b"PAR1"), "the addresses are in a format this hub does not know");
        let length = u64::from(u32::from_le_bytes(last[..4].try_into().expect("four bytes")));
        ensure!(length < 64 << 20 && length + 8 < size, "the end of a file of addresses is broken");
        self.read(key, size - 8 - length, size).await
    }

    async fn index(&self) -> anyhow::Result<Arc<Index>> {
        let mut index = self.index.lock().await;
        if let Some(index) = &*index {
            return Ok(index.clone());
        }
        let kept = fs::read(&self.file).ok().and_then(|kept| serde_json::from_slice::<Index>(&kept).ok());
        let new = match kept {
            Some(kept) => kept,
            None => {
                let new = self.make_index().await?;
                fs::write(&self.file, serde_json::to_vec(&new)?)?;
                new
            }
        };
        Ok(index.insert(Arc::new(new)).clone())
    }

    async fn make_index(&self) -> anyhow::Result<Index> {
        let releases = self.list("release/", true).await?;
        let release = releases.into_iter().map(|(name, _)| name).max().context("there are no addresses")?;
        let mut wanted = Vec::new();
        for theme in [Theme::Addresses, Theme::Places] {
            let files = self.list(&format!("{release}{}/", theme.folder()), false).await?;
            wanted.extend(files.into_iter().map(|(key, size)| (theme, key, size)));
        }
        let files = stream::iter(wanted).map(|(theme, key, size)| async move {
            let end = self.end(&key, size).await?;
            let groups = tokio::task::spawn_blocking(move || {
                let about = ParquetMetaDataReader::decode_metadata(&end[..end.len() - 8])?;
                about.row_groups().iter().map(bounds).collect::<anyhow::Result<Vec<_>>>()
            });
            anyhow::Ok(File { theme, groups: groups.await??, key, size })
        });
        let files = files.buffered(AT_ONCE).try_collect().await?;
        Ok(Index { release, files })
    }

    /// Everything in a folder of S3 and how large it is, or only the folders in it.
    async fn list(&self, folder: &str, only_folders: bool) -> anyhow::Result<Vec<(String, u64)>> {
        let mut query = vec![("list-type", "2"), ("prefix", folder)];
        if only_folders {
            query.push(("delimiter", "/"));
        }
        let answer = self.http.get(DATA).query(&query).send().await?.error_for_status()?.text().await?;
        let within = |text: &str, tag: &str| {
            let (_, rest) = text.split_once(&format!("<{tag}>"))?;
            Some(rest.split_once("</")?.0.to_owned())
        };
        let tag = if only_folders { "<CommonPrefixes>" } else { "<Contents>" };
        let name = if only_folders { "Prefix" } else { "Key" };
        let found = answer.split(tag).skip(1).filter_map(|part| {
            let size = within(part, "Size").and_then(|size| size.parse().ok()).unwrap_or(0);
            Some((within(part, name)?, size))
        });
        Ok(found.collect())
    }
}

/// A square of the map in degrees.
#[derive(Clone, Copy)]
struct Area {
    west: f64,
    south: f64,
    east: f64,
    north: f64,
}

impl Area {
    fn of(square: Tile) -> Self {
        let (corner, wide) = square.on_map();
        let (first, last) = (corner.spot(), World { x: corner.x + wide, y: corner.y + wide }.spot());
        Self { west: first.longitude, south: last.latitude, east: last.longitude, north: first.latitude }
    }

    fn touches(&self, [west, south, east, north]: &[f32; 4]) -> bool {
        f64::from(*west) <= self.east
            && f64::from(*east) >= self.west
            && f64::from(*south) <= self.north
            && f64::from(*north) >= self.south
    }

    fn has(&self, spot: Spot) -> bool {
        (self.west..self.east).contains(&spot.longitude) && (self.south..self.north).contains(&spot.latitude)
    }
}

/// Where the rows of a group are.
fn bounds(group: &RowGroupMetaData) -> anyhow::Result<[f32; 4]> {
    let mut bounds = [-180., -90., 180., 90.];
    for column in group.columns() {
        let path = column.column_path().parts();
        let [first, last] = path else { continue };
        let Some(side) = ["xmin", "ymin", "xmax", "ymax"].iter().position(|side| first == "bbox" && last == side)
        else {
            continue;
        };
        let (low, high) = match column.statistics() {
            Some(Statistics::Float(about)) => (about.min_opt().copied(), about.max_opt().copied()),
            Some(Statistics::Double(about)) => {
                (about.min_opt().map(|low| *low as f32), about.max_opt().map(|high| *high as f32))
            }
            _ => continue,
        };
        // Rounding must not leave anything out.
        let found = if side < 2 { low.map(|low| low - 1e-4) } else { high.map(|high| high + 1e-4) };
        bounds[side] = found.unwrap_or(bounds[side]);
    }
    Ok(bounds)
}

/// The bytes of these columns. Columns next to each other are fetched together.
fn ranges(group: &RowGroupMetaData, columns: &[&str]) -> Vec<(u64, u64)> {
    let wanted = group
        .columns()
        .iter()
        .filter(|column| column.column_path().parts().first().is_some_and(|first| columns.contains(&first.as_str())));
    let mut places: Vec<(u64, u64)> = wanted.map(|column| column.byte_range()).collect();
    places.sort_unstable();
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for (from, length) in places {
        match ranges.last_mut() {
            Some((_, to)) if from <= *to + 32 * 1024 => *to = (*to).max(from + length),
            _ => ranges.push((from, from + length)),
        }
    }
    ranges
}

/// A file of which only some parts are here.
struct Sparse {
    size: u64,
    parts: Arc<BTreeMap<u64, Bytes>>,
}

impl Sparse {
    fn with(self, (from, bytes): (u64, Bytes)) -> Self {
        let mut parts = Arc::unwrap_or_clone(self.parts);
        parts.insert(from, bytes);
        Self { size: self.size, parts: parts.into() }
    }

    fn from(&self, start: u64) -> ParquetResult<Bytes> {
        let part = self.parts.range(..=start).next_back();
        let part = part.filter(|(from, bytes)| start - *from <= bytes.len() as u64);
        let (from, bytes) = part.ok_or_else(|| ParquetError::General("this part was not fetched".into()))?;
        Ok(bytes.slice((start - from) as usize..))
    }
}

impl Length for Sparse {
    fn len(&self) -> u64 {
        self.size
    }
}

impl ChunkReader for Sparse {
    type T = bytes::buf::Reader<Bytes>;

    fn get_read(&self, start: u64) -> ParquetResult<Self::T> {
        Ok(self.from(start)?.reader())
    }

    fn get_bytes(&self, start: u64, length: usize) -> ParquetResult<Bytes> {
        let bytes = self.from(start)?;
        match bytes.len() >= length {
            true => Ok(bytes.slice(..length)),
            false => Err(ParquetError::General("this part was not fetched to its end".into())),
        }
    }
}

/// Only for the rows in the area, because most of a group can be somewhere else.
fn read_rows<T: DeserializeOwned>(
    file: Sparse,
    about: &ParquetMetaData,
    group: usize,
    columns: &[&str],
    area: Area,
) -> anyhow::Result<Vec<T>> {
    let schema = about.file_metadata().schema();
    let fields = schema.get_fields().iter().filter(|field| columns.contains(&field.name())).cloned().collect();
    let schema = Type::group_type_builder(schema.name()).with_fields(fields).build()?;
    let reader = SerializedFileReader::new(file)?;
    let mut rows = Vec::new();
    for row in reader.get_row_group(group)?.get_row_iter(Some(schema))? {
        let row = row?.to_json_value();
        let side = |name: &str| row["bbox"][name].as_f64();
        let is_here =
            side("ymin").zip(side("xmin")).is_some_and(|(latitude, longitude)| area.has(Spot { latitude, longitude }));
        if is_here && let Ok(row) = serde_json::from_value(row) {
            rows.push(row);
        }
    }
    Ok(rows)
}

#[derive(Deserialize)]
struct Bounds {
    xmin: f64,
    ymin: f64,
}

impl From<Bounds> for Exact {
    fn from(bounds: Bounds) -> Self {
        Spot { latitude: bounds.ymin, longitude: bounds.xmin }.into()
    }
}

#[derive(Deserialize)]
struct Address {
    street: Option<String>,
    number: Option<String>,
    postcode: Option<String>,
    postal_city: Option<String>,
    address_levels: Option<Vec<AddressLevel>>,
    country: Option<String>,
    bbox: Bounds,
}

#[derive(Deserialize)]
struct AddressLevel {
    value: Option<String>,
}

#[derive(Deserialize)]
struct Place {
    confidence: Option<f64>,
    websites: Option<Vec<String>>,
    phones: Option<Vec<String>>,
    addresses: Option<Vec<PlaceAddress>>,
    names: Option<PlaceNames>,
    operating_status: Option<String>,
    basic_category: Option<String>,
    taxonomy: Option<Taxonomy>,
    bbox: Bounds,
}

#[derive(Deserialize)]
struct PlaceAddress {
    freeform: Option<String>,
}

#[derive(Deserialize)]
struct PlaceNames {
    primary: Option<String>,
}

#[derive(Deserialize)]
struct Taxonomy {
    primary: Option<String>,
}

fn put_together(addresses: Vec<Address>, places: Vec<Place>, area: Area) -> Town {
    let mut town = Town::default();
    let mut known: HashMap<Street, u32> = HashMap::new();
    let mut seen = BTreeSet::new();
    for address in addresses {
        let (Some(name), Some(number)) = (address.street, address.number) else { continue };
        let number = number.trim().to_owned();
        if name.trim().is_empty() || number.is_empty() {
            continue;
        }
        let level = address.address_levels.unwrap_or_default().into_iter().filter_map(|level| level.value).next_back();
        let street = Street {
            name: name.trim().into(),
            postcode: address.postcode.unwrap_or_default(),
            city: in_small_letters(address.postal_city.or(level).unwrap_or_default().trim()),
            country: address.country.unwrap_or_default(),
        };
        let street = *known.entry(street).or_insert_with_key(|street| {
            town.streets.push(street.clone());
            town.streets.len() as u32 - 1
        });
        // Every flat in a house has an address of its own.
        if seen.insert((street, number.clone())) {
            town.houses.push(House { street, number, at: address.bbox.into() });
        }
    }
    for place in places {
        let is_open = !matches!(place.operating_status.as_deref(), Some("permanently_closed" | "temporarily_closed"));
        let name = place.names.and_then(|names| names.primary).unwrap_or_default();
        if !is_open || name.trim().is_empty() || place.confidence.is_some_and(|sure| sure < SURE) {
            continue;
        }
        let kind = place.taxonomy.and_then(|taxonomy| taxonomy.primary).or(place.basic_category);
        town.businesses.push(Business {
            name: name.trim().into(),
            kind: in_words(&kind.unwrap_or_default()),
            at: place.bbox.into(),
            address: place
                .addresses
                .and_then(|all| all.into_iter().next()?.freeform)
                .map(|address| in_small_letters(&address))
                .unwrap_or_default(),
            phone: place.phones.and_then(|all| all.into_iter().next()),
            website: place.websites.and_then(|all| all.into_iter().next()).filter(|site| site.starts_with("http")),
        });
    }
    debug_assert!(area.west < area.east);
    town
}

/// `japanese_restaurant` is a "Japanese restaurant".
fn in_words(word: &str) -> String {
    let mut letters = word.replace('_', " ").chars().collect::<Vec<_>>();
    if let Some(first) = letters.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    letters.into_iter().collect()
}

/// Post offices write `NORDRE ØYANE`, and people do not.
fn in_small_letters(name: &str) -> String {
    if name.chars().any(char::is_lowercase) {
        return name.into();
    }
    let mut starts = true;
    name.chars()
        .flat_map(|letter| {
            let is_first = std::mem::replace(&mut starts, !letter.is_alphabetic());
            if is_first { vec![letter] } else { letter.to_lowercase().collect() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_look_as_if_somebody_wrote_them() {
        assert_eq!(in_words("japanese_restaurant"), "Japanese restaurant");
        assert_eq!(in_small_letters("NORDRE ØYANE"), "Nordre Øyane");
        assert_eq!(in_small_letters("Bad Homburg"), "Bad Homburg");
    }

    /// Needs the internet.
    #[tokio::test]
    #[ignore]
    async fn finds_the_houses_of_oslo() {
        let folder = std::env::temp_dir().join("hub-overture");
        fs::create_dir_all(&folder).unwrap();
        let overture = Overture::new(folder.join("index.json")).unwrap();
        let start = std::time::Instant::now();
        let index = overture.index().await.unwrap();
        println!("{} files of {} in {:?}", index.files.len(), index.release, start.elapsed());
        let start = std::time::Instant::now();
        let town = overture.town(Town::with(Spot { latitude: 59.9139, longitude: 10.7522 })).await.unwrap();
        println!("{} houses, {} businesses in {:?}", town.houses.len(), town.businesses.len(), start.elapsed());
        let (house, street, away) =
            town.nearest_house(Spot { latitude: 59.9395, longitude: 10.6975 }).expect("there are houses");
        println!("{}, {}, {away:.0} m", street.with_number(&house.number), street.town());
        println!("{:?}", town.businesses.iter().find(|business| business.website.is_some()));
        assert!(town.houses.len() > 1000 && town.businesses.len() > 1000);
        if let Ok(folder) = std::env::var("KEEP_MAP_IN") {
            fs::write(format!("{folder}/town.json"), serde_json::to_vec(&town).unwrap()).unwrap();
        }
    }
}

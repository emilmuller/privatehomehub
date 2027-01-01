//! Libraries that programs of the AI use on a device, such as three.js for 3D.
//!
//! A program says `import * as THREE from 'three'`, and the page it runs in reaches nothing. So the hub gets the library
//! once, while the AI writes the program, and keeps it. From then on it comes from the hub, in the same version, even if it
//! is gone from the internet one day.
//!
//! Libraries come from npm, where almost every one of them is ([`install`]). Many are made for tools that put a page
//! together, in hundreds of files or in the old way to write modules that no browser knows. esbuild makes a few files that
//! a browser can load out of all that ([`bundle`]). Nothing of a library runs on the hub: esbuild only reads it, and npm's
//! scripts that would run while something is installed are left out.

mod bundle;
mod install;
mod npm;
mod tool;

pub use tool::typescript;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use hub_sealed::{Import, imports};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, types::Json};
use tokio::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("There is no library {0} on npm")]
    Unknown(String),
    #[error("There is no version {version} of {name}. The newest is {newest}")]
    NoVersion { name: String, version: String, newest: String },
    #[error("{0} cannot run in a page: {1}")]
    NotForPages(String, String),
    #[error("{0} is too large")]
    TooLarge(String),
    #[error("npm cannot be reached: {0}")]
    Offline(#[from] reqwest::Error),
    #[error("What npm sent for {0} is damaged")]
    Damaged(String),
    #[error("Libraries cannot be put together on this computer")]
    Nowhere,
    #[error("A file cannot be read or written: {0}")]
    File(#[from] std::io::Error),
    #[error("The database refused this: {0}")]
    Database(#[from] sqlx::Error),
}

pub type Result<T, E = LibraryError> = std::result::Result<T, E>;

/// A program that takes longer to load than this is no fun. The largest ones for 3D with physics have about 4 MB.
const LARGEST: usize = 16 * 1024 * 1024;

/// Libraries that were put together, for one program or for several that want the same ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bundle {
    /// Says what is in the files, so whoever has one with this name has this one.
    pub id: String,
    /// JavaScript modules by their names, which find each other in the same folder.
    pub files: BTreeMap<String, String>,
}

impl Bundle {
    fn new(files: BTreeMap<String, String>) -> Self {
        let mut id = blake3::Hasher::new();
        for part in files.iter().flat_map(|(name, content)| [name, content]) {
            id.update(&(part.len() as u64).to_le_bytes()).update(part.as_bytes());
        }
        Self { id: id.finalize().to_hex()[..32].to_owned(), files }
    }
}

/// What a program gets for its imports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    /// Where the file is for each of them, by how it stands in the program: the id of a bundle, a `/` and the name of a
    /// file in it.
    pub places: BTreeMap<String, String>,
    /// The libraries that it names, with their versions.
    pub versions: BTreeMap<String, String>,
}

/// All libraries of the hub. Cheap to clone.
#[derive(Clone)]
pub struct Libraries(Arc<Inner>);

struct Inner {
    pool: PgPool,
    web: reqwest::Client,
    /// Where the program is that puts them together, and where it does that.
    folder: PathBuf,
    /// One after the other, because each of them needs a lot of memory for a moment.
    turn: Mutex<()>,
}

/// npm is fast, and nobody waits longer than this for an answer of the AI.
const LONGEST: Duration = Duration::from_secs(90);

impl Libraries {
    pub async fn open(pool: PgPool, folder: PathBuf) -> anyhow::Result<Self> {
        hub_migrations::update(sqlx::migrate!(), &pool).await?;
        Ok(Self::without_tables(pool, folder))
    }

    /// For tests of programs that import nothing.
    pub fn without_tables(pool: PgPool, folder: PathBuf) -> Self {
        let web = reqwest::Client::builder().timeout(LONGEST).user_agent("private-home-hub").build();
        let web = web.expect("only a broken computer has no way to encrypt");
        Self(Arc::new(Inner { pool, web, folder, turn: Mutex::default() }))
    }

    /// What this page gets for its imports, from npm if the hub doesn't have it yet. Only for while the AI writes it: a
    /// program that could make the hub ask for something would have a way to tell somebody something.
    pub async fn get(&self, page: &str) -> Result<About> {
        self.get_all(&imports(page)).await
    }

    /// The same for a page that another home has sent as a copy, with what [`Self::used_in`] found there. Only for once
    /// somebody has said that they want the page.
    pub async fn get_sent(&self, written: &[String]) -> Result<About> {
        self.get_all(&written.iter().filter_map(|written| Import::read(written)).collect()).await
    }

    /// What the programs in this code import, one list for each of them. Only of what the hub has already got for a program.
    pub async fn used_in(&self, code: &str) -> Result<Vec<Vec<String>>> {
        let known = sqlx::query_scalar::<_, String>("select wanted from uses order by wanted");
        let known = known.fetch_all(&self.0.pool).await?;
        let lists = known.iter().map(|wanted| wanted.lines().map(ToOwned::to_owned).collect::<Vec<_>>());
        Ok(lists.filter(|list| list.iter().all(|written| is_written_in(code, written))).collect())
    }

    async fn get_all(&self, wanted: &BTreeSet<Import>) -> Result<About> {
        if wanted.is_empty() {
            return Ok(About::default());
        }
        let _turn = self.0.turn.lock().await;
        if let Some(known) = self.known(wanted).await? {
            return Ok(known);
        }
        let (bundle, about) = make(&self.0.web, &self.0.folder, wanted).await?;
        self.add(&bundle).await?;
        let keep = "insert into uses (wanted, bundle, about) values ($1, $2, $3) on conflict do nothing";
        sqlx::query(keep).bind(key(wanted)).bind(&bundle.id).bind(Json(&about)).execute(&self.0.pool).await?;
        Ok(about)
    }

    /// What this page gets for its imports, of what the hub already has. Asks nobody.
    pub async fn places(&self, page: &str) -> Result<BTreeMap<String, String>> {
        let wanted = imports(page);
        if wanted.is_empty() {
            return Ok(BTreeMap::new());
        }
        Ok(self.known(&wanted).await?.unwrap_or_default().places)
    }

    async fn known(&self, wanted: &BTreeSet<Import>) -> Result<Option<About>> {
        let known = sqlx::query_scalar::<_, Json<About>>("select about from uses where wanted = $1");
        Ok(known.bind(key(wanted)).fetch_optional(&self.0.pool).await?.map(|Json(about)| about))
    }

    /// One file, by its place.
    pub async fn file(&self, bundle: &str, name: &str) -> Result<Option<String>> {
        let file = "select convert_from(content, 'UTF8') from files where bundle = $1 and name = $2";
        Ok(sqlx::query_scalar(file).bind(bundle).bind(name).fetch_optional(&self.0.pool).await?)
    }

    pub async fn has(&self, bundle: &str) -> Result<bool> {
        let has = "select exists (select from bundles where id = $1)";
        Ok(sqlx::query_scalar(has).bind(bundle).fetch_one(&self.0.pool).await?)
    }

    /// All files of a bundle, for another home that uses one of the programs here.
    pub async fn bundle(&self, id: &str) -> Result<Option<Bundle>> {
        let files = "select name, convert_from(content, 'UTF8') from files where bundle = $1";
        let files: Vec<(String, String)> = sqlx::query_as(files).bind(id).fetch_all(&self.0.pool).await?;
        Ok((!files.is_empty()).then(|| Bundle { id: id.into(), files: files.into_iter().collect() }))
    }

    /// Keeps one that another home has sent. It has to be what its name says.
    pub async fn take(&self, id: &str, files: BTreeMap<String, String>) -> Result<()> {
        let bundle = Bundle::new(files);
        if bundle.id != id || bundle.files.values().map(String::len).sum::<usize>() > LARGEST {
            return Err(LibraryError::Damaged("this program".into()));
        }
        self.add(&bundle).await
    }

    async fn add(&self, bundle: &Bundle) -> Result<()> {
        let mut change = self.0.pool.begin().await?;
        let new = "insert into bundles (id) values ($1) on conflict do nothing";
        if sqlx::query(new).bind(&bundle.id).execute(&mut *change).await?.rows_affected() > 0 {
            for (name, content) in &bundle.files {
                sqlx::query("insert into files (bundle, name, content) values ($1, $2, $3)")
                    .bind(&bundle.id)
                    .bind(name)
                    .bind(content.as_bytes())
                    .execute(&mut *change)
                    .await?;
            }
        }
        Ok(change.commit().await?)
    }
}

/// Whether this stands in quotes somewhere. The program can itself be a text in the code, with a `\` before each quote.
fn is_written_in(code: &str, written: &str) -> bool {
    code.match_indices(written).any(|(at, _)| {
        let is_quote = |letter: Option<char>| letter.is_some_and(|letter| "\"'`\\".contains(letter));
        is_quote(code[..at].chars().next_back()) && is_quote(code[at + written.len()..].chars().next())
    })
}

/// The name of a library as a program writes it, such as `three` for `three/addons/controls/OrbitControls.js`. `None` if no
/// library can be called that.
pub fn library_name(written: &str) -> Option<String> {
    Import::read(written).map(|import| import.name)
}

/// Everything that a program imports, in one line for each.
fn key(wanted: &BTreeSet<Import>) -> String {
    wanted.iter().map(|import| &*import.written).collect::<Vec<_>>().join("\n")
}

/// Gets all of these at once, so that they share what they have in common: the controls for a 3D scene only work with the
/// same three.js as the scene.
async fn make(web: &reqwest::Client, folder: &Path, wanted: &BTreeSet<Import>) -> Result<(Bundle, About)> {
    let tool = tool::esbuild(web, folder).await?;
    // Next to it, because on some computers only programs in folders of the hub may run.
    let place = tempfile::Builder::new().prefix("making-").tempdir_in(folder)?;
    let versions = install::install(web, wanted, place.path()).await?;
    let (places, files) = bundle::bundle(&tool, wanted, place.path()).await?;
    let bundle = Bundle::new(files);
    let places = places.into_iter().map(|(written, name)| (written, format!("{}/{name}", bundle.id))).collect();
    // On Windows, whoever looks for viruses may still have a file open. The next start of the hub removes the rest.
    let _ = tokio::task::spawn_blocking(move || place.close()).await;
    Ok((bundle, About { places, versions }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libraries_are_found_in_the_code_of_a_page() {
        let code = r#"const view = () => [on_device({ page: `<script type="module">import * as THREE from 'three';
            import "tone@15.1.22"</script>` }), on_device({ page: "<script>import \"chart.js\"</script>" }), text("d3")];
            // three/addons is not here"#;
        for written in ["three", "tone@15.1.22", "chart.js", "d3"] {
            assert!(is_written_in(code, written), "{written}");
        }
        assert!(!is_written_in(code, "tone") && !is_written_in(code, "three/addons") && !is_written_in(code, "view"));
        assert_eq!(library_name("three/addons/controls/OrbitControls.js").as_deref(), Some("three"));
        assert_eq!(library_name("../secret"), None);
    }

    fn wanted(all: &[&str]) -> BTreeSet<Import> {
        all.iter().filter_map(|written| Import::read(written)).collect()
    }

    /// Asks npm, so it only runs when somebody wants it to. `KEEP=folder` keeps the files.
    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn typescript_is_there_after_the_first_time() {
        let folder = tempfile::tempdir().unwrap();
        let web = reqwest::Client::new();
        let program = typescript(&web, folder.path()).await.unwrap();
        let version = tokio::process::Command::new(&program).arg("--version").output().await.unwrap();
        assert!(String::from_utf8_lossy(&version.stdout).starts_with("Version 7."));
        assert_eq!(typescript(&web, folder.path()).await.unwrap(), program);
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs the internet"]
    async fn libraries_become_files_for_a_browser() {
        let folder = std::env::temp_dir().join("hub-libraries-test");
        let get = async |all: &[&str]| make(&reqwest::Client::new(), &folder, &wanted(all)).await;
        for all in [
            &["three@0.188", "three/addons/controls/OrbitControls.js"][..],
            &["react", "react-dom/client", "htm"],
            &["d3"],
            &["tone"],
            &["matter-js"],
            &["leaflet", "leaflet/dist/leaflet.css"],
        ] {
            let began = std::time::Instant::now();
            let (bundle, about) = get(all).await.unwrap();
            let sizes: Vec<_> = bundle.files.iter().map(|(name, file)| format!("{name} {}", file.len())).collect();
            println!("{:?} in {:?}: {sizes:?}", about.versions, began.elapsed());
            if let Ok(keep) = std::env::var("KEEP") {
                for (name, file) in &bundle.files {
                    std::fs::write(format!("{keep}/{name}"), file).unwrap();
                }
            }
            assert_eq!(about.places.len(), all.len());
        }
        for (one, problem) in [("three@9", "no version 9"), ("no-such-library-anywhere-here", "no library")] {
            let error = get(&[one]).await.unwrap_err().to_string();
            assert!(error.contains(problem), "{error}");
        }
        println!("{}", get(&["express"]).await.unwrap_err());
    }
}

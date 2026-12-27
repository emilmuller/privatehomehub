//! A complete hub in a temporary folder.
#![allow(dead_code, reason = "not every test needs everything")]

pub mod companies;
pub mod friends;
pub mod model;
pub mod people;
pub mod program;
pub mod ways;

use std::{
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use futures::{Stream, StreamExt};
use hub_client::{
    Error, Hub as FoundHub, Session, SignUp,
    protocol::{Audience, BackupOverview, Changed, HubLink, NewBackup, PlaceConfig, ProblemCode, tables::SetField},
};
use hub_live::Live;
use hub_postgres::Engine;
use hub_server::{Config, Hub};
use hub_vault::Vault;
use sqlx::{
    AssertSqlSafe, Connection, PgConnection,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tempfile::TempDir;
use tokio::runtime::Builder;

pub struct TestHub {
    pub config: Config,
    pub running: Hub,
    pub folder: Folder,
}

/// Where the test hub keeps everything. Its database ends with it, also when a test fails.
pub struct Folder {
    folder: TempDir,
    postgres_programs: Option<PathBuf>,
}

impl Folder {
    pub fn path(&self) -> &Path {
        self.folder.path()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // Otherwise it goes on without its files, and on Windows some of them stay because it has them open.
        let postgres = self.folder.path().join("postgres");
        let halt = Engine::halt(&postgres, self.postgres_programs.as_deref());
        // The test may have a runtime on this thread, and nobody can wait for another one there.
        thread::scope(|scope| {
            scope.spawn(|| {
                let runtime = Builder::new_current_thread().enable_all().build();
                if let Err(error) = runtime.map_err(Into::into).and_then(|runtime| runtime.block_on(halt)) {
                    eprintln!("the database of a test goes on: {error:#}");
                }
            });
        });
    }
}

/// What a test prints when it fails. `RUST_LOG` can ask for more.
const LOG: &str = "warn,hub_server=info,hub_messenger=debug,hub_homes=debug,hub_bridge=debug";

impl TestHub {
    pub async fn start() -> Self {
        Self::start_on("127.0.0.1:0").await
    }

    pub async fn start_on(listen: &str) -> Self {
        Self::start_with(|config| config.listen = listen.parse().unwrap()).await
    }

    pub async fn start_with(change: impl FnOnce(&mut Config)) -> Self {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| LOG.into()))
            .with_test_writer()
            .try_init();
        let folder = tempfile::tempdir().unwrap();
        let mut config = config(folder.path(), "127.0.0.1:0");
        change(&mut config);
        let folder = Folder { folder, postgres_programs: config.postgres_programs.clone() };
        let running = Hub::start(&config).await.unwrap();
        Self { config, running, folder }
    }

    pub fn setup_link(&self) -> HubLink {
        self.running.setup_link.clone().unwrap()
    }

    /// Starts the hub again on the same port, so that apps find it.
    pub async fn restart(self) -> Self {
        self.restart_after(|_| {}).await
    }

    /// The same, with something that happens to its folder meanwhile.
    pub async fn restart_after(mut self, meanwhile: impl FnOnce(&Path)) -> Self {
        self.config.listen = self.running.address;
        self.running.stop().await.unwrap();
        meanwhile(self.folder.path());
        let running = Hub::start(&self.config).await.unwrap();
        Self { running, config: self.config, folder: self.folder }
    }

    /// The computer is gone, with everything on it. Another one gets the hub back from `backup`, on the same address.
    pub async fn restore_from(self, backup: &Path, key: &str) -> Self {
        let Self { mut config, running, folder } = self;
        config.listen = running.address;
        running.stop().await.unwrap();
        drop(folder);
        let folder = tempfile::tempdir().unwrap();
        config.data = Some(folder.path().into());
        let place = PlaceConfig::Folder(hub_client::protocol::Folder { path: backup.into() });
        hub_server::restore_here(&config, place, key).await.unwrap();
        let folder = Folder { folder, postgres_programs: config.postgres_programs.clone() };
        let running = Hub::start(&config).await.unwrap();
        Self { config, running, folder }
    }

    /// The home database, as the AI sees it.
    pub async fn home(&self) -> PgConnection {
        connect(&ai_role(self.folder.path()).database("home")).await
    }
}

pub fn config(data: &Path, listen: &str) -> Config {
    Config {
        data: Some(data.into()),
        listen: listen.parse().unwrap(),
        addresses: vec![],
        relays: vec![],
        homes_only_here: true,
        guests_only_here: true,
        unlisted: false,
        apps_listen: "127.0.0.1:0".parse().unwrap(),
        apps_addresses: vec![],
        funnel: None,
        any_password_in_browsers: false,
        site: None,
        database_url: None,
        postgres_programs: std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from),
        models: ["HUB_TEST_VISION", "HUB_TEST_HEARING"].into_iter().find_map(std::env::var_os).map(PathBuf::from),
        no_photo_search: std::env::var_os("HUB_TEST_VISION").is_none(),
        no_photo_reading: std::env::var_os("HUB_TEST_VISION").is_none(),
        no_transcription: std::env::var_os("HUB_TEST_HEARING").is_none(),
        no_search_model: std::env::var_os("HUB_TEST_VISION").is_none(),
        allow_local_web: true,
        updates_from: None,
        kept: false,
        weather_service: None,
        // Nobody answers there, so that no test asks a real website.
        logo_service: Some("http://127.0.0.1:9".into()),
        sign_in_service: None,
        issue_service: None,
        pretend_web: None,
        mail_service: None,
        // No test needs a map, and the real one is large.
        map: Some("http://127.0.0.1:9/no.pmtiles".into()),
        // Every home that is connected with this one is newer than it, and so is this one for them.
        between_homes: Some(|routes, about| (hub_conformance::newer(routes), about)),
    }
}

/// What a parent gets for a child who forgot their password. Whoever uses it starts with a new account key.
pub async fn password_link(hub: &TestHub, username: &str) -> HubLink {
    let accounts = PgPoolOptions::new().connect_with(role(hub.folder.path(), "vault", "hub_vault")).await.unwrap();
    let vault = Vault::open(accounts, "", Live::default()).await.unwrap();
    let (secret, _) = vault.recover_link(username, None).await.unwrap();
    let addresses = vec![hub.running.address.to_string()];
    HubLink { addresses, hub_key: hub.running.key, secret, place: None, recovery_code: None }
}

pub fn form(username: &str, name: &str, password: &str) -> SignUp {
    SignUp { username: username.into(), name: name.into(), password: password.into(), hub_name: None }
}

/// Sets up the hub with an owner called Emil.
pub async fn owner(hub: &TestHub) -> Session {
    owner_of(&hub.setup_link()).await
}

pub async fn owner_of(link: &HubLink) -> Session {
    let form = SignUp { hub_name: Some("The Müllers".into()), ..form("Emil", "Emil Müller", "correct horse") };
    FoundHub::from_link(link).await.unwrap().sign_up(link, form).await.unwrap()
}

/// Copies the hub to `disk`, once more if it is there already. Returns the recovery key.
pub async fn back_up(owner: &Session, disk: &Path) -> String {
    if owner.backups().await.unwrap().backups.is_empty() {
        let place = PlaceConfig::Folder(hub_client::protocol::Folder { path: disk.into() });
        owner.add_backup(&NewBackup { name: "Second disk".into(), place }).await.unwrap();
    } else {
        owner.run_backups().await.unwrap();
    }
    let overview = finished(owner).await;
    assert_eq!(overview.backups[0].state.problem, None);
    owner.recovery_key().await.unwrap().key.expose().to_owned()
}

pub async fn finished(owner: &Session) -> BackupOverview {
    for _ in 0..300 {
        let overview = owner.backups().await.unwrap();
        if !overview.running {
            return overview;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the backup does not finish");
}

pub fn refusal(error: Error) -> ProblemCode {
    match error {
        Error::Refused(problem) => problem.code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Emil, who runs the hub, and Anna, who is a member.
pub async fn family(hub: &TestHub) -> (Session, Session) {
    let emil = owner(hub).await;
    let anna = emil.add_person("Anna").await.unwrap();
    let link: HubLink = emil.invite(anna.id, false).await.unwrap().link.parse().unwrap();
    let found = FoundHub::from_link(&link).await.unwrap();
    let anna = found.sign_up(&link, form("anna", "Anna", "battery staple")).await.unwrap();
    (emil, anna)
}

/// Emil and Anna, and Leo, who is not supposed to find out.
pub async fn family_with_leo(hub: &TestHub) -> (Session, Session, Session) {
    let (emil, anna) = family(hub).await;
    let leo = emil.add_person("Leo").await.unwrap();
    let link: HubLink = emil.invite(leo.id, false).await.unwrap().link.parse().unwrap();
    let found = FoundHub::from_link(&link).await.unwrap();
    let leo = found.sign_up(&link, form("leo", "Leo", "paper clips")).await.unwrap();
    (emil, anna, leo)
}

/// The connection the AI will use, put together from the hub's files.
pub fn ai_role(data: &Path) -> PgConnectOptions {
    role(data, "home", "hub_ai")
}

/// The same for another part of the hub and its own database.
pub fn role(data: &Path, database: &str, role: &str) -> PgConnectOptions {
    let config = std::fs::read_to_string(data.join("postgres/data-19/postgresql.conf")).unwrap();
    let port = config.lines().find_map(|line| line.strip_prefix("port = ")).unwrap().parse().unwrap();
    let password = std::fs::read_to_string(data.join(format!("secrets/database-{database}"))).unwrap();
    let options = PgConnectOptions::new_without_pgpass().host("127.0.0.1").port(port);
    options.username(role).password(&password).database(database)
}

/// The hub makes its first restore point right after starting, and nobody can connect for that moment.
pub async fn connect(options: &PgConnectOptions) -> PgConnection {
    for _ in 0..100 {
        match PgConnection::connect_with(options).await {
            Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("55000") => {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            other => return other.unwrap(),
        }
    }
    panic!("the database stays closed");
}

/// Every place in the folder of a hub where a word stands: tables as `database.table`, and files that are not a database.
/// Restore points are left out, because nobody can look into them.
pub async fn stands_in(data: &Path, word: &str) -> Vec<String> {
    let admin = role(data, "admin", "hub_admin");
    let mut there = vec![];
    // Those that are only closed while a restore point is made open again.
    let all: Vec<String> = sqlx::query_scalar(
        "select datname from pg_database where not datistemplate and datname !~ '_restore_[0-9a-f]{32}$'",
    )
    .fetch_all(&mut connect(&admin.clone().database("postgres")).await)
    .await
    .unwrap();
    for database in all {
        let mut connection = connect(&admin.clone().database(&database)).await;
        let tables: Vec<String> = sqlx::query_scalar(
            "select format('%I.%I', nspname, relname) from pg_class c join pg_namespace n on n.oid = relnamespace
             where relkind in ('r', 'm') and nspname not in ('pg_catalog', 'information_schema', 'pg_toast')",
        )
        .fetch_all(&mut connection)
        .await
        .unwrap();
        for table in tables {
            let hex: String = word.bytes().map(|byte| format!("{byte:02x}")).collect();
            let look = format!("select exists (select from {table} t where t::text ~* '{word}|{hex}')");
            if sqlx::query_scalar(AssertSqlSafe(look)).fetch_one(&mut connection).await.unwrap() {
                there.push(format!("{database}.{table}"));
            }
        }
    }
    let mut folders = vec![data.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.extend((entry.file_name() != "postgres").then_some(path));
            } else if std::fs::read(&path).unwrap_or_default().windows(word.len()).any(|part| part == word.as_bytes()) {
                there.push(path.strip_prefix(data).unwrap().display().to_string());
            }
        }
    }
    there
}

/// The harness's own books about an account.
pub async fn books(hub: &TestHub, user: uuid::Uuid) -> PgConnection {
    database(hub, "chats", user).await
}

/// One of the databases that every account has for itself.
pub async fn database(hub: &TestHub, kind: &str, user: uuid::Uuid) -> PgConnection {
    let name = format!("{kind}_{}", &user.simple().to_string()[18..]);
    let password = std::fs::read_to_string(hub.folder.path().join(format!("secrets/database-{name}"))).unwrap();
    connect(&ai_role(hub.folder.path()).username(&name).password(&password).database(&name)).await
}

/// Waits for a change that concerns `topic` and does not just say that everything may be new.
pub async fn hears(changes: &mut (impl Stream<Item = Changed> + Unpin), topic: &str) -> bool {
    let heard = async {
        while let Some(changed) = changes.next().await {
            if changed.topics.is_some() && changed.concerns(&[topic]) {
                return true;
            }
        }
        false
    };
    tokio::time::timeout(Duration::from_secs(5), heard).await.unwrap_or(false)
}

/// Writes into a field of a thing.
pub async fn set_field(session: &Session, thing: uuid::Uuid, of: Audience, title: &str, is: &str) {
    let field = SetField { of, title: title.into(), is: Some(is.into()), kind: None, before: None };
    session.set_field(thing, &field).await.unwrap();
}

/// What somebody sees of a thing, by title.
pub async fn fields(session: &Session, thing: uuid::Uuid) -> Vec<(Audience, String, String)> {
    let all = session.fields(thing).await.unwrap().fields.into_iter();
    let mut all: Vec<_> = all.map(|one| (one.of, one.column.title.clone(), one.is.reads().to_owned())).collect();
    all.sort_by(|a, b| a.1.cmp(&b.1));
    all
}

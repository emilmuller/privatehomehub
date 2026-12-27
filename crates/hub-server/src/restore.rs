//! Restores a home from a backup onto a hub that has no owner yet: from the app that sets it up, or from a terminal.

use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
use axum::{Json, Router, extract::State, routing::post};
use hub_backup::Opener;
use hub_postgres::Engine;
use hub_protocol::{
    FoundBackup, HubKey, HubLink, InspectLink, LinkPurpose, PlaceConfig, ProblemCode, RestoreHome, Restored,
    RestoredHome, Secret,
};
use hub_web::ApiError;
use tokio::sync::{Mutex, Notify};

use crate::{
    Config, SETUP_LINK_FILE,
    app::App,
    control::{self, Control},
    secrets::Secrets,
};

/// Lies in the data folder until a restored hub has started for the first time. If it can't, it may be replaced again.
const FRESH: &str = "restored-just-now";

/// Lets a hub without an owner be replaced by one from a backup.
pub struct Restore {
    data: PathBuf,
    postgres_programs: Option<PathBuf>,
    /// Only one at a time.
    alone: Mutex<()>,
    ready: Notify,
}

impl Restore {
    pub fn new(data: PathBuf, postgres_programs: Option<PathBuf>) -> Self {
        Self { data, postgres_programs, alone: Mutex::default(), ready: Notify::new() }
    }

    pub async fn is_ready(&self) {
        self.ready.notified().await;
    }

    async fn prepare(&self, place: PlaceConfig, recovery_key: &str) -> anyhow::Result<RestoredHome> {
        let _alone = self.alone.try_lock().context("The hub is already restoring a backup")?;
        let (restored, hub_key) = prepare(&self.data, self.postgres_programs.as_deref(), place, recovery_key).await?;
        self.ready.notify_one();
        Ok(RestoredHome { restored, hub_key })
    }
}

/// Nobody has an account on this hub yet, so whoever has its setup link may do this.
pub fn router() -> Router<App> {
    Router::new().route("/setup/backups", post(backups)).route("/setup/restore", post(restore))
}

async fn ensure_new(app: &App, secret: &str) -> Result<(), ApiError> {
    match app.vault.link(secret).await?.purpose {
        LinkPurpose::Claim => Ok(()),
        _ => Err(ApiError::bad_request("This hub is already set up")),
    }
}

async fn backups(State(app): State<App>, Json(link): Json<InspectLink>) -> Result<Json<Vec<FoundBackup>>, ApiError> {
    ensure_new(&app, &link.secret).await?;
    app.backups.found().await.map(Json).map_err(ApiError::internal)
}

async fn restore(State(app): State<App>, Json(asked): Json<RestoreHome>) -> Result<Json<RestoredHome>, ApiError> {
    ensure_new(&app, &asked.secret).await?;
    // Goes on when the app does not wait for it.
    let place = asked.place.clone();
    let restored = tokio::spawn(async move { app.restore.prepare(asked.place, asked.recovery_key.expose()).await });
    // Whatever goes wrong is about the backup or its key, and the owner has to know what it is.
    restored.await.map_err(ApiError::internal)?.map(Json).map_err(|error| match error.downcast_ref() {
        Some(hub_blobs::Error::WrongKey | hub_blobs::Error::BadKey(_)) => {
            ApiError::new(ProblemCode::WrongKey, error.to_string())
        }
        _ => {
            tracing::warn!("The backup can't be restored: {error:#}");
            ApiError::bad_request(hub_backup::problem(&error, &place))
        }
    })
}

async fn prepare(
    data: &Path,
    postgres_programs: Option<&Path>,
    place: PlaceConfig,
    recovery_key: &str,
) -> anyhow::Result<(Restored, HubKey)> {
    let key = recovery_key.parse().context("The recovery key is incorrect. Check it for typos")?;
    let opener = Opener {
        programs: Engine::install(&data.join("postgres"), postgres_programs).await?,
        password: |hub| Secrets::open(hub)?.database_password("admin"),
    };
    std::fs::write(data.join(FRESH), "")?;
    let restored = hub_backup::prepare(data, place, key, &opener).await.inspect_err(|_| drop(is_proven(data)))?;
    tracing::info!("Restored the backup from {}", restored.made);
    let hub_key = Secrets::open(&hub_backup::prepared(data))?.identity()?.key();
    Ok((restored, hub_key))
}

/// The hub with this data works, so nobody replaces it any more.
pub fn is_proven(data: &Path) -> anyhow::Result<()> {
    match std::fs::remove_file(data.join(FRESH)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Restores a home from a backup, from a terminal on the hub's own computer. Also says whether a hub runs there now.
///
/// One that runs already does it itself, as it does for the app, and starts again with it. It may have an account of its
/// own, and PostgreSQL has to start in that one to read what was restored.
pub async fn restore_here(config: &Config, place: PlaceConfig, recovery_key: &str) -> anyhow::Result<(Restored, bool)> {
    let data = config.data()?;
    let setup_link = data.join(SETUP_LINK_FILE);
    let has_owner = data.join("secrets").exists() && !setup_link.exists() && !data.join(FRESH).exists();
    ensure!(!has_owner, "The hub in {} is already set up. Restore the backup into an empty folder", data.display());
    std::fs::create_dir_all(&data)?;
    let Some(_nobody_else) = Control::open(&data).await? else {
        ensure!(control::is_ready(&data).await, "The hub didn't start. See the log in the folder logs");
        let link = std::fs::read_to_string(setup_link).context("The hub is already set up")?;
        let link: HubLink = link.trim().parse()?;
        let hub = hub_client::Hub::from_link(&link).await?;
        let (_, restored) = hub.restore(&link, place, Secret::new(recovery_key.trim())).await?;
        return Ok((restored, true));
    };
    let (restored, _) = prepare(&data, config.postgres_programs.as_deref(), place, recovery_key).await?;
    hub_backup::finish(&data)?;
    Ok((restored, false))
}

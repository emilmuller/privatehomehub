use std::path::Path;

use hub_protocol::{
    machine::{LogPage, LogQuery, Machine},
    updates::{AutomaticUpdates, Updates},
};
use hub_release::{Download, Package, Part, Release, Sealed, save, unpack, version};
use reqwest::Method;

use crate::{
    Error, Hub, Session,
    hub::{problem, read, url},
};

/// A newer version of this program, which the hub has for it.
#[derive(Clone)]
pub struct NewApp {
    hub: Hub,
    pub release: Release,
    package: Package,
}

impl Hub {
    /// The app that was made together with this hub, if it is newer than this one. The hub only passes it on: this
    /// checks who made it.
    pub async fn newer_app(&self) -> Result<Option<NewApp>, Error> {
        self.newer(Part::App).await
    }

    /// The same for the helper of a computer without the app.
    pub async fn newer_helper(&self) -> Result<Option<NewApp>, Error> {
        self.newer(Part::Helper).await
    }

    async fn newer(&self, part: Part) -> Result<Option<NewApp>, Error> {
        if !hub_release::trusts_somebody() {
            return Ok(None);
        }
        let (http, address) = self.road.now(false);
        let sealed: Sealed = match read(http.get(url(&address, "/app/release")).send().await?).await {
            // It was built by hand.
            Err(Error::Refused(_)) => return Ok(None),
            sealed => sealed?,
        };
        let release = sealed.open()?;
        if release.version <= version() {
            return Ok(None);
        }
        let package = release.package(part)?.clone();
        Ok(Some(NewApp { hub: self.clone(), release, package }))
    }

    /// Something that this app left out until somebody needs it, see `hub-extras`. A hub of another version may not know
    /// it. `heard` hears how many bytes have come.
    pub async fn extra(&self, download: &Download, file: &Path, heard: impl FnMut(u64) + Send) -> Result<(), Error> {
        self.save(&format!("/app/extra/{}", download.fingerprint), download, file, heard).await
    }

    async fn save(
        &self,
        path: &str,
        download: &Download,
        file: &Path,
        heard: impl FnMut(u64) + Send,
    ) -> Result<(), Error> {
        let (http, address) = self.road.now(true);
        let reply = http.get(url(&address, path)).send().await?;
        if !reply.status().is_success() {
            return Err(problem(reply).await);
        }
        Ok(save(download, file, reply.bytes_stream(), heard).await?)
    }
}

impl NewApp {
    /// Gets the programs and puts them into `programs`, which is there only if all of it worked. `heard` hears how far
    /// it is, from 0 to 1.
    pub async fn get(&self, programs: &Path, mut heard: impl FnMut(f32) + Send) -> Result<(), Error> {
        let path = format!("/{}/package/{}", self.package.part.name(), self.package.target);
        let (file, programs) = (programs.with_extension("package"), programs.to_owned());
        let size = self.package.download.size.max(1) as f32;
        self.hub.save(&path, &self.package.download, &file, |bytes| heard(bytes as f32 / size)).await?;
        let unpacked = hub_tasks::spawn_blocking(move || {
            unpack(&file, &programs)?;
            std::fs::remove_file(&file).map_err(hub_release::Error::from)
        });
        Ok(unpacked.await.map_err(|_| Error::Protocol)??)
    }
}

/// The version of the hub, which only administrators see and decide about.
impl Session {
    pub async fn hub_updates(&self) -> Result<Updates, Error> {
        self.get("/hub/updates").await
    }

    /// How the computer is doing that the hub runs on. Only for administrators.
    pub async fn hub_computer(&self) -> Result<Machine, Error> {
        self.get("/hub/computer").await
    }

    /// The newest lines that one of the programs of the hub has written down. Only for administrators.
    pub async fn hub_logs(&self, query: &LogQuery) -> Result<LogPage, Error> {
        read(self.send(Method::GET, "/hub/computer/logs", |request| request.query(query)).await?).await
    }

    /// Whether the hub installs new versions by itself, at night.
    pub async fn update_hub_by_itself(&self, on: bool) -> Result<(), Error> {
        self.send(Method::PUT, "/hub/updates/automatic", |request| request.json(&AutomaticUpdates { on }))
            .await
            .map(drop)
    }

    pub async fn look_for_hub_update(&self) -> Result<Updates, Error> {
        self.post("/hub/updates/look", &()).await
    }

    /// Has the hub get the newest version and start again with it. How far it is comes with [`Self::hub_updates`].
    pub async fn update_hub(&self) -> Result<(), Error> {
        self.send(Method::POST, "/hub/updates/install", |request| request).await.map(drop)
    }
}

//! Starts the hub without a window whenever its user signs in to the computer. The owner can switch that on and off, in
//! the app as well as with `homehub-server autostart`.

use std::path::{Path, PathBuf};

use anyhow::Context;
use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use hub_autostart::{Entry, Program};
use hub_live::{Live, To};
use hub_protocol::StartByItself as Setting;
use hub_web::{Administrator, ApiError};

use crate::{app::App, config::Config, programs};

/// Said when it changes.
const START_BY_ITSELF: &str = "start-by-itself";

pub fn router() -> Router<App> {
    Router::new().route("/hub/start-by-itself", get(starts).put(set))
}

/// `null` for a hub that cannot do that, such as the one of the test home.
async fn starts(State(app): State<App>, _: Administrator) -> Result<Json<Option<Setting>>, ApiError> {
    let on = app.start_by_itself.as_ref().map(|hub| hub.is_on()).transpose()?;
    Ok(Json(on.map(|on| Setting { on })))
}

async fn set(
    State(app): State<App>,
    State(live): State<Live>,
    _: Administrator,
    Json(Setting { on }): Json<Setting>,
) -> Result<StatusCode, ApiError> {
    app.start_by_itself.as_ref().ok_or_else(ApiError::not_found)?.set(on)?;
    live.tell(To::Everyone, START_BY_ITSELF);
    Ok(StatusCode::NO_CONTENT)
}

/// The program without a window, with the settings of a hub.
#[derive(Clone)]
pub struct StartByItself {
    program: PathBuf,
    arguments: Vec<String>,
    entry: Entry,
}

impl StartByItself {
    /// Starts the program without a window that is next to this one, with the same settings. `None` when there is no
    /// such program, or when this is not a hub to keep.
    pub fn of(config: &Config) -> anyhow::Result<Option<Self>> {
        let Some(programs) = programs::of_this_hub() else { return Ok(None) };
        Self::in_folder(programs.programs(), config)
    }

    /// The same for the programs in a folder.
    pub fn in_folder(programs: &Path, config: &Config) -> anyhow::Result<Option<Self>> {
        let Some(arguments) = config.arguments()? else { return Ok(None) };
        let program = programs.join(hub_keeper::file_name(hub_keeper::KEEPER));
        let name = if hub_keeper::is_tryout() { "private-home-hub-test" } else { "private-home-hub" };
        let hub = Program { name, title: "Private Home Hub", path: &program, arguments: &arguments };
        let entry = Entry::new(&hub)?;
        Ok(Some(Self { program, arguments, entry }))
    }

    pub fn is_on(&self) -> anyhow::Result<bool> {
        self.entry.is_on()
    }

    pub fn set(&self, on: bool) -> anyhow::Result<()> {
        self.entry.set(on)
    }

    /// Starts it now, the way it starts by itself if it does that.
    pub fn start_now(&self) -> anyhow::Result<()> {
        if self.is_on().unwrap_or(false) && self.entry.start()? {
            return Ok(());
        }
        hub_keeper::start_alone(&self.program, &self.arguments)
            .with_context(|| format!("Couldn't start {}", self.program.display()))
    }
}

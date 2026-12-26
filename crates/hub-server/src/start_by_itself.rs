//! Starts the hub whenever its computer starts, or for a hub that belongs to one user, whenever that user signs in. The
//! owner can switch that on and off, in the app as well as with `homehub-server autostart`.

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
    let Some(hub) = &app.start_by_itself else { return Ok(Json(None)) };
    Ok(Json(Some(Setting { on: hub.is_on()?, needs_administrator: matches!(**hub, StartByItself::Service) })))
}

async fn set(
    State(app): State<App>,
    State(live): State<Live>,
    _: Administrator,
    Json(Setting { on, .. }): Json<Setting>,
) -> Result<StatusCode, ApiError> {
    let hub = app.start_by_itself.as_ref().ok_or_else(ApiError::not_found)?;
    // The hub has no right to change how the system starts it.
    if let StartByItself::Service = **hub {
        return Err(ApiError::refused("Change this in the app on the computer that the hub runs on"));
    }
    hub.set(on)?;
    live.tell(To::Everyone, START_BY_ITSELF);
    Ok(StatusCode::NO_CONTENT)
}

/// What starts the hub.
#[derive(Clone)]
pub enum StartByItself {
    /// The system, as an account of its own. See `hub-service`.
    Service,
    /// The program without a window, with the settings of a hub, for one user.
    Program { program: PathBuf, arguments: Vec<String>, entry: Entry },
}

impl StartByItself {
    /// Starts the program without a window that is next to this one, with the same settings. `None` when there is no
    /// such program, or when this is not a hub to keep.
    pub fn of(config: &Config) -> anyhow::Result<Option<Self>> {
        if hub_service::is_this() {
            return Ok(hub_service::state().map(|_| Self::Service));
        }
        let Some(programs) = programs::of_this_hub() else { return Ok(None) };
        Self::in_folder(programs.programs(), config)
    }

    /// The same for the programs of one user in a folder.
    pub fn in_folder(programs: &Path, config: &Config) -> anyhow::Result<Option<Self>> {
        let Some(arguments) = config.arguments()? else { return Ok(None) };
        let program = programs.join(hub_keeper::file_name(hub_keeper::KEEPER));
        let name = if hub_keeper::is_tryout() { "private-home-hub-test" } else { "private-home-hub" };
        let hub = Program { name, title: "Private Home Hub", path: &program, arguments: &arguments };
        let entry = Entry::new(&hub)?;
        Ok(Some(Self::Program { program, arguments, entry }))
    }

    pub fn is_on(&self) -> anyhow::Result<bool> {
        match self {
            Self::Service => hub_service::starts_automatically().context("The hub isn't installed"),
            Self::Program { entry, .. } => entry.is_on(),
        }
    }

    pub fn set(&self, on: bool) -> anyhow::Result<()> {
        match self {
            Self::Service => hub_service::set_automatic(on),
            Self::Program { entry, .. } => entry.set(on),
        }
    }

    /// Starts it now, the way it starts by itself if it does that.
    pub fn start_now(&self) -> anyhow::Result<()> {
        match self {
            Self::Service => hub_service::start(),
            Self::Program { entry, .. } if entry.is_on().unwrap_or(false) && entry.start()? => Ok(()),
            Self::Program { program, arguments, .. } => hub_keeper::start_alone(program, arguments)
                .with_context(|| format!("Couldn't start {}", program.display())),
        }
    }
}

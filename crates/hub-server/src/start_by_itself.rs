//! Starts the hub without a window whenever its user signs in to the computer. The owner can switch that on and off, in
//! the app as well as with `homehub-server start-by-itself`.

use anyhow::Context;
use auto_launch::{AutoLaunch, AutoLaunchBuilder, LinuxLaunchMode, WindowsEnableMode};
use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use hub_live::{Live, To};
use hub_protocol::StartByItself as Setting;
use hub_web::{ApiError, Owner};

use crate::{app::App, config::Config};

/// Said when it changes.
const START_BY_ITSELF: &str = "start-by-itself";

pub fn router() -> Router<App> {
    Router::new().route("/hub/start-by-itself", get(starts).put(set))
}

/// `null` for a hub that cannot do that, such as the one of the test home.
async fn starts(State(app): State<App>, _: Owner) -> Result<Json<Option<Setting>>, ApiError> {
    let on = app.start_by_itself.as_ref().map(|hub| hub.is_on()).transpose()?;
    Ok(Json(on.map(|on| Setting { on })))
}

async fn set(
    State(app): State<App>,
    State(live): State<Live>,
    _: Owner,
    Json(Setting { on }): Json<Setting>,
) -> Result<StatusCode, ApiError> {
    app.start_by_itself.as_ref().ok_or_else(ApiError::not_found)?.set(on)?;
    live.tell(To::Everyone, START_BY_ITSELF);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Clone)]
pub struct StartByItself(AutoLaunch);

impl StartByItself {
    /// Starts the program without a window that is next to this one, with the same settings. `None` when there is no
    /// such program, or when this is not a hub to keep.
    pub fn of(config: &Config) -> anyhow::Result<Option<Self>> {
        const HUBS: [&str; 2] = ["homehub-server", "homehub-background"];
        let this = std::env::current_exe()?;
        if !this.file_stem().is_some_and(|name| HUBS.iter().any(|hub| name == *hub)) {
            return Ok(None);
        }
        let program = this.with_file_name(format!("{}{}", HUBS[1], std::env::consts::EXE_SUFFIX));
        let Some(arguments) = config.arguments()?.filter(|_| program.exists()) else { return Ok(None) };
        let entry = AutoLaunchBuilder::new()
            .set_app_name("PrivateHomeHub")
            .set_app_path(program.to_str().context("this program is in a folder with an unusual name")?)
            .set_args(&arguments)
            .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
            .set_linux_launch_mode(LinuxLaunchMode::Systemd)
            .build()?;
        Ok(Some(Self(entry)))
    }

    pub fn is_on(&self) -> anyhow::Result<bool> {
        Ok(self.0.is_enabled()?)
    }

    pub fn set(&self, on: bool) -> anyhow::Result<()> {
        if !on {
            return Ok(self.0.disable()?);
        }
        self.0.enable()?;
        #[cfg(target_os = "linux")]
        start_without_anybody();
        Ok(())
    }
}

/// Nobody ever signs in to a small device that only runs the hub. This has systemd start what belongs to this user as
/// soon as the device is on.
#[cfg(target_os = "linux")]
fn start_without_anybody() {
    let done = std::process::Command::new("loginctl").arg("enable-linger").status();
    if !done.is_ok_and(|status| status.success()) {
        tracing::warn!("The hub starts when its user signs in, and not before. `loginctl enable-linger` changes that.");
    }
}

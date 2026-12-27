//! The keeper as a service of Windows, which starts and stops it. See `hub-service`.

use std::{
    ffi::OsString,
    io,
    sync::{Arc, OnceLock},
    time::Duration,
};

use hub_keeper::{Asked, Quit};
use windows_service::{
    define_windows_service,
    service::{ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType},
    service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle},
    service_dispatcher,
};

/// What is for the hub. Windows calls the service without anything of ours.
static ARGUMENTS: OnceLock<Vec<String>> = OnceLock::new();

/// How long Windows waits for the hub to finish what it is doing.
const PATIENCE: Duration = Duration::from_secs(90);

define_windows_service!(called, serve);

pub fn run(arguments: Vec<String>) -> io::Result<()> {
    let _ = ARGUMENTS.set(arguments);
    // Windows ignores the name, because there is only one service in this program.
    service_dispatcher::start("", called).map_err(io::Error::other)
}

fn serve(_: Vec<OsString>) {
    if let Err(error) = try_to_serve() {
        tracing::error!(%error, "Windows doesn't hear how the hub is");
    }
}

fn try_to_serve() -> windows_service::Result<()> {
    let (quit, windows) = (Quit::default(), Arc::new(OnceLock::<ServiceStatusHandle>::new()));
    let service = service_control_handler::register("", {
        let (quit, windows) = (quit.clone(), windows.clone());
        move |control| match control {
            ServiceControl::Stop | ServiceControl::Preshutdown => {
                if let Some(windows) = windows.get() {
                    let _ = windows.set_service_status(status(ServiceState::StopPending, 0));
                }
                quit.ask();
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    })?;
    let _ = windows.set(service);
    service.set_service_status(status(ServiceState::Running, 0))?;
    // After an error, Windows starts it again. That is also how a newer keeper takes the place of this one.
    let code = match crate::run(ARGUMENTS.get().map_or(&[], Vec::as_slice), &quit) {
        Ok(Asked::Stop | Asked::Nothing) => 0,
        Ok(Asked::Follow) => 1,
        Err(_) => 2,
    };
    service.set_service_status(status(ServiceState::Stopped, code))
}

fn status(state: ServiceState, code: u32) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: match state {
            // This comes earlier than a shutdown and leaves more time.
            ServiceState::Running => ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN,
            _ => ServiceControlAccept::empty(),
        },
        exit_code: if code == 0 { ServiceExitCode::NO_ERROR } else { ServiceExitCode::ServiceSpecific(code) },
        checkpoint: 0,
        wait_hint: PATIENCE,
        process_id: None,
    }
}

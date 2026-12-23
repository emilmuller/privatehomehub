use std::{sync::mpsc, thread};

use hub_messenger::Position;
use jiff::Timestamp;
use tokio::sync::mpsc::UnboundedSender;
use windows::{
    Devices::Geolocation::{
        GeolocationAccessStatus, Geolocator, Geoposition, PositionAccuracy, PositionChangedEventArgs,
    },
    Foundation::TypedEventHandler,
    core::{Error, HRESULT},
};

use crate::{AGAIN, Found, Problem};

/// Metres. Less than that is mostly noise.
const LEAST_MOVE: f64 = 4.;

pub fn follow(found: UnboundedSender<Found>) {
    // Windows answers these calls in its own time, so they get a thread to wait in.
    thread::spawn(move || {
        if let Err(error) = look(&found) {
            tracing::warn!(%error, "Windows does not say where this computer is");
            let _ = found.send(Err(problem(&error)));
        }
    });
}

fn problem(error: &Error) -> Problem {
    const ACCESS_DENIED: HRESULT = HRESULT(0x8007_0005_u32.cast_signed());
    if error.code() == ACCESS_DENIED { Problem::NotAllowed } else { Problem::Unknown }
}

fn look(found: &UnboundedSender<Found>) -> windows::core::Result<()> {
    if Geolocator::RequestAccessAsync()?.join()? == GeolocationAccessStatus::Denied {
        let _ = found.send(Err(Problem::NotAllowed));
        return Ok(());
    }
    let locator = Geolocator::new()?;
    locator.SetDesiredAccuracy(PositionAccuracy::High)?;
    locator.SetMovementThreshold(LEAST_MOVE)?;
    let (moved, moves) = mpsc::channel();
    let handler = TypedEventHandler::new(
        move |_: windows::core::Ref<Geolocator>, event: windows::core::Ref<PositionChangedEventArgs>| {
            if let Some(event) = event.as_ref() {
                let _ = moved.send(event.Position()?);
            }
            Ok(())
        },
    );
    let token = locator.PositionChanged(&handler)?;
    let mut last = locator.GetGeopositionAsync()?.join();
    while !found.is_closed() {
        let said = match &last {
            Ok(place) => read(place).map_err(|error| problem(&error)),
            Err(error) => Err(problem(error)),
        };
        if found.send(said).is_err() {
            break;
        }
        last = match moves.recv_timeout(AGAIN) {
            Ok(place) => Ok(place),
            Err(_) => locator.GetGeopositionAsync()?.join(),
        };
    }
    locator.RemovePositionChanged(token)
}

fn read(place: &Geoposition) -> windows::core::Result<Position> {
    let place = place.Coordinate()?;
    let point = place.Point()?.Position()?;
    // Windows leaves out what it does not know, or says that it is not a number.
    let known = |value: windows::core::Result<windows::Foundation::IReference<f64>>| {
        value.and_then(|value| value.Value()).ok().filter(|value| value.is_finite())
    };
    let speed = known(place.Speed());
    Ok(Position {
        latitude: point.Latitude,
        longitude: point.Longitude,
        accuracy: place.Accuracy().ok().filter(|accuracy| accuracy.is_finite()),
        // Whoever stands still goes nowhere.
        heading: known(place.Heading()).filter(|_| speed.is_some_and(|speed| speed > 0.7)),
        speed,
        // Old news from Windows is still where it is now.
        at: Timestamp::now(),
    })
}

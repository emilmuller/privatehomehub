//! New software for a device: what there is, and how far it is.

use hub_protocol::house::{NewFirmware, UpdateStage, Updating};

/// Such as `Version 3.0 · 480 KB`.
pub fn about_update(new: &NewFirmware) -> String {
    let size = new.size.map(|size| hub_words::size(i64::try_from(size).unwrap_or(i64::MAX)));
    [Some(format!("Version {}", new.version)), size].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// What is going on right now, in one line.
pub fn how_far(updating: &Updating) -> String {
    match updating.stage {
        UpdateStage::Waits => "Waiting for another update to finish".into(),
        UpdateStage::Downloads => "Downloading from the manufacturer".into(),
        UpdateStage::Asks => "Waiting for the device to respond".into(),
        UpdateStage::Fetches => match updating.done {
            Some(done) => format!("Transferring to the device, {}%", (done.clamp(0., 1.) * 100.).floor()),
            None => "Transferring to the device".into(),
        },
        UpdateStage::Installs => "Installing. The device restarts".into(),
        UpdateStage::Failed => updating.problem.clone().unwrap_or_else(|| "Couldn't update the device".into()),
        UpdateStage::Other => "Updating".into(),
    }
}

/// How much of everything is done, from 0 to 1. The device takes most of the time, because its radio is slow.
pub fn share_done(updating: &Updating) -> f32 {
    let (from, to) = match updating.stage {
        UpdateStage::Waits | UpdateStage::Downloads => (0., 0.02),
        UpdateStage::Asks => (0.03, 0.05),
        UpdateStage::Fetches => (0.05, 0.85),
        UpdateStage::Installs => (0.9, 1.),
        UpdateStage::Failed | UpdateStage::Other => (0., 0.),
    };
    from + (to - from) * updating.done.unwrap_or(0.).clamp(0., 1.) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_far_it_is() {
        let at = |stage, done| Updating { stage, done, ..Updating::default() };
        assert_eq!(how_far(&at(UpdateStage::Fetches, Some(0.437))), "Transferring to the device, 43%");
        let shares = [
            at(UpdateStage::Waits, None),
            at(UpdateStage::Asks, None),
            at(UpdateStage::Fetches, Some(0.)),
            at(UpdateStage::Fetches, Some(1.)),
            at(UpdateStage::Installs, None),
        ];
        assert!(shares.iter().map(share_done).is_sorted(), "it never goes back");
        let new = NewFirmware { version: "3.0".into(), size: Some(480_000), notes: None };
        assert_eq!(about_update(&new), "Version 3.0 · 480 KB");
        assert_eq!(about_update(&NewFirmware { size: None, ..new }), "Version 3.0");
    }
}

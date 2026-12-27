//! How people write days and times where this computer is, from its own settings.

use std::sync::LazyLock;

pub use hub_words::Region;
#[cfg(target_os = "windows")]
use jiff::civil::Weekday;

/// Read once: people hardly ever change this, and it is asked for in every frame.
pub fn region() -> &'static Region {
    static REGION: LazyLock<Region> = LazyLock::new(|| {
        #[cfg(target_os = "windows")]
        if let Ok(region) = from_windows() {
            return region;
        }
        Region::from_locale(&sys_locale::get_locale().unwrap_or_default())
    });
    &REGION
}

#[cfg(target_os = "windows")]
fn from_windows() -> windows::core::Result<Region> {
    use windows::System::UserProfile::GlobalizationPreferences;

    // Counts from Sunday, which is 0.
    let first = GlobalizationPreferences::WeekStartsOn()?.0 as i8;
    let clock = GlobalizationPreferences::Clocks()?.GetAt(0)?.to_string();
    Ok(Region {
        first_weekday: Weekday::from_sunday_zero_offset(first).unwrap_or(Weekday::Monday),
        clock_24: clock != "12HourClock",
        country: Some(GlobalizationPreferences::HomeGeographicRegion()?.to_string()).filter(|code| code.len() == 2),
    })
}

mod appearance;
mod background;
mod customize;
mod home_screen;
mod licenses;
mod people;
mod privacy;
mod security;
mod your_home;

pub use appearance::APPEARANCE;
pub use background::BACKGROUND;
pub use customize::CUSTOMIZE;
pub use home_screen::HOME_SCREEN;
pub use licenses::show_licenses;
pub use people::{PEOPLE, person};
pub use privacy::PRIVACY;
pub use security::{SECURITY, Security};
pub use your_home::YOUR_HOME;

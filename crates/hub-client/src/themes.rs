use hub_themes::{Choice, Year};
use reqwest::Method;

use crate::{Error, Session, calendar::here};

/// The table that says how the apps look, for whoever follows the changes.
pub const LOOK: &str = "theme_choice";

impl Session {
    /// What whoever is signed in chose, and when the themes of holidays are on.
    pub async fn themes(&self) -> Result<Year, Error> {
        self.get(&here("/themes")).await
    }

    pub async fn choose_theme(&self, choice: &Choice) -> Result<(), Error> {
        self.send(Method::PUT, "/themes/choice", |request| request.json(choice)).await.map(drop)
    }
}

use hub_themes::{Choice, Theme, Themes};
use reqwest::Method;

use crate::{Error, Session, calendar::here};

/// The tables that say how the apps look, for whoever follows the changes: what this person chose, and the themes made at
/// home.
pub const LOOK: [&str; 2] = ["theme_choice", "themes"];

impl Session {
    /// Everything that an app has to know to look right for whoever is signed in.
    pub async fn themes(&self) -> Result<Themes, Error> {
        self.get(&here("/themes")).await
    }

    pub async fn choose_theme(&self, choice: &Choice) -> Result<(), Error> {
        self.send(Method::PUT, "/themes/choice", |request| request.json(choice)).await.map(drop)
    }

    /// Adds a theme for everyone at home. Answers with its id.
    pub async fn make_theme(&self, theme: &Theme) -> Result<Theme, Error> {
        self.post("/themes", theme).await
    }

    pub async fn change_theme(&self, theme: &Theme) -> Result<(), Error> {
        self.send(Method::PUT, &format!("/themes/{}", theme.id), |request| request.json(theme)).await.map(drop)
    }

    pub async fn delete_theme(&self, id: &str) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/themes/{id}"), |request| request).await.map(drop)
    }
}

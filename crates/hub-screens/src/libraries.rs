//! Libraries that programs on devices import, see `hub-libraries`. Here, a program only gets what the hub already has: while
//! somebody looks at a page, nothing is downloaded.

use std::collections::BTreeSet;

use hub_libraries::{Libraries, LibraryError};
use hub_protocol::screens::Look;
use uuid::Uuid;

use crate::{ScreenError, Screens, check::each_on_device, programs};

/// More than this no page needs, and whoever sends more wants something else.
const MOST: usize = 12;

/// Says to every program in it where its libraries are.
pub async fn bring_libraries(libraries: &Libraries, look: &mut Look) {
    let mut places = Vec::new();
    for program in programs(look) {
        places.push(libraries.places(&program.page).await.unwrap_or_else(|error| {
            tracing::warn!(%error, "a program gets no libraries");
            Default::default()
        }));
    }
    // They are visited in the same order again.
    let mut places = places.into_iter();
    let _ = each_on_device(&mut look.parts, &mut |program| {
        program.libraries = places.next().unwrap_or_default();
        Ok::<_, ()>(())
    });
}

impl Screens {
    /// Gets what the programs in a page of another home need and nobody here has used yet. That home has put it together,
    /// and the name of a bundle says what must be in it.
    pub(crate) async fn take_libraries(&self, home: Uuid, look: &Look) {
        let programs = programs(look);
        let places = programs.iter().flat_map(|program| program.libraries.values());
        let bundles: BTreeSet<_> = places.filter_map(|place| Some(place.split_once('/')?.0)).take(MOST).collect();
        for bundle in bundles.into_iter().filter(|name| name.chars().all(|letter| letter.is_ascii_hexdigit())) {
            // The rest of the page works without it.
            if let Err(error) = self.take_library(home, bundle).await {
                tracing::warn!(%error, "a program of another home gets no libraries");
            }
        }
    }

    async fn take_library(&self, home: Uuid, bundle: &str) -> Result<(), ScreenError> {
        if !self.libraries.has(bundle).await? {
            let files = self.homes.get(home, &format!("/libraries/{bundle}")).await?;
            self.libraries.take(bundle, files).await?;
        }
        Ok(())
    }
}

impl From<LibraryError> for ScreenError {
    fn from(error: LibraryError) -> Self {
        match error {
            LibraryError::Database(error) => Self::Database(error),
            other => Self::Broken(other.to_string()),
        }
    }
}

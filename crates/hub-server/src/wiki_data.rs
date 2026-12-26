//! Lets the pages of the wiki show what is in the databases.

use futures::future::BoxFuture;
use hub_home::Asking;
use hub_protocol::{
    screens::{Look, Touch},
    wiki_data::LiveBlock,
};
use hub_screens::{OnWiki, PageFor, ScreenError, Screens};
use hub_web::ApiError;
use hub_wiki::{Data, Viewing, Visit, Wrong};

pub struct OnPages(pub Screens);

fn page_for(viewing: &Viewing) -> PageFor {
    let Viewing { of, owner, person, time_zone } = viewing.clone();
    PageFor { audience: of, owner, person, time_zone }
}

fn wrong(error: ScreenError) -> Wrong {
    match error {
        ScreenError::Broken(words) | ScreenError::Unshown(words) | ScreenError::Refused(words) => Wrong::Broken(words),
        other => Wrong::Unclear(other.to_string()),
    }
}

impl Data for OnPages {
    fn look<'a>(
        &'a self,
        viewing: &'a Viewing,
        Visit { page, user, person }: Visit,
        name: &'a str,
        block: LiveBlock<'a>,
        touch: Touch,
    ) -> BoxFuture<'a, Result<Look, ApiError>> {
        let by = OnWiki { asking: Asking { user, person }, page, name };
        Box::pin(async move { Ok(self.0.look_on_page(&page_for(viewing), by, block, touch).await?) })
    }

    fn tell<'a>(
        &'a self,
        viewing: &'a Viewing,
        block: LiveBlock<'a>,
        new: bool,
    ) -> BoxFuture<'a, Result<String, Wrong>> {
        Box::pin(async move { self.0.tell_on_page(&page_for(viewing), block, new).await.map_err(wrong) })
    }

    fn values<'a>(&'a self, viewing: &'a Viewing, asks: Vec<&'a str>) -> BoxFuture<'a, Vec<Result<String, Wrong>>> {
        Box::pin(async move {
            let values = self.0.values_on_page(&page_for(viewing), &asks).await;
            values.into_iter().map(|value| value.map_err(wrong)).collect()
        })
    }
}

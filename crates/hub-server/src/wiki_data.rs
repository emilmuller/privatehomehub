//! Lets the pages of the wiki show what is in the databases.

use futures::future::BoxFuture;
use hub_home::{Asking, Doer, Home, Origin};
use hub_protocol::{
    screens::{Look, Touch},
    tables::{TableCard, TableChange, TableChanged, TableRows, TableView},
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

    fn tables<'a>(&'a self, viewing: &'a Viewing) -> BoxFuture<'a, Result<Vec<TableCard>, ApiError>> {
        Box::pin(async move {
            let (home, _) = self.0.database_of(&page_for(viewing)).await?;
            Ok(hub_tables::all(&home, viewing.of).await?)
        })
    }

    fn table<'a>(
        &'a self,
        viewing: &'a Viewing,
        name: &'a str,
        view: &'a TableView,
    ) -> BoxFuture<'a, Result<TableRows, ApiError>> {
        Box::pin(async move {
            let (home, zone) = self.0.database_of(&page_for(viewing)).await?;
            Ok(hub_tables::open(&home, viewing.of, name, view, &zone).await?)
        })
    }

    fn change_table<'a>(
        &'a self,
        viewing: &'a Viewing,
        name: &'a str,
        change: &'a TableChange,
    ) -> BoxFuture<'a, Result<TableChanged, ApiError>> {
        Box::pin(async move {
            let (home, zone) = self.0.database_of(&page_for(viewing)).await?;
            hub_tables::change(&home, viewing.of, name, change, &zone).await?;
            let is_written_down = !matches!(change, TableChange::Explain { .. });
            Ok(TableChanged { deed: Doer::now().filter(|_| is_written_down).map(|doer| doer.deed) })
        })
    }

    fn origins<'a>(
        &'a self,
        viewing: &'a Viewing,
        name: &'a str,
        key: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<(Origin, bool)>, ApiError>> {
        Box::pin(async move {
            let (home, zone) = self.0.database_of(&page_for(viewing)).await?;
            Ok(hub_tables::origins(&home, viewing.of, name, key, &zone).await?)
        })
    }

    fn database<'a>(&'a self, viewing: &'a Viewing) -> BoxFuture<'a, Result<Home, ApiError>> {
        Box::pin(async move { Ok(self.0.database_of(&page_for(viewing)).await?.0) })
    }
}

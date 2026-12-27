//! Printing. The browser of the computer does it, see [`hub_views::paper`].

use std::path::PathBuf;

use gpui_kit::{App, actions};
use hub_client::Error;
use hub_views::paper::Sheet;
use uuid::Uuid;

use crate::{online::online, open::open_elsewhere, undo::did_not_work};

actions!(
    app,
    [
        /// A page prints what it shows. The app has the key for it.
        Print
    ]
);

/// Opens it in the browser, which asks for the printer right away. When the app itself runs in one, that is a download.
pub fn print(sheet: Sheet, cx: &mut App) {
    print_when(async move { Ok(sheet) }, cx);
}

/// The same for what first has to come from the hub.
pub fn print_when(sheet: impl Future<Output = Result<Sheet, Error>> + Send + 'static, cx: &mut App) {
    let sheet = online(cx, sheet);
    cx.spawn(async move |cx| {
        let opened = match sheet.await {
            Ok(sheet) => cx.update(|cx| open(&sheet, cx)).await,
            Err(error) => Err(error),
        };
        if let Err(error) = opened {
            cx.update(|cx| did_not_work("Couldn't print this.", &error, cx));
        }
    })
    .detach();
}

fn open(sheet: &Sheet, cx: &mut App) -> gpui_kit::Task<Result<(), Error>> {
    let page = sheet.page();
    let write = async move |path: PathBuf| Ok(hub_disk::write(path, page).await?);
    open_elsewhere(Uuid::now_v7(), &format!("{}.html", sheet.title), write, cx)
}

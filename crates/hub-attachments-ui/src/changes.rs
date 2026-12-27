//! How a change to what is attached gets to the hub, and back.

use std::rc::Rc;

use futures::{FutureExt, future::BoxFuture};
use gpui_kit::{App, Task};
use hub_app::{Account, online};
use hub_client::{
    Error, Session,
    protocol::{attachments::ChangeAttachments, search::Named},
};

/// Undoes a change.
pub type Back = Box<dyn FnOnce(Session) -> BoxFuture<'static, Result<(), Error>>>;

/// Saves a change. Whoever has something of their own to save along with it, such as one time of a repeating event, brings
/// one.
pub type Save = Rc<dyn Fn(ChangeAttachments, &mut App) -> Task<Result<Back, Error>>>;

/// For anything that the hub keeps as one thing.
pub fn save_to(of: Named) -> Save {
    Rc::new(move |change, cx| {
        let (session, to) = (Account::session(cx), of.clone());
        let saved = online(cx, {
            let (to, change) = (to.clone(), change.clone());
            async move { session.change_attachments(&to, &change).await }
        });
        cx.spawn(async move |_| {
            saved.await?;
            let back: Back = Box::new(move |session| {
                async move { session.change_attachments(&to, &change.back()).await.map(drop) }.boxed()
            });
            Ok(back)
        })
    })
}

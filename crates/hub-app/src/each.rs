//! Doing the same with several things that somebody chose.

use futures::{StreamExt, stream};
use hub_client::{Error, Session};

/// Does something with every one, a few at a time. If it does not work for some, it is still done for the others. Says
/// for which ones it worked.
pub async fn each_of<T, F>(session: Session, all: Vec<T>, call: impl Fn(Session, T) -> F) -> (Vec<T>, Result<(), Error>)
where
    T: Clone,
    F: Future<Output = Result<(), Error>>,
{
    const AT_ONCE: usize = 6;
    let calls = all.into_iter().map(|one| {
        let call = call(session.clone(), one.clone());
        async move { (one, call.await) }
    });
    let mut calls = stream::iter(calls).buffer_unordered(AT_ONCE);
    let (mut done, mut all) = (Vec::new(), Ok(()));
    while let Some((one, answer)) = calls.next().await {
        match answer {
            Ok(()) => done.push(one),
            Err(error) => all = all.and(Err(error)),
        }
    }
    (done, all)
}

/// The same, when it only matters whether it worked.
pub async fn each<T, F>(session: Session, all: Vec<T>, call: impl Fn(Session, T) -> F) -> Result<(), Error>
where
    T: Clone,
    F: Future<Output = Result<(), Error>>,
{
    each_of(session, all, call).await.1
}

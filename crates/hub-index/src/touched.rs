//! What a piece of work changes on the way, whichever part of the hub keeps it.
//!
//! The databases of the family and of each person write that down by themselves, see `hub_home::changes`. A part with books
//! of its own calls [`touched`] when it makes, changes or deletes something, which does nothing unless somebody watches.

use std::sync::{Mutex, PoisonError};

use hub_search::Key;
use uuid::Uuid;

use crate::Audience;

/// More than this is not listed one by one.
const MOST: usize = 1000;

/// Something that somebody made, changed or deleted.
#[derive(Debug, Clone, PartialEq)]
pub struct Touched {
    pub key: Key,
    pub how: Touch,
    /// The shelves that it stood on or stands on, as far as whoever changed it said so.
    pub on: Vec<Audience>,
    /// The kind and the name of what is gone, because nobody can look that up any more.
    pub was: Option<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    Added,
    Changed,
    Deleted,
}

tokio::task_local! {
    static TOUCHED: Mutex<Vec<Touched>>;
}

/// Runs this, and says what it touched, in the order in which it began to. What it leaves to others to do later is not in
/// it.
pub async fn watched<F: Future>(work: F) -> (F::Output, Vec<Touched>) {
    TOUCHED
        .scope(Mutex::default(), async {
            let output = work.await;
            let touched = TOUCHED.with(|all| std::mem::take(&mut *all.lock().unwrap_or_else(PoisonError::into_inner)));
            (output, touched)
        })
        .await
}

/// Says that this has just been deleted, with its kind and its name.
pub fn gone(source: &'static str, id: Uuid, (kind, name): (&str, &str), on: Option<Audience>) {
    touched(source, id, Touch::Deleted, on);
    let _ = TOUCHED.try_with(|all| {
        let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(one) = all.iter_mut().find(|one| one.key == Key::new(source, id)) {
            one.was = Some((kind.into(), name.into()));
        }
    });
}

/// Says that this has just been made, changed or deleted, and on which shelf it stood or stands, if that is known.
pub fn touched(source: &'static str, id: Uuid, how: Touch, on: Option<Audience>) {
    let _ = TOUCHED.try_with(|all| {
        let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
        let key = Key::new(source, id);
        let known = all.iter().position(|one| one.key == key);
        let at = match known {
            Some(at) => at,
            None if all.len() >= MOST => return,
            None => {
                all.push(Touched { key, how, on: Vec::new(), was: None });
                all.len() - 1
            }
        };
        let one = &mut all[at];
        one.how = match (one.how, how) {
            // What is new stays new, whatever is done to it afterwards.
            (Touch::Added, Touch::Changed) => Touch::Added,
            // Whoever only says that it changed does not know more.
            (Touch::Deleted, Touch::Changed) => Touch::Deleted,
            (_, how) => how,
        };
        if let Some(on) = on.filter(|on| !one.on.contains(on)) {
            one.on.push(on);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_whoever_watches_hears_what_is_touched() {
        let [page, file] = [Uuid::now_v7(), Uuid::now_v7()];
        touched("files", file, Touch::Added, None);
        let ((), seen) = watched(async {
            touched("files", file, Touch::Added, None);
            touched("files", file, Touch::Changed, None);
            touched("wiki", page, Touch::Changed, Some(Audience::Home));
            touched("wiki", page, Touch::Changed, Some(Audience::Own(file)));
        })
        .await;
        let one = |source: &'static str, id, how, on| Touched { key: Key::new(source, id), how, on, was: None };
        assert_eq!(
            seen,
            [
                one("files", file, Touch::Added, vec![]),
                one("wiki", page, Touch::Changed, vec![Audience::Home, Audience::Own(file)]),
            ]
        );
    }
}

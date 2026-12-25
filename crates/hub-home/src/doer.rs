//! Who is behind what happens right now.
//!
//! The databases write it down with every row that changes, see [`changes`](crate::changes). What the hub does without
//! anybody, such as fetching a calendar, has nobody behind it and is not written down.

use std::sync::OnceLock;

use uuid::Uuid;

/// Somebody who does something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Doer {
    /// Everything that belongs together has the same one, such as all that one request changes.
    pub deed: Uuid,
    /// Who does it, or whom the assistant does it for. Nobody if the assistant does it for the whole family, or if it is
    /// somebody in another home.
    pub person: Option<Uuid>,
    pub is_assistant: bool,
}

tokio::task_local! {
    static DOER: OnceLock<Doer>;
}

impl Doer {
    /// Begins something new.
    pub fn new(person: Option<Uuid>, is_assistant: bool) -> Self {
        Self { deed: Uuid::now_v7(), person, is_assistant }
    }

    /// Who does what runs right now.
    pub fn now() -> Option<Self> {
        DOER.try_with(|doer| doer.get().copied()).ok().flatten()
    }

    /// Does this work in their name.
    pub async fn does<F: Future>(self, work: F) -> F::Output {
        DOER.scope(OnceLock::from(self), work).await
    }

    /// Does work of which it turns out on the way who is behind it, such as a request. Whatever is a part of something
    /// that somebody does already stays with them.
    pub async fn turns_out<F: Future>(work: F) -> F::Output {
        match Self::now() {
            Some(_) => work.await,
            None => DOER.scope(OnceLock::new(), work).await,
        }
    }

    /// Does what the hub does by itself on the way, such as preparing a database that somebody needs.
    pub async fn nobody<F: Future>(work: F) -> F::Output {
        DOER.scope(OnceLock::new(), work).await
    }

    /// It turned out who it is. The first who says so is right.
    pub fn is(person: Option<Uuid>, is_assistant: bool) {
        let _ = DOER.try_with(|doer| doer.get_or_init(|| Self::new(person, is_assistant)).deed);
    }

    /// The way the databases read it.
    pub(crate) fn written(self) -> String {
        let person = self.person.map_or_else(|| "nobody".into(), |person| person.to_string());
        format!("{} {person} {}", self.deed, if self.is_assistant { "assistant" } else { "person" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn it_turns_out_once_who_does_something() {
        assert_eq!(Doer::now(), None);
        let [anna, bob] = [Uuid::now_v7(), Uuid::now_v7()];
        // Outside of any work, nobody hears it.
        Doer::is(Some(anna), false);
        assert_eq!(Doer::now(), None);
        Doer::turns_out(async {
            assert_eq!(Doer::now(), None);
            Doer::is(Some(anna), false);
            Doer::is(Some(bob), false);
            assert_eq!(Doer::now().unwrap().person, Some(anna));
        })
        .await;
        let assistant = Doer::new(Some(bob), true);
        // A request that the assistant makes for somebody is a part of what the assistant does.
        let inner = assistant.does(Doer::turns_out(async {
            Doer::is(Some(bob), false);
            Doer::now()
        }));
        assert_eq!(inner.await, Some(assistant));
    }
}

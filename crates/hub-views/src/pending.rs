//! What somebody did here and the hub does not say yet. It counts until then, so nothing flickers, whatever arrives in
//! between.

use std::time::Duration;

use hub_protocol::{Comment, Talk, Who};
use uuid::Uuid;
use web_time::Instant;

/// The hub knows it for this long and still says something else, so somebody has changed it again since, maybe on
/// another device.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Pending {
    heart: Option<Step<bool>>,
    /// Counts the hearts, because somebody can press faster than the hub answers.
    number: usize,
    said: Vec<Step<Comment>>,
    taken_back: Vec<Step<Uuid>>,
}

struct Step<T> {
    what: T,
    /// When the hub said that it has it.
    known: Option<Instant>,
}

impl<T> Step<T> {
    fn new(what: T) -> Self {
        Self { what, known: None }
    }

    fn counts(&self) -> bool {
        self.known.is_none_or(|known| known.elapsed() < PATIENCE)
    }
}

impl Pending {
    pub fn hear(&mut self, talk: &Talk, me: Uuid) {
        if self.heart.as_ref().is_some_and(|heart| heart.what == talk.is_loved_by(me) || !heart.counts()) {
            self.heart = None;
        }
        let is_there = |id: Uuid| talk.comments.iter().any(|comment| comment.id == id);
        self.said.retain(|step| !is_there(step.what.id) && step.counts());
        self.taken_back.retain(|step| is_there(step.what) && step.counts());
    }

    pub fn heart(&self) -> Option<bool> {
        self.heart.as_ref().map(|heart| heart.what)
    }

    pub fn hearts(&self, talk: &Talk, me: &Who) -> Vec<Who> {
        let mut hearts = talk.hearts.clone();
        match self.heart() {
            Some(true) if !talk.is_loved_by(me.id) => hearts.push(me.clone()),
            Some(false) => hearts.retain(|who| who.id != me.id),
            _ => {}
        }
        hearts
    }

    pub fn comments<'a>(&'a self, talk: &'a Talk) -> impl Iterator<Item = &'a Comment> {
        let is_there = |id: Uuid| talk.comments.iter().any(|comment| comment.id == id);
        let new = self.said.iter().map(|step| &step.what).filter(move |comment| !is_there(comment.id));
        let is_gone = |id: Uuid| self.taken_back.iter().any(|step| step.what == id);
        talk.comments.iter().chain(new).filter(move |comment| !is_gone(comment.id))
    }

    /// The answer goes to [`heart_answered`](Self::heart_answered) with the number.
    pub fn set_heart(&mut self, on: bool) -> usize {
        self.number += 1;
        self.heart = Some(Step::new(on));
        self.number
    }

    pub fn heart_answered(&mut self, number: usize, went_well: bool) {
        // Only the last one matters.
        if number == self.number {
            self.heart = self.heart.take().filter(|_| went_well);
            if let Some(heart) = &mut self.heart {
                heart.known = Some(Instant::now());
            }
        }
    }

    pub fn say(&mut self, comment: Comment) {
        self.said.push(Step::new(comment));
    }

    pub fn said(&mut self, id: Uuid, went_well: bool) {
        self.said.retain(|step| step.what.id != id || went_well);
        for step in self.said.iter_mut().filter(|step| step.what.id == id) {
            step.known = Some(Instant::now());
        }
    }

    pub fn take_back(&mut self, id: Uuid) {
        self.taken_back.push(Step::new(id));
    }

    pub fn taken_back(&mut self, id: Uuid, went_well: bool) {
        self.taken_back.retain(|step| step.what != id || went_well);
        for step in self.taken_back.iter_mut().filter(|step| step.what == id) {
            step.known = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::*;

    fn who(number: u128) -> Who {
        Who { id: Uuid::from_u128(number), name: format!("Person {number}"), home: None }
    }

    fn comment(id: u128) -> Comment {
        let id = Uuid::from_u128(id);
        Comment { id, author: who(1), text: "Nice".into(), at: Timestamp::now(), removable: true, waits: false }
    }

    fn ids(pending: &Pending, talk: &Talk) -> Vec<u128> {
        pending.comments(talk).map(|comment| comment.id.as_u128()).collect()
    }

    #[test]
    fn what_somebody_does_shows_until_the_hub_says_it_too() {
        let (me, mut pending) = (who(1), Pending::default());
        let mut talk = Talk { hearts: vec![who(2)], comments: vec![comment(10)], homes: Vec::new() };
        let number = pending.set_heart(true);
        pending.say(comment(11));
        // The hub still says what was before, although it has answered.
        pending.heart_answered(number, true);
        pending.said(Uuid::from_u128(11), true);
        pending.hear(&talk, me.id);
        assert_eq!((pending.hearts(&talk, &me).len(), ids(&pending, &talk)), (2, vec![10, 11]));
        // Once it does, there is only one of each.
        talk.hearts.push(me.clone());
        talk.comments.push(comment(11));
        assert_eq!((pending.hearts(&talk, &me).len(), ids(&pending, &talk)), (2, vec![10, 11]));
        pending.hear(&talk, me.id);
        assert_eq!(pending.heart(), None);
        pending.take_back(Uuid::from_u128(10));
        assert_eq!(ids(&pending, &talk), [11]);
        pending.taken_back(Uuid::from_u128(10), false);
        assert_eq!(ids(&pending, &talk), [10, 11]);
    }

    #[test]
    fn only_the_last_heart_counts() {
        let (me, mut pending) = (who(1), Pending::default());
        let (first, second) = (pending.set_heart(true), pending.set_heart(false));
        pending.heart_answered(first, false);
        assert_eq!(pending.heart(), Some(false));
        pending.heart_answered(second, false);
        assert_eq!((pending.heart(), pending.hearts(&Talk::default(), &me).len()), (None, 0));
    }
}

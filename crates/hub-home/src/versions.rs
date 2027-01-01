//! Things of which every version is a row, such as pages and automations. The newest row counts, and nothing is ever written
//! over, so each change can be undone.

use uuid::Uuid;

/// What happened to one of them, the newest first.
#[derive(Debug, Clone, Default)]
pub struct Steps(pub Vec<Step>);

#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct Step {
    pub id: Uuid,
    /// Set if somebody went back to a version with this step, instead of making a new one.
    pub copy_of: Option<Uuid>,
    pub removed: bool,
}

impl Steps {
    /// The version that counts now. None if all of them are undone.
    pub fn counts(&self) -> Option<Uuid> {
        self.counted(0)
    }

    /// The version that counted before this one was made.
    pub fn before(&self, version: Uuid) -> Option<Uuid> {
        self.counted(self.0.iter().position(|step| step.id == version)? + 1)
    }

    /// The one that counted after this step.
    fn counted(&self, step: usize) -> Option<Uuid> {
        let step = self.0.get(step)?;
        let Some(version) = step.copy_of else { return Some(step.id) };
        let was_there = self.0.iter().any(|other| other.id == version && !other.removed);
        (!(step.removed && was_there)).then_some(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step for each of these, the oldest first: its number, which version it is a copy of, and whether it is removed.
    fn steps(all: &[(u128, Option<u128>, bool)]) -> Steps {
        let step = |&(id, copy_of, removed): &(u128, Option<u128>, bool)| Step {
            id: Uuid::from_u128(id),
            copy_of: copy_of.map(Uuid::from_u128),
            removed,
        };
        Steps(all.iter().rev().map(step).collect())
    }

    fn number(version: Option<Uuid>) -> Option<u128> {
        version.map(|version| version.as_u128())
    }

    #[test]
    fn undoing_goes_back_step_by_step() {
        let made = [(1, None, false), (2, None, false), (3, None, false)];
        let all = steps(&made);
        assert_eq!((number(all.counts()), number(all.before(Uuid::from_u128(3)))), (Some(3), Some(2)));

        // The third is undone, and then the second.
        let all = steps(&[&made[..], &[(4, Some(2), false)]].concat());
        assert_eq!((number(all.counts()), number(all.before(Uuid::from_u128(2)))), (Some(2), Some(1)));
        let all = steps(&[&made[..], &[(4, Some(2), false), (5, Some(1), false)]].concat());
        assert_eq!((number(all.counts()), number(all.before(Uuid::from_u128(1)))), (Some(1), None));

        // Everything is undone. What is made afterwards comes after nothing.
        let undone = [(1, None, false), (2, Some(1), true)];
        assert_eq!(number(steps(&undone).counts()), None);
        let all = steps(&[&undone[..], &[(3, None, false)]].concat());
        assert_eq!((number(all.counts()), number(all.before(Uuid::from_u128(3)))), (Some(3), None));
    }

    #[test]
    fn what_was_undone_does_not_come_back_with_the_next_undo() {
        let all = steps(&[(1, None, false), (2, None, false), (3, Some(1), false), (4, None, false)]);
        assert_eq!((number(all.counts()), number(all.before(Uuid::from_u128(4)))), (Some(4), Some(1)));
    }

    #[test]
    fn deleting_can_be_undone_and_done_again() {
        let made = [(1, None, false), (2, None, true)];
        assert_eq!((number(steps(&made).counts())), Some(2));
        assert_eq!(number(steps(&made).before(Uuid::from_u128(2))), Some(1));
        let again = [&made[..], &[(3, Some(1), false), (4, Some(2), true)]].concat();
        assert_eq!(number(steps(&again).counts()), Some(2));
    }
}

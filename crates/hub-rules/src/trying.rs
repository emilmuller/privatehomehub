//! Tries a version of an automation in a home that doesn't exist, before it runs in the real one.

use std::collections::{BTreeSet, HashMap};

use hub_house_line::{Ask, RulesTried, TestProblem, TriedTest};
use hub_protocol::{
    Audience,
    house::{AutomationTest, FailedTest, Mistake},
};
use hub_typescript::Places;
use uuid::Uuid;

use crate::{Automations, Result, Running, Who, compiled, files, store::Row};

/// What came of it.
#[derive(Default)]
pub(crate) struct Tried {
    /// Those in its own code.
    pub tests: Vec<AutomationTest>,
    /// Also what wouldn't work any more in automations that use this one.
    pub mistakes: Vec<Mistake>,
}

impl Automations {
    /// Runs the tests of an automation, the way it is now.
    pub async fn tests(&self, who: &Who, id: Uuid) -> Result<Vec<AutomationTest>> {
        let kept = self.one(who, id).await?;
        // Most have none, and then nobody has to wait for it.
        if !kept.row.code.contains("test(") {
            return Ok(Vec::new());
        }
        Ok(self.try_out(who, kept.audience, &kept.row).await?.tests)
    }

    /// Starts this version together with those that it uses and those that use it, and runs their tests.
    pub(crate) async fn try_out(&self, who: &Who, audience: Audience, row: &Row) -> Result<Tried> {
        let (tried, places) = self.try_with(who, audience, row.clone()).await?;
        let mut mistakes = wrong(&tried, &places, &row.file);
        let is_own = |one: &(Option<String>, Mistake)| one.0.is_none();
        if !mistakes.iter().all(is_own)
            && let Some((_, before)) =
                self.everything().await?.into_iter().find(|(_, known)| known.automation == row.automation)
        {
            // Only what is wrong because of this change is a matter of this one.
            let (tried, places) = self.try_with(who, audience, before).await?;
            let old = wrong(&tried, &places, &row.file);
            mistakes.retain(|one| is_own(one) || !old.iter().any(|(other, _)| *other == one.0));
        }
        let own = tried.tests.into_iter().filter(|test| test.file == row.file);
        Ok(Tried {
            tests: own.map(|test| shown(test, &places)).collect(),
            mistakes: mistakes.into_iter().map(|(_, mistake)| mistake).collect(),
        })
    }

    async fn try_with(&self, who: &Who, audience: Audience, row: Row) -> Result<(RulesTried, HashMap<String, Places>)> {
        let (owner, file) = (self.owner(who, audience).await?, row.file.clone());
        let mut all = self.with(who, audience, row).await?;
        // What somebody else has for themselves isn't even mentioned.
        all.retain(|(its, _)| its.is_none() || *its == owner);
        let is_off: BTreeSet<String> =
            all.iter().filter(|(_, row)| !row.is_on).map(|(_, row)| row.file.clone()).collect();
        // It has to work once somebody turns it on, and so has what it uses.
        all.iter_mut().for_each(|(_, row)| row.is_on = true);
        let mut running = compiled(all);
        let uses = |one: &Running, other: &str| {
            one.compiled.as_ref().is_ok_and(|compiled| compiled.imports.iter().any(|name| name == other))
        };
        let mut about: BTreeSet<String> = [file.clone()].into();
        grow(&mut about, |about| {
            let is_one = |one: &&Running| about.iter().any(|name| uses(one, name)) && !is_off.contains(&one.row.file);
            running.iter().filter(is_one).map(|one| one.row.file.clone()).collect()
        });
        let mut needed = about.clone();
        grow(&mut needed, |needed| {
            let those = running.iter().filter(|one| needed.contains(&one.row.file));
            those.filter_map(|one| one.compiled.as_ref().ok()).flat_map(|one| one.imports.iter().cloned()).collect()
        });
        running.retain(|one| needed.contains(&one.row.file));
        let ask = Ask::TryOut { files: files(&running), about: about.into_iter().collect() };
        let tried = self.0.plugins.ask_smart_home(&ask).await?;
        let places = running.into_iter().filter_map(|one| Some((one.row.file, one.compiled.ok()?.places)));
        Ok((tried, places.collect()))
    }
}

/// Adds more until there is nothing new.
fn grow(all: &mut BTreeSet<String>, more: impl Fn(&BTreeSet<String>) -> Vec<String>) {
    loop {
        let before = all.len();
        all.extend(more(all));
        if all.len() == before {
            return;
        }
    }
}

/// The line in the code that somebody wrote, for a place such as `rules/evening:12:3`.
pub(crate) fn line_of(place: &str, places: &HashMap<String, Places>) -> Option<u32> {
    let mut parts = place.rsplitn(3, ':');
    let (column, line) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let file = parts.next()?.strip_prefix("rules/")?;
    places.get(file)?.written(line, column).map(|(line, _)| line)
}

fn shown(test: TriedTest, places: &HashMap<String, Places>) -> AutomationTest {
    let line = |place: Option<String>| line_of(&place?, places);
    let problem = test.problem.map(|TestProblem { words, place, clock, happened }| FailedTest {
        words: Places::in_words(&words, |file| places.get(file)),
        line: line(place),
        clock,
        happened,
    });
    AutomationTest { words: test.words, line: line(test.place), problem }
}

/// What is wrong, and for what isn't about this file itself, what that is about.
fn wrong(tried: &RulesTried, places: &HashMap<String, Places>, file: &str) -> Vec<(Option<String>, Mistake)> {
    let broken = tried.broken.iter().map(|(its, why)| {
        let why = Places::in_words(why, |file| places.get(file));
        if its == file {
            return (None, Mistake { words: format!("It doesn't start: {why}"), ..Mistake::default() });
        }
        let words = format!("“{its}” uses this and wouldn't start any more: {why}");
        (Some(its.clone()), Mistake { words, ..Mistake::default() })
    });
    let failed = tried.tests.iter().filter_map(|test| {
        let AutomationTest { words, line, problem } = shown(test.clone(), places);
        let FailedTest { words: why, line: at, clock, happened } = problem?;
        let clock = if clock.is_empty() { clock } else { format!(" at {clock}") };
        let before = if happened.is_empty() {
            String::new()
        } else {
            format!("\n  Until then, this happened in the test:\n  {}", happened.join("\n  "))
        };
        if test.file == file {
            let words = format!("The test “{words}” fails{clock}: {why}{before}");
            return Some((None, Mistake { line: at.or(line).unwrap_or_default(), column: 0, words }));
        }
        let said = format!("“{}” uses this, and its test “{words}” would fail{clock}: {why}{before}", test.file);
        Some((Some(format!("{} {words}", test.file)), Mistake { words: said, ..Mistake::default() }))
    });
    broken.chain(failed).collect()
}

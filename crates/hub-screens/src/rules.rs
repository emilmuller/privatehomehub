//! Rules: programs that put something right in the background, when what they care about has changed or at certain times.
//!
//! A rule says how things should be, not what to do about a change. So it can run at any time and more than once, and a
//! hub that was off catches up by running all of them. Because it leaves alone what is right already, its own changes do
//! not wake it for ever. If they do, it is broken.

use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

use hub_home::{Entry, Home};
use hub_live::{Changed, Live};
use hub_protocol::Audience;
use hub_vault::Vault;
use jiff::{Timestamp, Unit, civil::DateTime, tz::TimeZone};
use serde_json::Map;
use tokio::time::Instant;
use uuid::Uuid;

use crate::{Every, Reach, Row, Rules, ScreenError, Screens, Task, Viewer, heal, list, versions::mark};

/// How long a rule rests before it runs again. What happens in the meantime counts as one change.
const REST: Duration = Duration::from_secs(1);
/// A rule that has changed something this many times in a row chases its own tail.
const MOST_IN_A_ROW: u32 = 100;
/// Until the next try when a database was away.
const LATER: Duration = Duration::from_secs(10);

/// A rule of a program, as it is saved.
struct Known {
    row: Row,
    rules: Rules,
    /// Whose it is: an account and its person, or a circle, which is nobody in particular. Nothing if it is for everyone.
    owner: Option<(Uuid, Option<Uuid>)>,
    /// When it has to run, if it has to.
    due: Option<Instant>,
    ran: Option<Instant>,
    /// The minute, hour or day it ran in, at home.
    during: Option<DateTime>,
    in_a_row: u32,
}

impl Known {
    fn wake(&mut self) {
        let now = Instant::now();
        let rested = self.ran.map_or(now, |ran| now.max(ran + REST));
        self.due = Some(self.due.map_or(rested, |due| due.min(rested)));
    }

    fn cares_about(&self, topics: &BTreeSet<Arc<str>>) -> bool {
        self.rules.when.iter().any(|table| topics.contains(table.as_str()))
    }

    /// Why it ran, for people.
    fn reason(&self) -> String {
        let every = self.rules.every.map(|every| match every {
            Every::Minute => "every minute",
            Every::Hour => "every hour",
            Every::Day => "every day",
        });
        let when = (!self.rules.when.is_empty()).then_some("whenever its data changes");
        let times: Vec<_> = every.into_iter().chain(when).collect();
        format!("{} is checked automatically {}", self.row.name, times.join(" and "))
    }

    /// The minute, hour or day it is now, if it cares about that.
    fn moment(&self, now: DateTime) -> Option<DateTime> {
        let unit = match self.rules.every? {
            Every::Minute => Unit::Minute,
            Every::Hour => Unit::Hour,
            Every::Day => return Some(now.date().at(0, 0, 0, 0)),
        };
        now.round(jiff::civil::DateTimeRound::new().smallest(unit).mode(jiff::RoundMode::Trunc)).ok()
    }
}

/// Whose database and which program.
type Key = (Option<Uuid>, Uuid);

impl Screens {
    /// Keeps all rules, for as long as the hub runs.
    pub async fn keep_rules(self, live: Live, vault: Vault) {
        let mut news = live.listen_for_all();
        let mut known = HashMap::new();
        let mut is_stale = true;
        loop {
            if is_stale {
                match self.rules(&vault, &mut known).await {
                    Ok(()) => is_stale = false,
                    Err(error) => tracing::warn!("The rules of the home cannot be read: {error}"),
                }
            }
            let zone = self.zone_at_home().await;
            self.run_due(&mut known, &zone).await;
            let next = known.values().filter_map(|rule| rule.due).min();
            let next = if is_stale { Some(Instant::now() + LATER) } else { next };
            tokio::select! {
                changed = news.next() => match changed {
                    None => return,
                    Some(Changed::Everything) => {
                        is_stale = true;
                        known.values_mut().for_each(Known::wake);
                    }
                    Some(Changed::Topics(topics)) => {
                        is_stale |= topics.contains("screens");
                        known.values_mut().filter(|rule| rule.cares_about(&topics)).for_each(Known::wake);
                    }
                },
                () = tokio::time::sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => {}
                () = next_minute(), if known.values().any(|rule| rule.rules.every.is_some()) => {}
            }
            let now = Timestamp::now().to_zoned_datetime(zone).datetime();
            for rule in known.values_mut() {
                let moment = rule.moment(now);
                if moment.is_some() && moment != rule.during {
                    rule.wake();
                }
            }
        }
    }

    /// Finds the rules of all programs. One that is new or has changed has to run.
    async fn rules(&self, vault: &Vault, known: &mut HashMap<Key, Known>) -> Result<(), ScreenError> {
        let mut found = HashMap::new();
        let mut add = |rows: Vec<Row>, owner: Option<(Uuid, Option<Uuid>)>| {
            // A broken one stays as it is until somebody has repaired it.
            for row in rows.into_iter().filter(|row| row.broken.is_none()) {
                let Some(rules) = row.brings().rules else { continue };
                let key = (owner.map(|(user, _)| user), row.screen);
                let rule = match known.remove(&key) {
                    Some(same) if same.row.id == row.id => same,
                    _ => {
                        let due = Some(Instant::now());
                        Known { row, rules, owner, due, ran: None, during: None, in_a_row: 0 }
                    }
                };
                found.insert(key, rule);
            }
        };
        add(list(&self.family).await?, None);
        for (user, person) in vault.owners().await.map_err(|error| ScreenError::Slow(error.to_string()))? {
            if let Some(own) = self.private.open_if_there(user).await? {
                add(list(&own.home).await?, Some((user, Some(person))));
            }
        }
        for circle in self.private.circles().all() {
            if let Some(its) = self.private.open_if_there(circle.id).await? {
                add(list(&its.home).await?, Some((circle.id, None)));
            }
        }
        *known = found;
        Ok(())
    }

    async fn run_due(&self, known: &mut HashMap<Key, Known>, zone: &TimeZone) {
        for rule in known.values_mut() {
            if rule.due.is_none_or(|due| due > Instant::now()) {
                continue;
            }
            rule.due = None;
            rule.during = rule.moment(Timestamp::now().to_zoned_datetime(zone.clone()).datetime());
            let ran = self.run_rule(rule, zone).await;
            rule.ran = Some(Instant::now());
            tracing::debug!(rule = rule.row.name, whose = ?rule.owner, ?ran, "ran");
            match ran {
                Ok(true) => rule.in_a_row += 1,
                Ok(false) => rule.in_a_row = 0,
                // The new version tells of itself, and one that nothing helps rests until then.
                Err(ScreenError::Broken(_) | ScreenError::Unshown(_) | ScreenError::Refused(_)) => {}
                Err(error) => {
                    tracing::warn!("The rule of the screen {} has to wait: {error}", rule.row.id);
                    rule.due = Some(Instant::now() + LATER);
                }
            }
        }
    }

    /// Runs it, and says whether it has changed anything.
    async fn run_rule(&self, rule: &Known, zone: &TimeZone) -> Result<bool, ScreenError> {
        let own: Home;
        let house = Some(&self.plugins);
        let zone = zone.clone();
        let (reach, viewer) = match rule.owner {
            None => (
                Reach::new(Audience::Home, &self.family, &self.family, house),
                Viewer { id: Uuid::nil(), name: String::new(), zone },
            ),
            Some((user, person)) => {
                own = self.private.open(user).await?.home;
                let known = match person {
                    Some(person) => self.family.person(person).await?,
                    None => None,
                };
                let (id, name) = known.map(|person| (person.id, person.name)).unwrap_or_default();
                let audience = person.map_or(Audience::Circle(user), |_| Audience::Private);
                (Reach::new(audience, &own, &self.family, house), Viewer { id, name, zone })
            }
        };
        if rule.in_a_row >= MOST_IN_A_ROW {
            let problem = "rules: it keeps changing the same data, so it never comes to an end";
            mark(reach.own, rule.row.id, problem).await?;
            return Err(ScreenError::Broken(problem.into()));
        }
        let ran = heal::show(reach, &rule.row, &viewer, &Map::new(), || Task::Rule).await;
        if let Err(ScreenError::Refused(_)) = &ran {
            tracing::info!("The rule of the screen {} did nothing, because the screen refused it", rule.row.id);
        }
        let ran = ran?;
        if ran.has_changed {
            let name = &rule.row.name;
            let title = ran.said.unwrap_or_else(|| format!("{name} changed its data"));
            let entry = Entry::hub(format!("rule:{}", rule.row.screen), title).because(rule.reason());
            self.journal.write(rule.owner.map(|(owner, _)| owner), entry).await;
        }
        Ok(ran.has_changed)
    }

    /// Rules are about the home, so its days begin at midnight there.
    async fn zone_at_home(&self) -> TimeZone {
        let zone = self.family.time_zone().await.ok().flatten();
        zone.and_then(|zone| TimeZone::get(&zone).ok()).unwrap_or_else(TimeZone::system)
    }
}

/// Waits until the clock shows another minute.
async fn next_minute() {
    let into = Timestamp::now().as_second().rem_euclid(60).unsigned_abs();
    // A moment later, so that it never comes too early.
    tokio::time::sleep(Duration::from_secs(60 - into) + Duration::from_millis(50)).await;
}

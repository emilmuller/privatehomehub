//! What the rules will want of a device next, if nothing happens but that the time goes on. People see that at the device, so
//! nobody has to look for the automation that turns off a lamp at 23:00.

use hub_protocol::house::Command;
use serde::Deserialize;

/// What goes on in steps as short as this, such as a light that gets warmer with the evening, isn't one change after the
/// other for people. In milliseconds, as all times here.
const GRADUAL: i64 = 10 * 60_000;
/// So many changes of each state are shown.
const MOST: usize = 2;

/// A rule wants something else from this moment on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct Change {
    pub at: i64,
    pub wanted: Option<Command>,
}

/// One of the rules of a state of a device.
pub(crate) struct Voice<'a> {
    pub file: &'a str,
    pub wants: Option<&'a Command>,
    pub changes: &'a [Change],
}

impl<'a> Voice<'a> {
    fn wants_at(&self, time: i64) -> Option<&'a Command> {
        match self.changes.iter().rev().find(|change| change.at <= time) {
            Some(change) => change.wanted.as_ref(),
            None => self.wants,
        }
    }

    /// Whether it goes on in short steps from this moment on.
    fn is_gradual(&self, time: i64) -> bool {
        let soon = |change: &Change| change.at > time && change.at - time < GRADUAL;
        let is_step = |change: &Change| change.wanted.as_ref().is_some_and(|wanted| !wanted.to.is_null());
        self.changes.iter().any(|change| soon(change) && is_step(change))
    }
}

/// What rules will want of a part of a device, for the app.
#[derive(Debug, Clone, PartialEq)]
pub struct Ahead {
    /// In milliseconds since 1970.
    pub at: i64,
    /// The file with the rule that decides then.
    pub file: String,
    pub wants: Command,
}

/// The next times that the rules of a state want something else of the device, as many as people look at: when a lamp goes
/// off, and when it's on again. The first rule that wants something decides. What somebody has set by hand until a time
/// `holds` against all that comes before.
pub(crate) fn next(voices: &[Voice<'_>], holds: Option<i64>, is_secret: impl Fn(&str) -> bool) -> Vec<Ahead> {
    let mut times: Vec<i64> = voices.iter().flat_map(|voice| voice.changes).map(|change| change.at).collect();
    times.sort_unstable();
    times.dedup();
    let mut before = voices.iter().find_map(|voice| voice.wants);
    let mut all = Vec::new();
    for at in times {
        let decides = voices.iter().find_map(|voice| Some((voice, voice.wants_at(at)?)));
        let wants = decides.map(|(_, wants)| wants);
        let is_new = wants != before && holds.is_none_or(|until| at > until);
        before = wants;
        let Some((voice, wants)) = decides.filter(|_| is_new) else { continue };
        if all.len() == MOST || !wants.to.is_null() && voice.is_gradual(at) {
            break;
        }
        // When something happens that only some people know of isn't for everyone.
        if !is_secret(voice.file) {
            all.push(Ahead { at, file: voice.file.into(), wants: wants.clone() });
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn on() -> Command {
        Command::new("on")
    }

    fn off() -> Command {
        Command::new("off")
    }

    fn change(hour: i64, wanted: Option<Command>) -> Change {
        Change { at: hour * HOUR, wanted }
    }

    fn said(next: &[Ahead]) -> String {
        let words = next.iter().map(|next| format!("{} at {}, {}", next.wants.name, next.at / HOUR, next.file));
        words.collect::<Vec<_>>().join("; ")
    }

    #[test]
    fn the_first_rule_that_wants_something_decides_then_too() {
        let (on, off) = (on(), off());
        let party = [change(20, None)];
        let evening = [change(18, Some(on.clone())), change(23, Some(off.clone()))];
        let voices = [
            Voice { file: "party", wants: Some(&on), changes: &party },
            Voice { file: "evening", wants: Some(&off), changes: &evening },
        ];
        let public = |_: &str| false;
        assert_eq!(said(&next(&voices, None, public)), "off at 23, evening", "it's on until then anyway");
        assert_eq!(said(&next(&voices[1..], None, public)), "on at 18, evening; off at 23, evening");
        assert_eq!(said(&next(&voices[1..], Some(19 * HOUR), public)), "off at 23, evening");
        assert_eq!(
            said(&next(&voices[..1], None, public)),
            "",
            "nobody knows what becomes of a lamp that is left alone"
        );
        assert_eq!(said(&next(&voices, None, |file| file == "evening")), "");
    }

    #[test]
    fn a_light_that_changes_slowly_is_not_news_every_minute() {
        let level = |share: i32| Command::to("level", share);
        let wants = level(80);
        let steps: Vec<Change> =
            (1..6).map(|step| Change { at: step * 60_000, wanted: Some(level(80 - step as i32)) }).collect();
        let once = [change(22, Some(level(20)))];
        let of = |changes| [Voice { file: "evening", wants: Some(&wants), changes }];
        assert_eq!(next(&of(&steps), None, |_| false), []);
        assert_eq!(said(&next(&of(&once), None, |_| false)), "level at 22, evening");
    }
}

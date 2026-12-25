//! Tells somebody about what cannot wait until they look at Home, with the notifications of the system.

use std::{collections::BTreeSet, rc::Rc};

use gpui_kit::{App, Context, Entity};
use hub_app::{About, Nudge, Says, keep, line, nudge, take_back};
use hub_client::protocol::notices::{Notice, Weight};
use jiff::ZonedDateTime;

use crate::Today;

/// Outside of these hours, only danger makes a sound. The rest is still there in the morning.
const DAY: std::ops::Range<i8> = 7..22;

/// Does so for as long as somebody is signed in. `show_home` opens Home, where it is in front, with what can be done.
pub fn tell_what_cannot_wait(show_home: fn(&mut App), cx: &mut App) {
    drop(keep(cx, |cx| Tell::new(show_home, cx)));
}

struct Tell {
    today: Entity<Today>,
    show_home: fn(&mut App),
    /// What they have been told, or have seen.
    told: BTreeSet<String>,
    /// Those of them that the system still shows.
    up: BTreeSet<String>,
}

impl Tell {
    fn new(show_home: fn(&mut App), cx: &mut Context<Self>) -> Self {
        let today = Today::of(cx);
        cx.observe(&today, |this, _, cx| this.look(cx)).detach();
        Self { today, show_home, told: BTreeSet::new(), up: BTreeSet::new() }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let notices = self.today.read(cx).notices();
        for id in self.up.extract_if(.., |id| notices.iter().all(|notice| notice.id != *id)).collect::<Vec<_>>() {
            take_back(&id, cx);
        }
        let (is_day, is_looking) = (DAY.contains(&ZonedDateTime::now().hour()), cx.active_window().is_some());
        for notice in notices {
            if self.told.contains(&notice.id) || !is_worth_it(notice.weight, is_day) {
                continue;
            }
            self.told.insert(notice.id.clone());
            // Home shows it as well. But they may be somewhere else in the app, and smoke does not wait.
            if notice.weight == Weight::Danger || !is_looking {
                self.up.insert(notice.id.clone());
                nudge(tell(&notice, self.show_home), cx);
            }
        }
    }
}

fn is_worth_it(weight: Weight, is_day: bool) -> bool {
    match weight {
        Weight::Danger => true,
        Weight::Urgent => is_day,
        Weight::Matters | Weight::Note => false,
    }
}

fn tell(notice: &Notice, show_home: fn(&mut App)) -> Nudge {
    let says = Says::openly(notice.title.clone(), notice.text.clone());
    let is_danger = notice.weight == Weight::Danger;
    let nothing = line("Something needs attention", "Open Home to see it.");
    Nudge {
        id: notice.id.clone().into(),
        about: if is_danger { About::Danger } else { About::Attention },
        // Anybody near the screen should read that there is smoke. Anything else can have the name of an event in it.
        says: if is_danger { says } else { Says { name: nothing.clone(), nothing, ..says } },
        open: Rc::new(show_home),
        or: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(weight: Weight) -> Notice {
        Notice {
            id: "day:nobody-free#1".into(),
            kind: "day:nobody-free".into(),
            icon: "🚗".into(),
            title: "Nobody can take Leo to the dentist".into(),
            text: "Today at 14:00.".into(),
            weight,
            at: None,
            people: vec![],
            private: false,
            about: None,
            opens: None,
            presses: vec![],
        }
    }

    #[test]
    fn only_danger_wakes_anybody() {
        let all = [Weight::Note, Weight::Matters, Weight::Urgent, Weight::Danger];
        assert_eq!(all.map(|weight| is_worth_it(weight, true)), [false, false, true, true]);
        assert_eq!(all.map(|weight| is_worth_it(weight, false)), [false, false, false, true]);
    }

    #[test]
    fn what_is_on_the_calendar_is_only_for_those_who_chose_to_see_it() {
        let says = |weight| tell(&notice(weight), |_| {}).says;
        assert_eq!(says(Weight::Urgent).everything.title, "Nobody can take Leo to the dentist");
        assert_eq!(says(Weight::Urgent).name.title, "Something needs attention");
        assert_eq!(says(Weight::Danger).nothing, says(Weight::Danger).everything);
    }
}

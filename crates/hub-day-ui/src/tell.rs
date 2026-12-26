//! Tells somebody about what cannot wait until they look at it, with the notifications of the system.

use std::{collections::BTreeSet, rc::Rc};

use gpui_kit::{App, Context, Entity};
use hub_app::{About, Nudge, Says, Told, is_looked_at, keep, line, nudge, take_back};
use hub_client::protocol::notices::{Notice, Weight};
use hub_views::notices::is_worth_a_sound;
use jiff::ZonedDateTime;

use crate::{Today, whole::ATTENTION};

/// Does so for as long as somebody is signed in. `show` opens the window where it is, with what can be done.
pub fn tell_what_cannot_wait(show: fn(&mut App), cx: &mut App) {
    drop(keep(cx, |cx| Tell::new(show, cx)));
}

struct Tell {
    today: Entity<Today>,
    show: fn(&mut App),
    /// What they have been told, or have seen, also before the app was started.
    told: Told,
    /// Those of them that the system still shows.
    up: BTreeSet<String>,
}

impl Tell {
    fn new(show: fn(&mut App), cx: &mut Context<Self>) -> Self {
        let today = Today::of(cx);
        cx.observe(&today, |this, _, cx| this.look(cx)).detach();
        Self { today, show, told: Told::of(ATTENTION.id, cx), up: BTreeSet::new() }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let notices = self.today.read(cx).notices();
        for id in self.up.extract_if(.., |id| notices.iter().all(|notice| notice.id != *id)).collect::<Vec<_>>() {
            take_back(&id, cx);
        }
        let (hour, is_looking) = (ZonedDateTime::now().hour(), is_looked_at(ATTENTION.id, cx));
        for notice in notices {
            // Danger that is still there after a start is worth hearing about once more.
            let is_told = match notice.weight {
                Weight::Danger => self.up.contains(&notice.id),
                _ => self.told.contains(&notice.id),
            };
            if is_told || !is_worth_a_sound(notice.weight, hour) {
                continue;
            }
            self.told.insert(&notice.id);
            // They have it in front of them. But they may not be at the screen right now, and smoke does not wait.
            if notice.weight == Weight::Danger || !is_looking {
                self.up.insert(notice.id.clone());
                nudge(tell(&notice, self.show), cx);
            }
        }
    }
}

fn tell(notice: &Notice, show: fn(&mut App)) -> Nudge {
    let says = Says::openly(notice.title.clone(), notice.text.clone());
    let is_danger = notice.weight == Weight::Danger;
    let nothing = line("Something needs attention", "Open to see details.");
    Nudge {
        id: notice.id.clone().into(),
        about: if is_danger { About::Danger } else { About::Attention },
        // Anybody near the screen should read that there is smoke. Anything else can have the name of an event in it.
        says: if is_danger { says } else { Says { name: nothing.clone(), nothing, ..says } },
        open: Rc::new(show),
        or: None,
        thing: notice.opens.clone().or_else(|| notice.about.clone()),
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
    fn what_is_on_the_calendar_is_only_for_those_who_chose_to_see_it() {
        let says = |weight| tell(&notice(weight), |_| {}).says;
        assert_eq!(says(Weight::Urgent).everything.title, "Nobody can take Leo to the dentist");
        assert_eq!(says(Weight::Urgent).name.title, "Something needs attention");
        assert_eq!(says(Weight::Danger).nothing, says(Weight::Danger).everything);
    }
}

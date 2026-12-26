//! All programs that run on this device. Each one takes memory and time, and a long chat can have many.


use gpui_kit::{App, Context, Entity, WeakEntity};
use hub_app::{keep, online_at_quit, own_folder};
use hub_browser::{Browsers, Reach};
use hub_tasks::Instant;
use hub_ui::region;

use crate::Runner;

/// No more than this many run at once. What others show stays, and they begin anew when somebody comes back to them.
const MOST: usize = 5;

pub(crate) struct Running {
    pub browsers: Browsers,
    /// With the time when each of them was seen last.
    all: Vec<(WeakEntity<Runner>, Instant)>,
}

impl Running {
    pub fn all(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let folder = own_folder(cx).unwrap_or_else(std::env::temp_dir).join("programs");
        // The browser would go on without the app.
        cx.on_app_quit(|this: &mut Self, cx| {
            let browsers = this.browsers.clone();
            online_at_quit(cx, async move { browsers.stop().await })
        })
        .detach();
        // The app speaks English everywhere, with the clock of the country.
        let language = if region().clock_24 { "en-GB" } else { "en-US" };
        Self { browsers: Browsers::new(folder, Reach::PUBLIC).speaking(language).loud(), all: Vec::new() }
    }

    /// Somebody looks at this one now.
    pub fn seen(&mut self, runner: WeakEntity<Runner>) {
        self.all.retain(|(other, _)| other.upgrade().is_some() && *other != runner);
        self.all.push((runner, Instant::now()));
    }

    /// Which programs have to end, so that there is room for this one. Those that nobody has seen for the longest time go
    /// first, and those in sight stay.
    pub fn too_many(&self, new: &WeakEntity<Runner>, cx: &App) -> Vec<Entity<Runner>> {
        let others = self.all.iter().filter(|(runner, _)| runner != new);
        let running = others.filter_map(|(runner, _)| runner.upgrade());
        let running: Vec<_> = running.filter(|runner| runner.read(cx).is_running()).collect();
        let more = (running.len() + 1).saturating_sub(MOST);
        running.into_iter().filter(|runner| runner.read(cx).rests()).take(more).collect()
    }
}

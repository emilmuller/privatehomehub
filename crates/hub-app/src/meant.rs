//! Finds which page, setting or button somebody means when they put it in words that nobody thought of.
//!
//! Names and known words come first and need no hub, see [`called`](hub_views::called). The model that the hub searches
//! with knows the rest: "eyes hurt" is close to the dark mode, and "enlarge letters" to the text size.

use std::time::Duration;

use gpui_kit::{App, Task};
use hub_client::protocol::search::Closest;

use crate::{Account, online_aside};

/// Worse than this can be about anything.
const LEAST: f32 = 0.5;
/// So few letters say nothing yet.
const SHORTEST: usize = 4;
/// Somebody who stops typing for so long has probably typed what they mean.
const THOUGHT: Duration = Duration::from_millis(300);

/// Everything that something is called: its name, and what else people call it, with commas between.
pub fn all_names(name: &str, also: &str) -> Vec<String> {
    let names = std::iter::once(name).chain(also.split(',')).map(str::trim);
    names.filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

/// Which of these can be meant, the best first, and how good each is on the scale of what the hub finds. The words are what
/// somebody typed until now: when they go on, drop the task. Nothing is meant if the hub has no model for that, or cannot be
/// reached.
pub fn meant(words: &str, among: Vec<Vec<String>>, cx: &App) -> Task<Vec<(usize, f32)>> {
    let text = words.trim().to_owned();
    if text.chars().count() < SHORTEST {
        return Task::ready(Vec::new());
    }
    let session = Account::session(cx);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(THOUGHT).await;
        let ask = async move { session.closest(&Closest { text, among }).await };
        let good = cx.update(|cx| online_aside(cx, ask)).await.unwrap_or_default();
        let mut meant: Vec<_> = good.into_iter().enumerate().filter(|(_, good)| *good >= LEAST).collect();
        meant.sort_by(|(_, one), (_, other)| other.total_cmp(one));
        meant
    })
}

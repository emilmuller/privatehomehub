//! Choosing several things at once, and doing something with all of them.

use std::{collections::HashSet, ops::Deref};

use futures::{StreamExt, stream};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, ElementId, Hsla, Role, Window, div, px, white};
use hub_client::{Error, Session};
use hub_ui::{ActiveStyle, Button, Icon, StyledText, high};
use uuid::Uuid;

#[derive(Default)]
pub struct Chosen {
    ids: HashSet<Uuid>,
    /// Shift and a click choose everything from here.
    anchor: Option<Uuid>,
    /// Where the arrow keys go on from.
    last: Option<Uuid>,
}

impl Deref for Chosen {
    type Target = HashSet<Uuid>;

    fn deref(&self) -> &Self::Target {
        &self.ids
    }
}

impl Chosen {
    /// Chooses one, or no longer. With `range`, everything between the last one and this one. `shown` is all there is.
    pub fn choose(&mut self, index: usize, range: bool, shown: impl IntoIterator<Item = Uuid>) {
        let shown: Vec<Uuid> = shown.into_iter().collect();
        let Some(&id) = shown.get(index) else { return };
        self.last = Some(id);
        let anchor = self.anchor.filter(|_| range).and_then(|anchor| shown.iter().position(|id| *id == anchor));
        match anchor {
            Some(anchor) => self.ids.extend(&shown[anchor.min(index)..=anchor.max(index)]),
            None => {
                if !self.ids.remove(&id) {
                    self.ids.insert(id);
                }
                self.anchor = Some(id);
            }
        }
    }

    /// Chooses this one and no other.
    pub fn only(&mut self, id: Uuid) {
        self.ids = HashSet::from([id]);
        self.anchor = Some(id);
        self.last = Some(id);
    }

    /// Chooses exactly what is between where somebody began and this one.
    pub fn reach(&mut self, index: usize, shown: impl IntoIterator<Item = Uuid>) {
        let shown: Vec<Uuid> = shown.into_iter().collect();
        let Some(&id) = shown.get(index) else { return };
        let anchor = self.anchor.and_then(|anchor| shown.iter().position(|id| *id == anchor)).unwrap_or(index);
        self.ids = shown[anchor.min(index)..=anchor.max(index)].iter().copied().collect();
        self.anchor = Some(shown[anchor]);
        self.last = Some(id);
    }

    /// The one that was chosen last.
    pub fn last(&self) -> Option<Uuid> {
        self.last
    }

    pub fn choose_all(&mut self, shown: impl IntoIterator<Item = Uuid>) {
        self.ids = shown.into_iter().collect();
    }

    /// Forgets what is no longer there.
    pub fn keep(&mut self, shown: impl IntoIterator<Item = Uuid>) {
        if !self.ids.is_empty() {
            let shown: HashSet<Uuid> = shown.into_iter().collect();
            self.ids.retain(|id| shown.contains(id));
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn take(&mut self) -> Vec<Uuid> {
        std::mem::take(self).ids.into_iter().collect()
    }
}

/// Does something with every one, a few at a time. If it does not work for some, it is still done for the others. Says
/// for which ones it worked.
pub async fn each_of<F>(
    session: Session,
    ids: Vec<Uuid>,
    call: impl Fn(Session, Uuid) -> F,
) -> (Vec<Uuid>, Result<(), Error>)
where
    F: Future<Output = Result<(), Error>>,
{
    const AT_ONCE: usize = 6;
    let calls = ids.into_iter().map(|id| {
        let call = call(session.clone(), id);
        async move { (id, call.await) }
    });
    let mut calls = stream::iter(calls).buffer_unordered(AT_ONCE);
    let (mut done, mut all) = (Vec::new(), Ok(()));
    while let Some((id, answer)) = calls.next().await {
        match answer {
            Ok(()) => done.push(id),
            Err(error) => all = all.and(Err(error)),
        }
    }
    (done, all)
}

/// The same, when it only matters whether it worked.
pub async fn each<F>(session: Session, ids: Vec<Uuid>, call: impl Fn(Session, Uuid) -> F) -> Result<(), Error>
where
    F: Future<Output = Result<(), Error>>,
{
    each_of(session, ids, call).await.1
}

/// Rises from below while something is chosen, and says what can be done with it.
pub fn bar(
    count: usize,
    actions: impl FnOnce(&mut Window, &mut App) -> Vec<AnyElement>,
    on_none: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let style = cx.style();
    let up = crate::motion::spring("actions", f32::from(count > 0), window, cx);
    if up < 0.01 {
        return None;
    }
    // On the way down it still says how many there were.
    let last = window.use_keyed_state("chosen-count", cx, |_, _| count);
    if count > 0 {
        last.update(cx, |last, _| *last = count);
    }
    let count = *last.read(cx);
    let actions = actions(window, cx);
    let bar = div()
        .id("actions")
        .occlude()
        .flex()
        .items_center()
        .gap(px(6.))
        .h(high(44.))
        .pl(px(16.))
        .pr(px(8.))
        .rounded(px(12.))
        .border_1()
        .border_color(style.colors.flyout_border)
        .bg(style.colors.flyout)
        .shadow_xl()
        .child(div().text_strong(&style).pr(px(10.)).child(format!("{count} selected")))
        .children(actions)
        .child(Button::icon_only("chosen-none", Icon::Close, "Clear selection").on_click(on_none));
    let place = div().absolute().left_0().right_0().bottom(px(38. - 90. * (1. - up)));
    Some(place.flex().justify_center().child(bar).into_any_element())
}

/// The round button in the corner of something that can be chosen. `ring` and `fill` are its colours before that.
pub fn choose_button(
    id: ElementId,
    chosen: bool,
    visible: bool,
    (ring, fill): (Hsla, Hsla),
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let c = &cx.style().colors;
    let round = div().flex().items_center().justify_center().size(px(18.)).rounded_full().border_2();
    div()
        .id((id, "choose"))
        .role(Role::CheckBox)
        .aria_label("Select")
        .aria_selected(chosen)
        .absolute()
        .top_0()
        .left_0()
        .p(px(7.))
        .opacity(if visible || chosen { 1. } else { 0. })
        .on_click(on_click)
        .child(if chosen {
            round.bg(c.accent).border_color(white()).child(Icon::Check.size(px(12.)).text_color(c.on_accent))
        } else {
            round.border_color(ring).bg(fill)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_one_a_range_and_everything() {
        let all: Vec<Uuid> = (1..=6).map(Uuid::from_u128).collect();
        let shown = || all.iter().copied();
        let mut chosen = Chosen::default();
        chosen.choose(1, false, shown());
        chosen.choose(4, true, shown());
        assert_eq!(chosen.len(), 4);
        chosen.choose(2, false, shown());
        assert!(!chosen.contains(&all[2]) && chosen.len() == 3);
        // Something new came first in the meantime. The range still starts where somebody clicked.
        chosen.clear();
        chosen.choose(0, false, shown());
        let more = || std::iter::once(Uuid::from_u128(9)).chain(shown());
        chosen.choose(2, true, more());
        assert_eq!(*chosen, HashSet::from([all[0], all[1]]));
        chosen.keep([all[1]]);
        assert_eq!(chosen.take(), [all[1]]);
        chosen.choose(9, false, shown());
        assert!(chosen.is_empty());
        // With the keys, going back lets go of what was reached before.
        chosen.only(all[2]);
        chosen.reach(5, shown());
        chosen.reach(1, shown());
        assert_eq!((chosen.len(), chosen.last()), (2, Some(all[1])));
    }
}

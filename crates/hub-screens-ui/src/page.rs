//! One screen: its name, what can be done with it, and what its program shows.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{
    AccessChip, OnDesktop, ToShare, can_have_widgets, hide_shared, is_on_desktop, seen_by, seen_by_icon, share,
    show_on_desktop,
};
use hub_client::protocol::{
    homes::SCREENS,
    screens::{Screen, Twin},
    search::Named,
};
use hub_elements_ui::{Brought, Half, Live, Program, Room, Screens, ask_for_change, ask_to_remove, icon};
use hub_ui::{ActiveStyle, Button, Icon, Picked, Segmented, Tone, Toolbar, menu, screen};
use uuid::Uuid;

pub struct ScreenPage {
    pub screen: Screen,
    /// Those with this name that somebody has looked at. Each stays the way they left it.
    lives: Vec<(Uuid, Entity<Live>)>,
    /// The one that is to be seen now.
    seen: Uuid,
}

fn live(half: &Half, cx: &mut Context<ScreenPage>) -> Entity<Live> {
    let id = half.id;
    let program = Program {
        name: format!("The {}", half.for_the_ai()).into(),
        room: Room::Page,
        on: None,
        widget: None,
        is_live: true,
        touch: Rc::new(move |session, touch| Box::pin(async move { session.screen(id, &touch).await })),
        ask: Rc::new(hub_chat_ui::press),
    };
    cx.new(|cx| Live::new(program, cx))
}

impl ScreenPage {
    /// Opens the one with this id. Those that everyone has stand for the whole place, so people begin with
    /// [everything](Screen::everything) then, if somebody has that.
    pub fn new(screen: Screen, id: Uuid, cx: &mut Context<Self>) -> Self {
        let id = match &screen.everything {
            Some(everything) if id == screen.id => everything.id,
            _ => id,
        };
        let screens = Screens::all(cx);
        if can_have_widgets(cx) {
            // They are for the menu, which has no time to ask.
            Brought::all(cx);
        }
        cx.observe(&screens, |this, screens, cx| {
            this.go_to_wanted(&screens, cx);
            if let Some(screen) = screens.read(cx).get(this.screen.id)
                && *screen != this.screen
            {
                this.screen = screen.clone();
                this.lives.retain(|(id, _)| this.screen.has(*id));
                for (id, live) in &this.lives {
                    let name = format!("The {}", Half::of(&this.screen, *id, cx).for_the_ai());
                    live.update(cx, |live, cx| live.rename(name, cx));
                }
                let seen = if this.screen.has(this.seen) { this.seen } else { this.screen.id };
                this.look_at(seen, cx);
            }
        })
        .detach();
        let mut this = Self { seen: screen.id, screen, lives: vec![] };
        if !this.go_to_wanted(&screens, cx) {
            this.look_at(id, cx);
        }
        this
    }

    /// Somebody clicked something that is on this page, such as one of its lists. Gives back whether that is so.
    fn go_to_wanted(&mut self, screens: &Entity<Screens>, cx: &mut Context<Self>) -> bool {
        let Some((id, state)) = screens.update(cx, |screens, _| screens.wanted(&self.screen)) else { return false };
        self.look_at(id, cx);
        self.shown().clone().update(cx, |live, cx| live.go_to(state, cx));
        true
    }

    /// What of this page can be on the desktop, as it is now.
    fn on_desktop(&self, cx: &mut App) -> Option<OnDesktop> {
        if !can_have_widgets(cx) {
            return None;
        }
        let brought = Brought::all(cx).read(cx);
        let state = self.shown().read(cx).state();
        if let Some(widget) = brought.like(&self.screen, self.seen, state) {
            return Some(OnDesktop::Program { screen: widget.screen, id: widget.id.clone() });
        }
        let has_own = brought.list().iter().any(|widget| self.screen.has(widget.screen));
        let has_glance = Screens::all(cx).read(cx).glances().iter().any(|(screen, _)| screen.id == self.screen.id);
        (has_glance && !has_own).then_some(OnDesktop::Glance(self.screen.id))
    }

    pub fn is_broken(&self, cx: &App) -> bool {
        self.shown().read(cx).is_broken()
    }

    fn half(&self, cx: &App) -> Half {
        Half::of(&self.screen, self.seen, cx)
    }

    /// Switches to what these people see.
    fn look_at(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.seen = id;
        if self.lives.iter().all(|(known, _)| *known != id) {
            let live = live(&self.half(cx), cx);
            // Whoever has this in the place of another page looks at whether it works.
            cx.observe(&live, |_, _, cx| cx.notify()).detach();
            self.lives.push((id, live));
        }
        cx.notify();
    }

    fn shown(&self) -> &Entity<Live> {
        let seen = self.lives.iter().find(|(id, _)| *id == self.seen);
        &seen.expect("it is made when somebody looks at it").1
    }

    /// Whose one is to be seen, where several share this place.
    fn whose(&self, toolbar: Toolbar, cx: &mut Context<Self>) -> Toolbar {
        /// More than these need too much room next to each other.
        const SIDE_BY_SIDE: usize = 3;
        if self.screen.others.is_empty() {
            return toolbar;
        }
        let mut all: Vec<Twin> = self.screen.all().collect();
        let everything = self.screen.everything.as_ref();
        all.sort_by_key(|one| everything.is_none_or(|everything| everything.id != one.id));
        let now = all.iter().position(|one| one.id == self.seen).unwrap_or(0);
        let ids: Vec<Uuid> = all.iter().map(|one| one.id).collect();
        let page = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.look_at(ids[index], cx));
        };
        let name = |one: &Twin| match everything {
            Some(everything) if everything.id == one.id => everything.name.clone().into(),
            _ => seen_by(one.audience, cx),
        };
        let sign = |one: &Twin| match everything {
            Some(everything) if everything.id == one.id => icon(&self.screen.icon),
            _ => seen_by_icon(one.audience),
        };
        let names = all.iter().map(name);
        if all.len() <= SIDE_BY_SIDE {
            return toolbar.right(Segmented::of("whose", names.collect(), now, pick).folds_below(640.));
        }
        let options: Vec<_> =
            names.zip(all.iter().map(sign)).map(|(name, icon)| Picked::from(name).icon(icon)).collect();
        let button = Button::new("whose", name(&all[now])).icon(sign(&all[now]));
        toolbar.right(menu("whose-menu", button, Anchor::TopRight, options, pick))
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Toolbar {
        let style = cx.style();
        #[derive(Clone)]
        enum Act {
            Desktop(OnDesktop, bool),
            Change,
            Share,
            Send,
            Hide,
            Remove,
        }
        let remove = match self.screen.replaces {
            Some(_) => Picked::from("Restore original page").icon(Icon::Undo),
            None => Picked::from("Delete screen").icon(Icon::Delete).note("The data isn't deleted"),
        };
        let mut all = match self.screen.home {
            // Whatever else there is to do with it is up to the home it belongs to.
            Some(_) => vec![(Picked::from("Hide").icon(Icon::Named("eye-off")), Act::Hide)],
            None => vec![
                (Picked::from("Edit with AI").icon(Icon::Assistant).note("Describe what to change"), Act::Change),
                (remove.divided(), Act::Remove),
            ],
        };
        if self.screen.home.is_none() && self.screen.page {
            all.insert(1, (Picked::from("Share").icon(Icon::Named("share")), Act::Share));
            // Only the home that has written it sends it.
            if !self.screen.is_add_on {
                let send = Picked::from("Send a copy").icon(Icon::Send).note("To another home, without your data");
                all.insert(2, (send, Act::Send));
            }
        }
        if let Some(what) = self.on_desktop(cx) {
            let is_there = is_on_desktop(&what, cx);
            let show = Picked::from("Show on desktop").icon(Icon::Named("computer")).chosen(is_there);
            all.insert(0, (show, Act::Desktop(what, !is_there)));
        }
        let (options, acts): (Vec<Picked>, Vec<Act>) = all.into_iter().unzip();
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| match &acts[index] {
                Act::Desktop(what, is_shown) => {
                    show_on_desktop(what, *is_shown, cx);
                    cx.notify();
                }
                Act::Change => ask_for_change(page.half(cx), window, cx),
                Act::Share => {
                    let half = page.half(cx);
                    share(ToShare::new(SCREENS, half.id, half.name), window, cx);
                }
                Act::Send => {
                    let half = page.half(cx);
                    hub_add_ons_ui::send(half.id, &half.name, window, cx);
                }
                Act::Hide => hide_shared(vec![page.screen.id], format!("“{}”", page.screen.name), cx),
                Act::Remove => {
                    let this = cx.weak_entity();
                    let failed = move |words: SharedString, cx: &mut App| {
                        let _ = this.update(cx, |page, cx| {
                            page.shown().clone().update(cx, |live, cx| live.say(words, Tone::Critical, cx));
                        });
                    };
                    ask_to_remove(page.half(cx), failed, window, cx);
                }
            });
        };
        let more = Button::icon_only("more", Icon::More, "Screen options");
        let sign = icon(&self.screen.icon).size(px(16.)).text_color(style.colors.accent_text);
        let toolbar = Toolbar::new(self.screen.name.clone()).sign(div().pr(px(3.)).child(sign));
        let toolbar = match &self.screen.home {
            Some(home) => toolbar.detail(format!("Shared by {}", home.name)),
            None => toolbar,
        };
        let toolbar = self.whose(toolbar, cx);
        let toolbar = self.access().into_iter().fold(toolbar, Toolbar::right);
        toolbar.right(menu("screen-menu", more, Anchor::TopRight, options, pick))
    }

    /// Who can see what is on it. One that shows what several have says it of each thing instead.
    fn access(&self) -> Option<AccessChip> {
        let shows_all = self.screen.everything.as_ref().is_some_and(|everything| everything.id == self.seen);
        if self.screen.home.is_some() || shows_all {
            return None;
        }
        let audience =
            self.screen.all().find(|one| one.id == self.seen).map_or(self.screen.audience, |one| one.audience);
        let access = AccessChip::new("screen-access", Named::thing(self.seen), audience);
        // Where several share this place, the names of the choices say it already.
        Some(if self.screen.others.is_empty() { access } else { access.icon_only() })
    }
}

impl Render for ScreenPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        screen(self.toolbar(cx), self.shown().clone(), cx)
    }
}

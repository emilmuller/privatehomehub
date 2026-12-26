//! The widget that shows what matters most right now. The hub chooses that for each person and each part of the day, and the
//! assistant decides if there is one, see `hub-front`. What has a widget of its own on the desktop is left out, so nothing
//! is there twice. Whoever wants to see the rest turns the mouse wheel over it.

use std::{collections::HashMap, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, ScrollEvent, Window, div};
use hub_client::protocol::front::{HomeKind, HomePlaced, HomeThing};
use hub_day_ui::{Front, Today};
use hub_files_ui::PhotoOfTheDay;
use hub_posts_ui::WallWidget;
use hub_screens_ui::Screens;
use hub_ui::{Icon, Leaf, Picked, Turn};
use hub_views::home::why_and_who;
use jiff::Timestamp;
use uuid::Uuid;

use crate::{
    face::Face,
    kinds::{Extent, Kind},
    widgets::Widgets,
};

pub(crate) struct ForYou {
    front: Entity<Front>,
    today: Entity<Today>,
    faces: HashMap<Kind, Entity<Face>>,
    /// What there is, the most important first, with what the hub says about it.
    all: Vec<(Kind, Option<HomePlaced>)>,
    /// How far somebody went through it. Something new begins with the first again.
    leaf: Leaf,
}

impl ForYou {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let front = Front::of(cx);
        cx.observe(&front, |_, _, cx| cx.notify()).detach();
        let today = Today::of(cx);
        cx.observe(&today, |_, _, cx| cx.notify()).detach();
        Self { front, today, faces: HashMap::new(), all: Vec::new(), leaf: Leaf::default() }
    }

    /// Everything that the hub has chosen and that has something to show. The day in a sentence, which it always has, only
    /// stands in for the others.
    fn look(&mut self, cx: &mut Context<Self>) {
        let widgets = Widgets::kept(cx);
        let is_there = |kind: &Kind, cx: &App| widgets.as_ref().is_some_and(|all| all.read(cx).shows(kind));
        let things = self.front.read(cx).things();
        let mut all: Vec<(Kind, Option<HomePlaced>)> = Vec::new();
        for placed in things {
            let Some(kind) = kind_of(&placed.thing) else { continue };
            let is_new = all.iter().all(|(there, _)| *there != kind);
            if is_new && !is_there(&kind, cx) && self.has(&kind, cx) {
                all.push((kind, Some(placed)));
            }
        }
        if all.is_empty() {
            all.push((Kind::Today, None));
        }
        let first = |all: &[(Kind, Option<HomePlaced>)]| all.first().map(|(kind, _)| kind.clone());
        if first(&all) != first(&self.all) {
            self.leaf.begin();
        }
        self.faces.retain(|kind, _| all.iter().any(|(there, _)| there == kind));
        self.all = all;
    }

    fn has(&self, kind: &Kind, cx: &mut Context<Self>) -> bool {
        if *kind == Kind::House {
            return hub_house_ui::has_devices(cx);
        }
        if *kind == Kind::Wall {
            return WallWidget::has_notes(cx);
        }
        let photo = (*kind == Kind::Photo).then(|| hub_app::keep(cx, PhotoOfTheDay::new));
        let screens = Screens::all(cx);
        let today = self.today.read(cx);
        match kind {
            Kind::Events => today.everybody().read(cx).is_known(),
            Kind::Weather => today.forecast().is_some_and(|forecast| forecast.at(Timestamp::now()).is_some()),
            Kind::Attention => !today.for_all_eyes().is_empty(),
            Kind::Schedule => !today.people(cx).is_empty(),
            Kind::Photo => photo.is_some_and(|photo| photo.read(cx).words().is_some()),
            Kind::Screen(id) => screens.read(cx).glances().iter().any(|(screen, _)| screen.id == *id),
            Kind::Today => true,
            Kind::House | Kind::Wall | Kind::ForYou | Kind::Brought { .. } => false,
        }
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.leaf.turn(true, self.all.len()) {
            cx.notify();
        }
    }

    /// Why it shows what it shows, and what somebody can do about that.
    pub fn offers(this: &Entity<Self>, cx: &App) -> (Vec<Picked>, Rc<dyn Fn(usize, &mut App)>) {
        let me = this.read(cx);
        let Some((kind, placed)) = me.all.get(me.leaf.at(me.all.len())) else {
            return (Vec::new(), Rc::new(|_, _| {}));
        };
        let mut options = Vec::new();
        let mut runs: Vec<Rc<dyn Fn(&mut App)>> = Vec::new();
        if let Some(face) = me.faces.get(kind) {
            let (offered, act) = face.read(cx).offers(cx);
            for (index, option) in offered.into_iter().enumerate() {
                let act = act.clone();
                options.push(option);
                runs.push(Rc::new(move |cx| act(index, cx)));
            }
        }
        let own = options.len();
        if me.all.len() > 1 {
            let this = this.clone();
            options.push(Picked::from("Show next").icon(Icon::Refresh));
            runs.push(Rc::new(move |cx| this.update(cx, |this, cx| this.next(cx))));
        }
        if let Some(placed) = placed {
            let (front, thing) = (me.front.clone(), placed.thing.clone());
            options.push(Picked::from("Don't suggest this").icon(Icon::Named("eye-off")));
            runs.push(Rc::new(move |cx| front.update(cx, |front, cx| front.want(thing.clone(), Some(false), cx))));
        }
        if own > 0 && own < options.len() {
            options[own] = options[own].clone().divided();
        }
        if let (Some(first), Some(placed)) = (options.first_mut(), placed) {
            *first = first.clone().heading(why_and_who(placed));
        }
        (options, Rc::new(move |index, cx| runs[index](cx)))
    }
}

/// Whether somebody has this widget.
pub fn is_there(cx: &App) -> bool {
    Widgets::kept(cx).is_some_and(|all| all.read(cx).shows(&Kind::ForYou))
}

/// Whether it can be in this widget at all.
pub fn can_show(thing: &HomeThing) -> bool {
    kind_of(thing).is_some()
}

/// The widget that shows the same.
fn kind_of(thing: &HomeThing) -> Option<Kind> {
    Some(match thing.kind {
        HomeKind::Upcoming => Kind::Events,
        HomeKind::Schedule => Kind::Schedule,
        HomeKind::Weather => Kind::Weather,
        HomeKind::House => Kind::House,
        HomeKind::Photo => Kind::Photo,
        HomeKind::Notice => Kind::Attention,
        HomeKind::Wall => Kind::Wall,
        HomeKind::Screen => Kind::Screen(Uuid::parse_str(&thing.id).ok()?),
        HomeKind::Day | HomeKind::SetUp | HomeKind::Background | HomeKind::Other => return None,
    })
}

impl Render for ForYou {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.look(cx);
        let kind = self.all[self.leaf.at(self.all.len())].0.clone();
        let turn = Turn::to("for-you", kind, window, cx);
        let shown = turn.draw(|kind| {
            let make = || cx.new(|cx| Face::new(kind.clone(), Extent::Medium, cx));
            let face = self.faces.entry(kind.clone()).or_insert_with(make);
            face.clone().into_any_element()
        });
        let dots = self.leaf.dots("for-you", self.all.len(), cx);
        div()
            .group("for-you")
            .relative()
            .size_full()
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if this.leaf.wheel(event, this.all.len()) {
                    cx.notify();
                }
            }))
            .child(shown)
            .children(dots)
    }
}

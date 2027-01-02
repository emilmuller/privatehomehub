//! What stands on a widget, drawn by the part of the app that it is about. It is the same wherever the widget is: on the
//! desktop, on Home and where somebody chooses one.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Entity, Pixels, Size, Task, Window, div, px};
use hub_app::{go_to_screen, keep};
use hub_client::protocol::notices::{Notice, Weight};
use hub_day_ui::{Columns, Today, danger_alone, in_words, notice_alone, notice_row};
use hub_files_ui::PhotoOfTheDay;
use hub_house_ui::DeviceWidget;
use hub_posts_ui::WallWidget;
use hub_screens_ui::{Brought, ProgramWidget, Screens};
use hub_ui::{
    ActiveStyle, HomeTile, Icon, Picked, StyledText, TILE_RADIUS, TILE_ROW, high, tile_figure, tile_icon, tile_more,
    tile_name,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{all_that_needs_attention, for_you::ForYou, kinds::Kind};

type Opens = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Face {
    kind: Kind,
    room: Size<Pixels>,
    today: Entity<Today>,
    photo: Entity<PhotoOfTheDay>,
    screens: Entity<Screens>,
    wall: Option<Entity<WallWidget>>,
    device: Option<Entity<DeviceWidget>>,
    /// What a program brings, once the hub has said which ones do.
    brought: Option<Entity<ProgramWidget>>,
    /// What the hub chooses, for the widget that shows that.
    for_you: Option<Entity<ForYou>>,
    /// What needs attention, so that a row closes when it is settled.
    rows: Columns,
    moves: Option<Task<()>>,
    /// What shows everything that needs attention, where that is not a page of its own. There, a warning about danger has
    /// a place of its own too.
    opens: Option<Opens>,
}

impl Face {
    pub fn new(kind: Kind, room: Size<Pixels>, cx: &mut Context<Self>) -> Self {
        let today = Today::of(cx);
        cx.observe(&today, |_, _, cx| cx.notify()).detach();
        let photo = keep(cx, PhotoOfTheDay::new);
        cx.observe(&photo, |_, _, cx| cx.notify()).detach();
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        hub_house_ui::follow_house(cx);
        if kind == Kind::Electricity {
            hub_house_ui::follow_price(cx);
        }
        let wall = (kind == Kind::Wall).then(|| cx.new(WallWidget::new));
        let device = match kind {
            Kind::Device(device) => Some(cx.new(|cx| DeviceWidget::new(device, cx))),
            _ => None,
        };
        let for_you = (kind == Kind::ForYou).then(|| cx.new(ForYou::new));
        if let Kind::Brought { .. } = kind {
            let brought = Brought::all(cx);
            cx.observe(&brought, |_, _, cx| cx.notify()).detach();
        }
        Self {
            kind,
            room,
            today,
            photo,
            screens,
            wall,
            device,
            brought: None,
            for_you,
            rows: Columns::default(),
            moves: None,
            opens: None,
        }
    }

    /// For Home, which shows everything that needs attention over its page, and danger above everything else.
    pub fn on_home(mut self, opens: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.opens = Some(Rc::new(opens));
        self
    }

    /// What there is to do with what it shows, for the menu of its widget.
    pub fn offers(&self, cx: &App) -> (Vec<Picked>, Rc<dyn Fn(usize, &mut App)>) {
        if let Some(for_you) = &self.for_you {
            return ForYou::offers(for_you, cx);
        }
        if let Some(wall) = &self.wall {
            return WallWidget::offers(wall);
        }
        if let Some(device) = &self.device {
            return DeviceWidget::offers(device, cx);
        }
        if self.kind != Kind::Photo {
            return (Vec::new(), Rc::new(|_, _| {}));
        }
        let (options, act) = PhotoOfTheDay::offers(&self.photo, cx);
        (options, Rc::new(act))
    }

    /// It is as large as this from now on.
    pub fn fit(&mut self, room: Size<Pixels>, cx: &mut Context<Self>) {
        if self.room != room {
            self.room = room;
            cx.notify();
        }
    }

    /// None for as long as there is nothing to show, or if there never is.
    fn draw(&mut self, room: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Kind::Brought { screen, id } = self.kind.clone() {
            return self.brought(screen, &id, room, cx);
        }
        let today = self.today.read(cx);
        match self.kind {
            Kind::Events => Some(hub_calendar_ui::events_widget(today.everybody(), room, cx)),
            Kind::Weather => hub_weather_ui::widget(today.forecast()?, room, cx),
            Kind::Attention => Some(self.attention(room, cx)),
            Kind::Wall => WallWidget::draw(self.wall.as_ref()?, room, cx),
            Kind::ForYou => self.for_you.clone().map(IntoElement::into_any_element),
            Kind::Today => self.day(cx),
            Kind::Schedule => hub_day_ui::schedule(today, room, cx),
            Kind::House => hub_house_ui::widget(room, cx),
            Kind::Electricity => hub_house_ui::price_widget(room, cx),
            Kind::Device(_) => DeviceWidget::draw(self.device.as_ref()?, room, cx),
            Kind::Photo => PhotoOfTheDay::framed(&self.photo, room, window, cx),
            Kind::Screen(id) => self.screen(id, room, cx),
            Kind::Brought { .. } => None,
        }
    }

    fn brought(&mut self, screen: Uuid, id: &str, room: Size<Pixels>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let about = Brought::all(cx).read(cx).get(screen, id).cloned();
        match (&self.brought, about) {
            (Some(there), Some(about)) => there.update(cx, |there, cx| there.set(&about, room, cx)),
            (None, Some(about)) => self.brought = Some(cx.new(|cx| ProgramWidget::new(about, room, cx))),
            // What was there stays until it is known whether it is gone.
            (_, None) => {}
        }
        self.brought.clone().map(IntoElement::into_any_element)
    }

    /// The day in a sentence, as large as fits.
    fn day(&self, cx: &App) -> Option<AnyElement> {
        let style = cx.style();
        let today = self.today.read(cx);
        let brief = Some(today.brief()).filter(|brief| !brief.pieces.is_empty())?;
        let day = hub_calendar_ui::day(today.date(), ZonedDateTime::now().date());
        let go = |_: &ClickEvent, _: &mut Window, cx: &mut App| hub_app::go_to(hub_calendar_ui::CALENDAR.id, cx);
        let letters = if brief.text().chars().count() < 110 { style.metrics.reading } else { style.metrics.body };
        let words = div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .font_family(style.reading_font.clone())
            .letters(letters)
            .child(in_words(brief, style.colors.text));
        Some(HomeTile::new("today", brief.text(), go).child(tile_name(day, None, cx)).child(words).into_any_element())
    }

    /// Everything that somebody can do something about, one below the other. Of what is private it only says that there
    /// is something.
    fn attention(&mut self, room: Size<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        /// With this much room, its name takes none away.
        const HIGH: Pixels = px(240.);
        let today = &self.today;
        let mut all = today.read(cx).for_all_eyes();
        if self.opens.is_some() {
            all.retain(|notice| notice.weight < Weight::Danger);
        } else if let Some(notice) = all.iter().find(|notice| notice.weight == Weight::Danger) {
            return danger_alone(today, notice, TILE_RADIUS, cx);
        }
        let private = today.read(cx).private();
        let words = match private {
            0 => None,
            1 => Some("1 private item".to_owned()),
            count => Some(format!("{count} private items")),
        };
        let opens = self.opens.clone();
        let open = move |_: &ClickEvent, window: &mut Window, cx: &mut App| match &opens {
            Some(opens) => opens(window, cx),
            None => all_that_needs_attention(cx),
        };
        let tile = HomeTile::new("attention", "Needs attention", open);
        let name = |more| tile_name("Needs attention", more, cx);
        if all.is_empty() {
            let has_day = today.read(cx).has_day();
            let words = words.unwrap_or_else(|| "Nothing right now".to_owned());
            let icon = tile_icon(if private > 0 { Icon::Lock } else { Icon::Check }, px(28.), cx);
            let figure = has_day.then(|| tile_figure(icon, "", words, cx));
            return tile.child(name(None)).children(figure).into_any_element();
        }
        // Without a name there is room for one more. The rows say what they are about themselves.
        let without_name = ((room.height - HomeTile::around().height + px(1.)) / high(TILE_ROW)).floor() as usize;
        let has_name = room.height > HIGH || all.len() > without_name || private > 0 || all.len() == 1;
        let most = if has_name { HomeTile::rows(room) } else { without_name };
        let shown: Vec<Notice> = all.iter().take(most).cloned().collect();
        let more = tile_more(all.len() - shown.len())
            .or_else(|| words.map(|words| div().flex_none().child(words).into_any_element()));
        let tile = tile.children(has_name.then(|| name(more)));
        if self.rows.take(&shown, 1) {
            self.moves = Some(Columns::go_on(|this: &mut Self| &mut this.rows, cx));
        }
        if let [only] = &*shown {
            return tile.child(notice_alone(today, only, cx)).into_any_element();
        }
        let wide = room.width - HomeTile::around().width;
        let rows = self.rows.draw(HomeTile::between(shown.len(), room), |notice| notice_row(today, notice, wide, cx));
        tile.children(rows).into_any_element()
    }

    /// What there is to do on a screen that the assistant made, or else what that says in a few words.
    fn screen(&self, id: Uuid, room: Size<Pixels>, cx: &App) -> Option<AnyElement> {
        let screens = self.screens.read(cx);
        let screen = screens.get(id)?;
        let everybody = self.today.read(cx).everybody();
        if let Some(tasks) = hub_calendar_ui::to_do(everybody, id, &screen.name, room, cx) {
            return Some(tasks);
        }
        let known = screens.glances().into_iter().find(|(screen, _)| screen.id == id).map(|(_, known)| known);
        let icon = tile_icon(hub_screens_ui::icon(&screen.icon), px(32.), cx);
        let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| go_to_screen(id, cx);
        let (big, small) = known.map(|known| (known.big.clone(), known.small.clone())).unwrap_or_default();
        let tile = HomeTile::new(("screen", id.as_u64_pair().1), format!("{}. {big}. {small}", screen.name), open);
        let figure = tile_figure(icon, big, small, cx);
        Some(tile.child(tile_name(screen.name.clone(), None, cx)).child(figure).into_any_element())
    }

    /// What it is for, while it has nothing to show.
    fn empty(&self, cx: &mut App) -> AnyElement {
        let icon = self.kind.icon(cx);
        let name = self.kind.name(cx).unwrap_or_default();
        let icon = tile_icon(icon, px(28.), cx).into_any_element();
        let open = |_: &ClickEvent, _: &mut Window, _: &mut App| {};
        let tile = HomeTile::new("empty", name.clone(), open).child(tile_name(name, None, cx));
        tile.child(div().flex().flex_1().items_center().justify_center().opacity(0.5).child(icon)).into_any_element()
    }
}

impl Render for Face {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let room = self.room;
        let drawn = self.draw(room, window, cx).unwrap_or_else(|| self.empty(cx));
        // The window may still be on its way to this size.
        div().w(room.width).h(room.height).text_body(&cx.style()).child(drawn)
    }
}

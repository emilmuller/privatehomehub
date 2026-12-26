//! A week with made-up events, and a list of messages beside it.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, Hsla, ListAlignment, ListState, Window, div, hsla, list, px};
use hub_ui::{
    ActiveStyle, AfterClick, AssistantIcon, Avatar, Button, Card, Edge, Field, Icon, Scrolls, StyledText, Toolbar,
    glass, screen, side, side_heading, side_item, side_item_with, two_lines, with_bar, with_list,
};

const DAYS: [&str; 7] = ["Mon 21", "Tue 22", "Wed 23", "Thu 24", "Fri 25", "Sat 26", "Sun 27"];
const HOUR: f32 = 56.;
const PLANS: [(&str, f32); 8] = [
    ("Swimming 🏊", 0.02),
    ("Doctor", 0.95),
    ("Piano lesson 🎹", 0.75),
    ("Dinner with Grandma 🍲", 0.6),
    ("Football practice", 0.33),
    ("Parents’ evening", 0.55),
    ("Bake cookies 🍪", 0.1),
    ("Call the plumber", 0.45),
];
const PEOPLE: [&str; 4] = ["Alice", "Bob", "Emma", "Rose"];
const WORDS: [&str; 5] = [
    "Can you bring milk on your way home? 🥛",
    "The doctor’s appointment moved to 15:30.",
    "Look at the photos from the lake, they are lovely!",
    "I’ll be ten minutes late, please start without me.",
    "Who has the key for the bike shed?",
];

pub struct Page {
    search: Entity<InputState>,
    messages: ListState,
}

impl Page {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        Self { search, messages: ListState::new(2000, ListAlignment::Top, px(400.)) }
    }

    fn places(&self, window: &mut Window, cx: &mut Context<Self>) -> hub_ui::Side {
        let place = |at: usize, icon, name: &'static str, count: Option<&'static str>, cx: &mut Context<Self>| {
            side_item(("place", at), icon, name, count.map(Into::into), at == 1, cx)
        };
        let people = PEOPLE.iter().enumerate().map(|(at, name)| {
            side_item_with(("person", at), Avatar::new(*name).size(px(20.)), *name, None, false, cx).into_any_element()
        });
        let people: Vec<_> = people.collect();
        let list = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .child(div().h(px(40.)).flex().items_center().px(px(10.)).text_strong(&cx.style()).child("Example Home"))
            .child(place(0, Icon::Home, "Home", None, cx))
            .child(place(1, Icon::Calendar, "Calendar", None, cx))
            .child(place(2, Icon::Comment, "Messages", Some("3"), cx))
            .child(place(3, Icon::Photos, "Photos", None, cx))
            .child(place(4, Icon::Folder, "Files", None, cx))
            .child(place(5, Icon::Book, "Wiki", None, cx))
            .child(side_heading("People", cx))
            .children(people);
        let _ = window;
        side("places", Edge::Left, 220., list, cx)
    }

    fn week(&self, shown: usize, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let hours = div().relative().flex_none().w(px(48.)).children((1..24).map(|hour| {
            let words = div().text_caption(&style).child(format!("{hour:02}:00"));
            div().absolute().right(px(8.)).top(px(hour as f32 * HOUR - 8.)).child(words)
        }));
        let days = (0..shown).map(|day| {
            let lines = (1..24).map(|hour| {
                div().absolute().left_0().right_0().top(px(hour as f32 * HOUR)).h(px(1.)).bg(style.colors.divider)
            });
            // Nine things a day, some of them beside each other.
            let plans = (0..18).map(|at| {
                let (name, hue) = PLANS[(at * 5 + day * 3) % PLANS.len()];
                let from = 6. + (at / 2) as f32 * 1.75 + (day % 3) as f32 * 0.25;
                let color = hsla(hue, 0.6, 0.5, 1.);
                self.plan(name, from, 1.4, at % 2 == 1, color, cx)
            });
            let ground = div().relative().flex_1().min_w_0().border_l_1().border_color(style.colors.divider);
            ground.children(lines).children(plans.collect::<Vec<_>>())
        });
        div().flex().w_full().h(px(24. * HOUR)).child(hours).children(days.collect::<Vec<_>>())
    }

    fn plan(&self, name: &'static str, from: f32, long: f32, is_right: bool, color: Hsla, cx: &Context<Self>) -> Div {
        let style = cx.style();
        let hour = from.floor() as u32;
        let minute = ((from - from.floor()) * 60.) as u32;
        div()
            .absolute()
            .top(px(from * HOUR + 1.))
            .h(px(long * HOUR - 2.))
            .w(gpui_kit::relative(0.48))
            .map(|this| if is_right { this.right(px(3.)) } else { this.left(px(3.)) })
            .overflow_hidden()
            .rounded(px(6.))
            .border_l_4()
            .border_color(color)
            .bg(color.opacity(0.16))
            .px(px(6.))
            .py(px(3.))
            .child(div().text_fine(&style).truncate().child(name))
            .child(
                div().text_fine(&style).text_color(style.colors.text_secondary).child(format!("{hour:02}:{minute:02}")),
            )
    }

    fn said(&self, cx: &mut Context<Self>) -> Div {
        let rows = list(self.messages.clone(), |at, _, cx| {
            let name = PEOPLE[at % PEOPLE.len()];
            let face = Avatar::new(name).size(px(36.));
            let row = two_lines(face, name, WORDS[at % WORDS.len()], at % 7 == 0, cx);
            div().px(px(14.)).py(px(8.)).child(row).into_any_element()
        });
        div().size_full().child(with_bar(rows.size_full(), &self.messages).size_full())
    }
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        // A phone has room for three days, and none for what is beside them.
        let is_narrow = window.viewport_size().width < px(700.);
        let shown = if is_narrow { 3 } else { DAYS.len() };
        let toolbar = Toolbar::new("December")
            .goes_on("2026")
            .left(Button::icon_only("before", Icon::ChevronLeft, "Previous week").in_toolbar())
            .left(Button::icon_only("after", Icon::ChevronRight, "Next week").in_toolbar())
            .when(!is_narrow, |this| {
                this.search(Field::new(&self.search, "Search").icon(Icon::Search).in_toolbar(), px(220.))
            })
            .right(Button::new("new", "New event").icon(Icon::Add).primary().in_toolbar());
        let names =
            DAYS[..shown].iter().map(|day| div().flex_1().flex().justify_center().text_label(&style).child(*day));
        let names = div().flex().flex_none().h(px(32.)).pl(px(48.)).items_center().children(names);
        let week = div().id("week").flex_1().min_h_0().w_full().child(self.week(shown, cx)).scrolls();
        let ask = div()
            .absolute()
            .bottom(px(20.))
            .left(px(if is_narrow { 16. } else { 120. }))
            .w(px(if is_narrow { 340. } else { 360. }))
            .h(px(56.))
            .rounded(px(28.))
            .child(glass(px(28.)))
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .child(AssistantIcon::new("assistant", px(36.)).working(true))
                    .child(div().text_body(&style).child("Ask me anything about this week")),
            );
        let days = div().relative().flex_1().min_w_0().h_full().flex().flex_col().child(names).child(week).child(ask);
        let beside = div().flex_none().w(px(300.)).h_full().flex().flex_col().gap(px(12.)).p(px(12.)).child(
            Card::new()
                .child(div().text_strong(&style).child("Today"))
                .child(div().text_note(&style).child("3 events, and Emma’s birthday 🎂 is in 4 days.")),
        );
        let beside = beside.child(div().flex_1().min_h_0().child(self.said(cx)));
        let body = div().size_full().flex().child(days).children((!is_narrow).then_some(beside));
        with_list(self.places(window, cx), screen(toolbar, body, cx), AfterClick::Stays, window, cx)
    }
}

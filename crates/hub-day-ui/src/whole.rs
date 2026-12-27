//! Everything that needs somebody. Home shows it over the page, and it has a window of its own.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, EventEmitter, Pixels, SharedString, Task, Window, div, px};
use hub_app::{
    AccessChip, Account, AskHub, Fact, Loaded, ModelPicker, Section, Seen, can_undo, failure, keep_in, online,
};
use hub_chat_ui::levels::Levels;
use hub_client::protocol::{
    Audience,
    ai::AiUse,
    notices::{NOTICES, NoticeKind, WantNotices},
};
use hub_ui::{
    ActiveStyle, Button, Icon, Kind, Picked, Scrolls, StyledText, Toolbar, head, menu, page_width, screen, smooth,
};
use hub_views::models::picker::Place;

use crate::{
    Today,
    matters::{Columns, row},
};

/// So much room for each column of notices, or more.
const COLUMN: Pixels = px(390.);
const TITLE: &str = "Needs attention";

pub struct Whole {
    today: Entity<Today>,
    /// The sorts of things that somebody has had an opinion about.
    kinds: Loaded<Vec<NoticeKind>>,
    columns: Columns,
    /// While something in the columns opens or closes.
    moves: Option<Task<()>>,
    width: Pixels,
    /// Whether it says what the private ones are. Nobody else at home sees those in their app, but somebody can look at
    /// this screen.
    is_open: bool,
    /// Whether something around it says what it is.
    is_inside: bool,
    levels: Entity<Levels>,
    /// While the assistant looks for something to suggest, because somebody has asked for that here.
    is_checking: bool,
    /// What came of it, when there is nothing new above.
    checked: Option<SharedString>,
    /// Which model looks for them.
    model: Entity<ModelPicker>,
}

/// Somebody has seen enough.
pub struct Closed;

impl EventEmitter<Closed> for Whole {}

impl Whole {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let today = Today::of(cx);
        cx.observe(&today, |_, _, cx| cx.notify()).detach();
        const KINDS: &[&str] = &[NOTICES, "notice_kinds"];
        Loaded::follow(cx, KINDS, |this: &mut Self| &mut this.kinds, async |session| session.notice_kinds().await);
        let levels = Levels::of(cx);
        cx.observe(&levels, |_, _, cx| cx.notify()).detach();
        Self {
            today,
            kinds: Loaded::Loading,
            columns: Columns::default(),
            moves: None,
            width: px(0.),
            is_open: false,
            is_inside: false,
            levels,
            is_checking: false,
            checked: None,
            model: cx.new(|cx| ModelPicker::new(Place::Mine(AiUse::Suggestions), cx).first_in_line()),
        }
    }

    /// How much room there is from left to right.
    pub fn set_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        if self.width != width {
            self.width = width;
            cx.notify();
        }
    }

    /// Says what the private ones are, or no longer.
    pub fn show_private(&mut self, is_open: bool, cx: &mut Context<Self>) {
        self.is_open = is_open;
        cx.notify();
    }

    /// Covers the private ones again. While they are covered, the words below the others show them.
    fn cover(&self, cx: &mut Context<Self>) -> Option<Button> {
        let is_seen = self.is_open && self.today.read(cx).private() > 0;
        is_seen.then(|| {
            Button::icon_only("private", Icon::Named("eye-off"), "Hide private items")
                .on_click(cx.listener(|this, _, _, cx| this.show_private(false, cx)))
        })
    }

    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let tools = div().flex().flex_none().items_center().children(self.cover(cx)).child(
            Button::icon_only("close", Icon::Close, "Close").on_click(cx.listener(|_, _, _, cx| cx.emit(Closed))),
        );
        ATTENTION.signed(head(TITLE, String::new(), tools, cx))
    }

    /// Says how many private ones there are while they are covered.
    fn covered(&self, private: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = match private {
            _ if self.is_open => return None,
            0 => return None,
            1 => "Show 1 private item".to_owned(),
            count => format!("Show {count} private items"),
        };
        let show = cx.listener(|this, _, _, cx| this.show_private(true, cx));
        let button = Button::new("covered", words).kind(Kind::Subtle).small().icon(Icon::Named("eye")).on_click(show);
        Some(button.into_any_element())
    }

    /// Has the assistant look for something to suggest now, whatever it does by itself.
    fn check(&mut self, cx: &mut Context<Self>) {
        (self.is_checking, self.checked) = (true, None);
        let ai = Account::session(cx).ai();
        cx.ask(async move { ai.look_around().await }, |this, answer, cx| {
            this.is_checking = false;
            this.checked = match answer {
                // It is above as soon as the assistant knows more about it.
                Ok(looked) if looked.found => None,
                Ok(_) => Some("No new suggestions".into()),
                Err(error) => Some(failure(&error, cx)),
            };
            cx.notify();
        })
        .detach();
        cx.notify();
    }

    fn check_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_checking = self.is_checking || self.levels.read(cx).ideas.ready().is_some_and(|ideas| ideas.is_looking);
        let button = Button::new("check", "Check for suggestions").kind(Kind::Subtle).small().icon(Icon::Idea);
        let button = button.busy(is_checking).disabled(is_checking);
        let style = cx.style();
        let said = self.checked.clone().map(|said| div().text_caption(&style).child(said));
        let button = button.on_click(cx.listener(|this, _, _, cx| this.check(cx)));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(button)
            .child(self.model.clone())
            .children(said)
            .into_any_element()
    }

    /// Lets somebody hear again of what they once did not want to hear of.
    fn quiet(&self, cx: &App) -> Option<AnyElement> {
        let quiet: Vec<NoticeKind> = self.kinds.ready()?.iter().filter(|kind| !kind.wanted).cloned().collect();
        let count = quiet.len();
        let words = match count {
            0 => return None,
            1 => "1 type of notification is off".to_owned(),
            count => format!("{count} types of notifications are off"),
        };
        let choices = quiet.iter().map(|kind| Picked::from(format!("Turn on again: {}", kind.example))).collect();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let want = |wanted| WantNotices { kind: quiet[index].kind.clone(), wanted, because: None };
            let (yes, no) = (want(true), want(false));
            let session = Account::session(cx);
            let call = online(cx, async move { session.want_notices(&yes).await });
            cx.spawn(async move |cx| {
                if call.await.is_ok() {
                    cx.update(|cx| can_undo(move |session| async move { session.want_notices(&no).await }, cx));
                }
            })
            .detach();
        };
        let button = Button::new("quiet-button", words).kind(Kind::Subtle).small().opens_menu();
        let color = cx.style().colors.text_secondary;
        let menu = menu("quiet", button, Anchor::TopLeft, choices, pick);
        Some(div().flex().text_color(color).child(menu).into_any_element())
    }
}

impl Render for Whole {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let today = self.today.read(cx);
        let notices = if self.is_open { today.notices() } else { today.for_all_eyes() };
        let private = today.private();
        let count = ((self.width / COLUMN) as usize).clamp(1, 3);
        if self.columns.take(&notices, count) {
            self.moves = Some(Columns::go_on(|this: &mut Self| &mut this.columns, cx));
        }
        let covered = self.covered(private, cx);
        let list = self.columns.draw(px(8.), |notice| row(&self.today, notice, cx));
        let is_empty = list.is_none() && covered.is_none();
        let style = cx.style();
        let nothing = is_empty.then(|| {
            div().px(px(2.)).text_body(&style).text_color(style.colors.text_secondary).child("Nothing needs attention")
        });
        let check = self.check_button(cx);
        div()
            .flex()
            .flex_col()
            .w(self.width)
            .children((!self.is_inside).then(|| self.head(cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when(!self.is_inside, |this| this.pt(px(10.)))
                    .children(list)
                    .children(covered.map(|covered| div().flex().ml(-Button::SMALL_EDGE).child(covered)))
                    .children(nothing),
            )
            .child(div().flex().flex_col().pt(px(8.)).ml(-Button::SMALL_EDGE).child(check))
            .child(smooth("quiet").children(self.quiet(cx).map(|quiet| div().ml(-Button::SMALL_EDGE).child(quiet))))
    }
}

/// The same as a page.
pub const ATTENTION: Section = Section::new("attention", TITLE, Icon::Named("bell"), |window, cx| {
    keep_in(window, cx, |_, cx| {
        let whole = cx.new(|cx| Whole { is_inside: true, ..Whole::new(cx) });
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        AttentionPage(whole)
    })
    .into()
})
.seen(Seen::Sign(who_sees))
.about("Everything that needs someone")
.unlisted()
.size(460., 620.);

/// What is in the list can be about things that everyone at home sees, but the list itself is for one person.
fn who_sees(cx: &App) -> AccessChip {
    let facts = [
        Fact::new(Icon::Home, "Everyone at home has a list of their own."),
        Fact::new(
            Icon::Named("eye-off"),
            "Private items stay hidden until you show them, in case someone reads along.",
        ),
        Fact::in_the_database(),
    ];
    AccessChip::for_all_of("attention-seen", Audience::Private, facts, cx)
}

struct AttentionPage(Entity<Whole>);

impl Render for AttentionPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const EDGE: Pixels = px(16.);
        let width = page_width(window, cx) - EDGE * 2.;
        let cover = self.0.update(cx, |whole, cx| {
            whole.set_width(width, cx);
            whole.cover(cx)
        });
        let content = div().id("attention").size_full().scrolls().px(EDGE).pt(px(6.)).pb(px(20.)).child(self.0.clone());
        let toolbar = Toolbar::new(TITLE);
        let toolbar = if let Some(cover) = cover { toolbar.right(cover) } else { toolbar };
        screen(toolbar, content, cx)
    }
}

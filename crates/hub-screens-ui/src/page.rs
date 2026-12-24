//! One screen: its name, what can be done with it, and what its program shows.

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, Window, div, px};
use hub_app::{Account, failure, online};
use hub_client::protocol::screens::Screen;
use hub_elements_ui::{Live, Program, Room, icon, make_sure};
use hub_ui::{
    ActiveStyle, Asked, Button, Icon, Picked, Segmented, Tone, Toolbar, close_dialog, dialog_buttons, menu,
    open_dialog, screen,
};

use uuid::Uuid;

use crate::Screens;

pub struct ScreenPage {
    pub screen: Screen,
    live: Entity<Live>,
    /// What only this person sees, once they looked at it.
    mine: Option<(Uuid, Entity<Live>)>,
    /// Whether that is what is to be seen now.
    is_mine: bool,
}

/// One of the two programs that a place can have.
#[derive(Clone)]
struct Half {
    id: Uuid,
    name: String,
    private: bool,
    /// Whether there is another one with the same name.
    has_other: bool,
}

impl Half {
    fn of(screen: &Screen, mine: bool) -> Self {
        let (id, private) = match screen.mine {
            Some(id) if mine => (id, true),
            _ => (screen.id, screen.private),
        };
        Self { id, name: screen.name.clone(), private, has_other: screen.mine.is_some() }
    }

    /// What the AI calls it, also inside of a sentence.
    fn for_the_ai(&self) -> String {
        match (self.has_other, self.private) {
            (true, true) => format!("screen “{}” that only I see", self.name),
            (true, false) => format!("screen “{}” that everybody at home sees", self.name),
            (false, _) => format!("screen “{}”", self.name),
        }
    }
}

fn live(half: &Half, cx: &mut Context<ScreenPage>) -> Entity<Live> {
    let id = half.id;
    let program = Program {
        name: format!("The {}", half.for_the_ai()).into(),
        room: Room::Page,
        is_live: true,
        touch: Rc::new(move |session, touch| Box::pin(async move { session.screen(id, &touch).await })),
        ask: Rc::new(hub_chat_ui::ask),
    };
    cx.new(|cx| Live::new(program, cx))
}

impl ScreenPage {
    pub fn new(screen: Screen, cx: &mut Context<Self>) -> Self {
        let screens = Screens::all(cx);
        cx.observe(&screens, |this, screens, cx| {
            let screens = screens.read(cx);
            if let Some(screen) = screens.list().iter().find(|screen| screen.id == this.screen.id)
                && *screen != this.screen
            {
                this.screen = screen.clone();
                this.is_mine &= this.screen.mine.is_some();
                let names = [false, true].map(|mine| format!("The {}", this.half(mine).for_the_ai()));
                let [first, second] = names;
                this.live.update(cx, |live, cx| live.rename(first, cx));
                match &this.mine {
                    Some((id, mine)) if this.screen.mine == Some(*id) => {
                        mine.update(cx, |live, cx| live.rename(second, cx));
                    }
                    _ => this.mine = None,
                }
                if this.is_mine {
                    this.look_at(true, cx);
                }
                cx.notify();
            }
        })
        .detach();
        let half = Half::of(&screen, false);
        Self { screen, live: live(&half, cx), mine: None, is_mine: false }
    }

    fn half(&self, mine: bool) -> Half {
        Half::of(&self.screen, mine)
    }

    /// Switches between what everybody sees and what only this person does. Each stays the way they left it.
    fn look_at(&mut self, mine: bool, cx: &mut Context<Self>) {
        let half = self.half(mine);
        if half.private && mine && self.mine.is_none() {
            self.mine = Some((half.id, live(&half, cx)));
        }
        self.is_mine = mine;
        cx.notify();
    }

    fn shown(&self) -> &Entity<Live> {
        match &self.mine {
            Some((_, mine)) if self.is_mine => mine,
            _ => &self.live,
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Toolbar {
        let style = cx.style();
        let options = vec![
            Picked::from("Change it with the AI").icon(Icon::Sparkle).note("Say what should be different"),
            Picked::from("Remove this screen").icon(Icon::Delete).note("What it shows stays").divided(),
        ];
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| match index {
                0 => ask_for_change(page.half(page.is_mine), window, cx),
                _ => ask_to_remove(page.half(page.is_mine), window, cx),
            });
        };
        let more = Button::icon_only("more", Icon::More, "What can be done with this screen");
        let sign = icon(&self.screen.icon).size(px(16.)).text_color(style.colors.accent_text);
        let mut toolbar = Toolbar::new(self.screen.name.clone()).sign(div().pr(px(3.)).child(sign));
        if self.screen.private {
            toolbar = toolbar.detail("Only you");
        }
        if self.screen.mine.is_some() {
            let look = cx.listener(|this, mine: &bool, _, cx| this.look_at(*mine, cx));
            let whose =
                Segmented::new("whose", &["Everybody", "Only you"], self.is_mine.into(), move |index, window, cx| {
                    look(&(index == 1), window, cx)
                });
            toolbar = toolbar.right(div().pr(px(4.)).child(whose));
        }
        toolbar.right(menu("screen-menu", more, Anchor::TopRight, options, pick))
    }
}

impl Render for ScreenPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        screen(self.toolbar(cx), self.shown().clone(), cx)
    }
}

fn ask_to_remove(half: Half, window: &mut Window, cx: &mut Context<ScreenPage>) {
    let id = half.id;
    let who = if half.private { "your app" } else { "everybody's app" };
    let question = format!("It goes away from {who}. What it shows stays, and the AI can bring the screen back.");
    let page = cx.weak_entity();
    let then = move |_: &mut Window, cx: &mut App| {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.remove_screen(id).await });
        let page = page.clone();
        cx.spawn(async move |cx| {
            if let Err(error) = answer.await {
                let _ = page.update(cx, |page, cx| {
                    let words = failure(&error, cx);
                    page.shown().clone().update(cx, |live, cx| live.say(words, Tone::Critical, cx));
                });
            }
        })
        .detach();
    };
    make_sure(format!("Remove {}?", half.name), question, "Remove", then, window, cx);
}

/// Where people say what should be different. The AI does it in a conversation.
struct Wish {
    half: Half,
    text: Entity<InputState>,
}

impl Wish {
    fn send(&self, window: &mut Window, cx: &mut Context<Self>) {
        let wish = self.text.read(cx).value().trim().to_owned();
        if wish.is_empty() {
            return;
        }
        close_dialog(window, cx);
        hub_chat_ui::ask(format!("Change the {}: {wish}", self.half.for_the_ai()), cx);
    }
}

impl Render for Wish {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let send = cx.listener(|this, _, window, cx| this.send(window, cx));
        div().flex().flex_col().gap(px(16.)).child(hub_ui::Field::new(&self.text, "What should be different?")).child(
            dialog_buttons(
                Button::new("ask", "Ask the AI").icon(Icon::Sparkle).primary().on_click(send),
                Button::new("no", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ),
        )
    }
}

fn ask_for_change(half: Half, window: &mut Window, cx: &mut Context<ScreenPage>) {
    use gpui_kit::Focusable;

    let title = format!("Change {}", half.name);
    let make = move |window: &mut Window, cx: &mut Context<Wish>| {
        let hint = "Such as: sort it by shop, or add a column for who buys it";
        let text = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&text, window, |this: &mut Wish, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send(window, cx);
            }
        })
        .detach();
        Wish { half: half.clone(), text }
    };
    let make = move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| make(window, cx));
        let focus = view.read(cx).text.focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_dialog(title, px(460.), make, window, cx);
}

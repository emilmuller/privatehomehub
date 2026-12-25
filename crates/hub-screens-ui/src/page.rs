//! One screen: its name, what can be done with it, and what its program shows.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{OtherHomes, ToShare, hide_shared, seen_by, share};
use hub_client::protocol::{Audience, homes::SCREENS, screens::Screen};
use hub_elements_ui::{Half, Live, Program, Room, Screens, ask_for_change, ask_to_remove, icon};
use hub_ui::{ActiveStyle, Button, Icon, Picked, Segmented, Tone, Toolbar, menu, screen};
use uuid::Uuid;

pub struct ScreenPage {
    pub screen: Screen,
    live: Entity<Live>,
    /// What only this person sees, once they looked at it.
    mine: Option<(Uuid, Entity<Live>)>,
    /// Whether that is what is to be seen now.
    is_mine: bool,
}

fn live(half: &Half, cx: &mut Context<ScreenPage>) -> Entity<Live> {
    let id = half.id;
    let program = Program {
        name: format!("The {}", half.for_the_ai()).into(),
        room: Room::Page,
        on: None,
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
        let live = live(&Half::of(&screen, false), cx);
        // Whoever has this in the place of another page looks at whether it works.
        cx.observe(&live, |_, _, cx| cx.notify()).detach();
        Self { screen, live, mine: None, is_mine: false }
    }

    pub fn is_broken(&self, cx: &App) -> bool {
        self.live.read(cx).is_broken()
    }

    fn half(&self, mine: bool) -> Half {
        Half::of(&self.screen, mine)
    }

    /// Switches between what everybody sees and what only this person does. Each stays the way they left it.
    fn look_at(&mut self, mine: bool, cx: &mut Context<Self>) {
        let half = self.half(mine);
        if half.audience == Audience::Private && mine && self.mine.is_none() {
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
        #[derive(Clone, Copy)]
        enum Act {
            Change,
            Share,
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
            all.insert(1, (Picked::from("Share with other homes").icon(Icon::Named("homes")), Act::Share));
        }
        let (options, acts): (Vec<Picked>, Vec<Act>) = all.into_iter().unzip();
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| match acts[index] {
                Act::Change => ask_for_change(page.half(page.is_mine), window, cx),
                Act::Share => {
                    let half = page.half(page.is_mine);
                    share(ToShare::new(SCREENS, half.id, half.name), window, cx);
                }
                Act::Hide => hide_shared(vec![page.screen.id], format!("“{}”", page.screen.name), cx),
                Act::Remove => {
                    let this = cx.weak_entity();
                    let failed = move |words: SharedString, cx: &mut App| {
                        let _ = this.update(cx, |page, cx| {
                            page.shown().clone().update(cx, |live, cx| live.say(words, Tone::Critical, cx));
                        });
                    };
                    ask_to_remove(page.half(page.is_mine), failed, window, cx);
                }
            });
        };
        let more = Button::icon_only("more", Icon::More, "Screen options");
        let sign = icon(&self.screen.icon).size(px(16.)).text_color(style.colors.accent_text);
        let mut toolbar = Toolbar::new(self.screen.name.clone()).sign(div().pr(px(3.)).child(sign));
        let seen = OtherHomes::who_see(SCREENS, self.half(self.is_mine).id, cx);
        let mut about = Vec::new();
        if let Some(home) = &self.screen.home {
            about.push(format!("Shared by {}", home.name));
        } else if self.screen.audience != Audience::Home {
            about.push(seen_by(self.screen.audience, cx).to_string());
        }
        if !seen.is_empty() {
            about.push(format!("Shared with {}", seen.join(", ")));
        }
        if !about.is_empty() {
            toolbar = toolbar.detail(about.join(". "));
        }
        if self.screen.mine.is_some() {
            let look = cx.listener(|this, mine: &bool, _, cx| this.look_at(*mine, cx));
            let whose = Segmented::new(
                "whose",
                &["Everyone at home", "Private"],
                self.is_mine.into(),
                move |index, window, cx| look(&(index == 1), window, cx),
            );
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

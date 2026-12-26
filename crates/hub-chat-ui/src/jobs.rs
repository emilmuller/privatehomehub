//! The page of what the AI does without being told each time: the scheduled tasks of whoever is signed in.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, Window, div, px};
use hub_app::ModelPicker;
use hub_client::protocol::ai::AiUse;
use hub_ui::{PAGE_EDGE, Scrolls, section_with};
use hub_views::models::picker::Place;
use uuid::Uuid;

use crate::{
    bubble::WIDTH,
    tasks::{ShowChat, Tasks},
};

pub const NAME: &str = "Scheduled";

const EXAMPLES: [&str; 3] =
    ["Sort all my mail", "Tell me every morning what's on today", "Add new photos to the right albums"];

pub struct Jobs {
    tasks: Entity<Tasks>,
    /// Which one does all of them that have none of their own.
    model: Entity<ModelPicker>,
}

impl EventEmitter<ShowChat> for Jobs {}

impl Jobs {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let tasks = cx.new(|cx| Tasks::new(None, &EXAMPLES, cx));
        cx.subscribe(&tasks, |_, _, ShowChat(chat), cx| cx.emit(ShowChat(*chat))).detach();
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        let model = cx.new(|cx| ModelPicker::new(Place::Mine(AiUse::Tasks), cx).in_row());
        Self { tasks, model }
    }

    /// Somebody comes back to the page.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        self.tasks.update(cx, |tasks, cx| tasks.come_back(cx));
    }

    /// Shows the details of this task.
    pub fn show(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.tasks.update(cx, |tasks, cx| tasks.show(id, cx));
    }

    /// How many tasks are not paused.
    pub fn running(&self, cx: &App) -> usize {
        self.tasks.read(cx).running()
    }
}

impl Render for Jobs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let asked = "They run on your hub, even when your computer is off. You can also ask for one in a chat.";
        div().id("jobs").size_full().scrolls().child(
            div().flex().justify_center().px(PAGE_EDGE).pt(px(16.)).pb(px(48.)).child(
                div().w_full().max_w(px(WIDTH)).child(
                    section_with("Scheduled tasks", asked, Some(self.model.clone()), cx)
                        .pt_0()
                        .child(self.tasks.clone()),
                ),
            ),
        )
    }
}

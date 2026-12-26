//! The page of what the AI does without being told each time: the scheduled tasks of whoever is signed in, and what it
//! did and suggested without being asked.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, Window, div, px};
use hub_app::ModelPicker;
use hub_client::protocol::ai::AiUse;
use hub_ui::{PAGE_EDGE, Scrolls, section_with};
use hub_views::models::picker::Place;
use uuid::Uuid;

use crate::{
    bubble::WIDTH,
    ideas::Noticed,
    tasks::{ShowChat, Tasks},
};

pub const NAME: &str = "Scheduled";

const EXAMPLES: [&str; 3] =
    ["Sort all my mail", "Tell me every morning what's on today", "Add new photos to the right albums"];

pub struct Jobs {
    tasks: Entity<Tasks>,
    noticed: Entity<Noticed>,
    /// Which models do all tasks, and come up with the suggestions.
    model: Entity<ModelPicker>,
    model_of_suggestions: Entity<ModelPicker>,
}

impl EventEmitter<ShowChat> for Jobs {}

impl Jobs {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let tasks = cx.new(|cx| Tasks::new(None, &EXAMPLES, cx));
        cx.subscribe(&tasks, |_, _, ShowChat(chat), cx| cx.emit(ShowChat(*chat))).detach();
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        let noticed = cx.new(Noticed::new);
        cx.subscribe(&noticed, |_, _, ShowChat(chat), cx| cx.emit(ShowChat(*chat))).detach();
        let mut model = |what| cx.new(|cx| ModelPicker::new(Place::Mine(what), cx).in_row());
        let (model, model_of_suggestions) = (model(AiUse::Tasks), model(AiUse::Suggestions));
        Self { tasks, noticed, model, model_of_suggestions }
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
        let words = "What your assistant did and suggested without being asked.";
        let asked = "They run on your hub, even when your computer is off. You can also ask for one in a chat.";
        div().id("jobs").size_full().scrolls().child(
            div().flex().justify_center().px(PAGE_EDGE).pt(px(16.)).pb(px(48.)).child(
                div()
                    .w_full()
                    .max_w(px(WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        section_with("Scheduled tasks", asked, self.model.clone(), cx).pt_0().child(self.tasks.clone()),
                    )
                    .child(
                        section_with("Suggestions", words, self.model_of_suggestions.clone(), cx)
                            .child(self.noticed.clone()),
                    ),
            ),
        )
    }
}

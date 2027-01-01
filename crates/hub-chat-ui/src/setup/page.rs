//! The one page about models: those everyone at home uses, which administrators choose, and what each person chooses or
//! brings for themselves.

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, Window, div, px};
use hub_app::{AI_MODELS, Account, MODEL_RANKING, MODELS_BY_TASK, OWN_MODELS_BY_TASK, Part, Section, Seen, keep_in};
use hub_ui::{Icon, Segmented, heading, page};

use super::{OWN_MODELS, Place, Setup};
use crate::uses::OwnUses;

pub const LIMITS: &str = "Usage and limits";

pub const MODELS: Section = Section::new(AI_MODELS, "AI models", Icon::Chip, Models::open)
    .seen(Seen::Each)
    .setting()
    .also("chatgpt, claude, gemini, local ai, ollama, smarter ai")
    .parts(&[
        Part::of(MODEL_RANKING, Icon::Chip)
            .also("best model, order of the models, rank models, default model")
            .for_administrators()
            .entered(Models::enter_home),
        Part::of("Providers", Icon::Chip)
            .also("api key, openai, anthropic, claude subscription, local ai, ollama")
            .for_administrators()
            .entered(Models::enter_home),
        Part::of(MODELS_BY_TASK, Icon::Chip).for_administrators().entered(Models::enter_home),
        Part::of("Fallback models", Icon::Chip).for_administrators().entered(Models::enter_home),
        Part::of("Web search", Icon::Search).for_administrators().entered(Models::enter_home),
        Part::of(LIMITS, Icon::Chip)
            .also("costs, price, what the ai costs, budget, spending, tokens, kostnader")
            .for_administrators()
            .entered(Models::enter_home),
        Part::of("Embedding model", Icon::Search).for_administrators().entered(Models::enter_advanced),
        Part::of("Reranker", Icon::Search).for_administrators().entered(Models::enter_advanced),
        Part::of(OWN_MODELS_BY_TASK, Icon::Chip).entered(Models::enter_own),
        Part::of(OWN_MODELS, Icon::Key).also("my own api key, my own subscription").entered(Models::enter_own),
    ]);

const HOME: usize = 0;
const OWN: usize = 1;

pub struct Models {
    shown: usize,
    /// Only for administrators.
    home: Option<Entity<Setup>>,
    own: Entity<Setup>,
    uses: Entity<OwnUses>,
}

impl Models {
    /// As the hub has it now, whenever somebody comes to the page.
    fn open(window: &mut Window, cx: &mut App) -> AnyView {
        let page = Self::of(window, cx);
        page.update(cx, |this, cx| {
            for setup in this.home.iter().chain([&this.own]) {
                setup.update(cx, |setup, cx| setup.load(cx));
            }
        });
        page.into()
    }

    fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        keep_in(window, cx, |_, cx| {
            let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
            Self {
                shown: if is_in_charge { HOME } else { OWN },
                home: is_in_charge.then(|| cx.new(|cx| Setup::new(Place::Page, cx))),
                own: cx.new(|cx| Setup::new(Place::Own, cx)),
                uses: cx.new(OwnUses::new),
            }
        })
    }

    fn enter_home(window: &mut Window, cx: &mut App) {
        Self::of(window, cx).update(cx, |this, cx| this.show(HOME, cx));
    }

    fn enter_own(window: &mut Window, cx: &mut App) {
        Self::of(window, cx).update(cx, |this, cx| this.show(OWN, cx));
    }

    fn enter_advanced(window: &mut Window, cx: &mut App) {
        Self::of(window, cx).update(cx, |this, cx| {
            this.show(HOME, cx);
            if let Some(home) = &this.home {
                home.update(cx, |home, cx| home.show_advanced(true, cx));
            }
        });
    }

    fn show(&mut self, shown: usize, cx: &mut Context<Self>) {
        self.shown = shown;
        cx.notify();
    }
}

impl Render for Models {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        // Whoever can only choose for themselves has nothing to switch between.
        let whose = self.home.is_some().then(|| {
            let whose = Segmented::new("whose", &["Everyone at home", "Only you"], self.shown, move |shown, _, cx| {
                let _ = this.update(cx, |this, cx| this.show(shown, cx));
            });
            div().flex().child(whose)
        });
        let body = div().flex().flex_col().gap(px(16.)).children(whose);
        let body = match self.home.as_ref().filter(|_| self.shown == HOME) {
            Some(home) => body.child(home.clone()),
            None => {
                let words = "What your assistant uses for you. A local model keeps what it reads in your home.";
                body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(heading(OWN_MODELS_BY_TASK, words, cx))
                        .child(self.uses.clone())
                        .child(self.own.clone()),
                )
            }
        };
        let words = match self.home.is_some() {
            true => "The models that answer everyone at home, and those only you use.",
            false => "The models that answer you, and your own.",
        };
        page(AI_MODELS, "AI models", words, body, cx)
    }
}

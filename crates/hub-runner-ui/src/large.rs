//! A program in a window of its own. It is the same one, and goes on where it was.

use gpui_kit::prelude::*;
use gpui_kit::{AnyEntity, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Thing, show};
use hub_ui::Icon;

use crate::Runner;

struct Large {
    runner: Entity<Runner>,
    /// Who does what the program asks for. It would be gone when somebody leaves the chat.
    _owner: Option<AnyEntity>,
}

pub(crate) fn open(runner: Entity<Runner>, cx: &mut App) {
    let it = runner.read(cx);
    let (title, owner, size) = (SharedString::from(it.title()), it.owner(), it.size_of_window());
    let key = format!("program:{}", runner.entity_id());
    let make = move |_: &mut Window, cx: &mut App| {
        let (runner, owner) = (runner.clone(), owner.clone());
        runner.update(cx, |runner, cx| runner.set_large(true, cx));
        cx.new(|cx| {
            cx.on_release(|this: &mut Large, cx| this.runner.update(cx, |runner, cx| runner.set_large(false, cx)))
                .detach();
            cx.observe(&runner, |_, _, cx| cx.notify()).detach();
            Large { runner, _owner: owner }
        })
    };
    show(Thing::new(key, title, Icon::Named("game"), size, make), cx);
}

impl Render for Large {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.runner.update(cx, |runner, cx| runner.surface(px(0.), window, cx));
        div().size_full().child(page)
    }
}

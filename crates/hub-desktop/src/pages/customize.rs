use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, DragMoveEvent, Entity, Pixels, SharedString, Task, Window, WindowId, div, px,
};
use hub_activity_ui::Activity;
use hub_add_ons_ui::AddOnsList;
use hub_app::{Account, Loaded, Part, Section, arrange, arrangement, can_undo, failure, on_arrangement, online};
use hub_client::{
    Error, Session,
    protocol::{
        activity::Area,
        customize::{Arrangement, Customize, PageChange},
    },
};
use hub_elements_ui::{Gallery, Half, Screens, ask_for_change, ask_to_remove};
use hub_features_ui::Requests;
use hub_ui::{
    ActiveStyle, AppIcon, AskName, Button, Card, Field, Icon, Notice, ON_OFF, OnGlass, Picked, Segmented, StyledText,
    Tone, glass, high, menu, on_off, page, row,
};
use uuid::Uuid;

use crate::{
    dock::moved,
    sections::{Is, Place, arranged_places},
};

pub const CUSTOMIZE: Section = Section::new("customize", "Customize", Icon::Named("adjust"), |window, cx| {
    cx.new(|cx| Customizing::new(window, cx)).into()
})
.setting()
.parts(&[
    Part::of("Feature requests", Icon::Idea),
    Part::of(hub_add_ons_ui::PLACE, Icon::Named("homes")),
    Part::of("Pages", Icon::Named("adjust")),
    Part::of("Elements", Icon::Named("adjust")),
]);

const LINE: Pixels = px(46.);
const ONLY_YOU: &str = "Only you see these changes.";
const FOR_EVERYONE: &str = "Everyone sees these changes.";

/// The pages of the app and everything that was changed about it. What the AI can do here people can do as well.
struct Customizing {
    wish: Entity<InputState>,
    /// Whether it is about everyone or only about whoever is signed in.
    for_everyone: bool,
    /// How the pages are for everyone. Only administrators need to know.
    of_everyone: Loaded<Arrangement>,
    /// What an administrator has just changed for everyone, until the hub says the same.
    just_now: Arrangement,
    /// What the AI has designed for its answers and for pages.
    elements: Entity<Gallery>,
    /// What neither the app nor the assistant can do yet.
    requests: Entity<Requests>,
    /// Pages from other homes.
    add_ons: Entity<AddOnsList>,
    /// What people and the assistant changed about the app.
    activity: Entity<Activity>,
    /// The page that somebody drags, and the order there is while they do.
    dragged: Option<(SharedString, Arrangement)>,
    trouble: Option<SharedString>,
}

/// A page on its way to another place in the list.
struct Dragged {
    key: SharedString,
    name: SharedString,
    icon: Icon,
    /// Where that began. Every window draws what is dragged, but it belongs in this list.
    window: Option<WindowId>,
}

impl Customizing {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hint = "For example: add a packing list, or show who drives on each event";
        let wish = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&wish, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.ask(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        Loaded::follow(
            cx,
            &["customizations", "screens"],
            |this: &mut Self| {
                this.just_now = Arrangement::default();
                &mut this.of_everyone
            },
            |session| async move { session.arrangement_of_everyone().await },
        );
        on_arrangement(cx, |this: &mut Self, cx| {
            this.just_now = Arrangement::default();
            cx.notify();
        });
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        Self {
            wish,
            for_everyone: false,
            of_everyone: Loaded::Loading,
            just_now: Arrangement::default(),
            elements: cx.new(Gallery::new),
            requests: cx.new(Requests::new),
            add_ons: cx.new(AddOnsList::new),
            activity: cx.new(|cx| Activity::of(Area::App, cx)),
            dragged: None,
            trouble: None,
        }
    }

    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wish = self.wish.read(cx).value().trim().to_owned();
        if !wish.is_empty() {
            self.wish.update(cx, |state, cx| state.set_value("", window, cx));
            hub_chat_ui::ask(format!("Change this app: {wish}"), cx);
        }
    }

    /// How the pages are for those whom this is about.
    fn now(&self, cx: &App) -> Arrangement {
        if !self.for_everyone {
            return arrangement(cx).clone();
        }
        let mut now = self.of_everyone.ready().cloned().unwrap_or_default();
        now.then(self.just_now.clone());
        now
    }

    /// All of them in their order, also while somebody drags one of them.
    fn places(&self, cx: &mut Context<Self>) -> Vec<Place> {
        let mut now = self.now(cx);
        if let Some((_, order)) = &self.dragged {
            now.then(order.clone());
        }
        let all = arranged_places(&now, cx).into_iter();
        all.filter(|place| !(self.for_everyone && place.is_private)).collect()
    }

    fn change(&mut self, changes: Arrangement, cx: &mut Context<Self>) {
        if changes == Arrangement::default() {
            return;
        }
        if !self.for_everyone {
            return arrange(changes, cx);
        }
        self.just_now.then(changes.clone());
        let wanted = Customize { for_everyone: true, changes, why: None };
        self.run(cx, async move |session| {
            let done = session.customize(&wanted).await?;
            Ok(Some(done.id))
        });
    }

    fn change_page(&mut self, key: &str, change: PageChange, cx: &mut Context<Self>) {
        self.change(Arrangement { pages: [(key.to_owned(), change)].into(), ..Default::default() }, cx);
    }

    /// Asks the hub for something. If the answer is a change, Ctrl+Z undoes it.
    fn run<F>(&mut self, cx: &mut Context<Self>, call: impl FnOnce(Session) -> F)
    where
        F: Future<Output = Result<Option<Uuid>, Error>> + Send + 'static,
    {
        self.trouble = None;
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(None) => {}
                    Ok(Some(id)) => can_undo(move |session| async move { session.undo_customization(id).await }, cx),
                    Err(error) => {
                        this.just_now = Arrangement::default();
                        this.trouble = Some(failure(&error, cx));
                    }
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Puts a page where another one is.
    fn put(&mut self, key: &str, there: &str, cx: &mut Context<Self>) {
        let order = moved(&self.places(cx), key, there);
        self.change(order, cx);
    }

    fn dragged_over(&mut self, key: SharedString, there: &str, cx: &mut Context<Self>) {
        let order = moved(&self.places(cx), &key, there);
        if self.dragged.as_ref().is_none_or(|(_, before)| *before != order) {
            self.dragged = Some((key, order));
            cx.notify();
        }
    }

    fn dropped(&mut self, cx: &mut Context<Self>) {
        if let Some((_, order)) = self.dragged.take() {
            self.change(order, cx);
            cx.notify();
        }
    }

    fn rename(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let now = place.name.clone();
        let rename = move |name: String, cx: &mut App| {
            let change = PageChange { name: Some(name), ..Default::default() };
            let _ = this.update(cx, |this, cx| this.change_page(&place.key, change, cx));
            Task::ready(Ok(()))
        };
        AskName::new("Rename page", "Name", "Rename").now(now).ask(rename, |(), _, _| {}, window, cx);
    }

    /// `before` and `after` are the pages next to it.
    fn more(
        &self,
        place: &Place,
        before: Option<SharedString>,
        after: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[derive(Clone, Copy)]
        enum Does {
            Rename,
            ResetName,
            Up,
            Down,
            Edit,
            Delete,
        }
        let screens = Screens::all(cx);
        let program = match place.is {
            Is::Screen(id) => screens.read(cx).get(id),
            Is::Ours(section) => screens.read(cx).instead_of(section.id),
            Is::Settings => None,
        };
        let program = program.map(|screen| Half::of(screen, screen.id, cx));
        let is_renamed = place.name != place.usual_name;
        let can_change = !matches!(place.is, Is::Settings);
        let mut all = Vec::new();
        if can_change {
            all.push((Does::Rename, Picked::from("Rename").icon(Icon::Edit)));
        }
        if is_renamed {
            all.push((Does::ResetName, Picked::from("Reset name").icon(Icon::Undo).note(place.usual_name.clone())));
        }
        if before.is_some() {
            all.push((Does::Up, Picked::from("Move up").icon(Icon::ChevronUp)));
        }
        if after.is_some() {
            all.push((Does::Down, Picked::from("Move down").icon(Icon::ChevronDown)));
        }
        if let Some(program) = &program {
            all.push((Does::Edit, Picked::from("Edit with AI").icon(Icon::Assistant).divided()));
            all.push(match program.replaces {
                true => (Does::Delete, Picked::from("Restore original page").icon(Icon::Undo)),
                false => (Does::Delete, Picked::from("Delete").icon(Icon::Delete).note("The data isn't deleted")),
            });
        }
        if all.is_empty() {
            return div().flex_none().size(cx.style().metrics.control_height).into_any_element();
        }
        let (does, options): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let (this, place) = (cx.weak_entity(), place.clone());
        let label = format!("Options for {}", place.name);
        let button = Button::icon_only(SharedString::from(format!("more-{}", place.key)), Icon::More, label);
        let id = SharedString::from(format!("more-menu-{}", place.key));
        menu(id, button, Anchor::TopRight, options, move |index: usize, window: &mut Window, cx: &mut App| {
            let key = place.key.clone();
            let _ = this.update(cx, |this, cx| match (does[index], &program) {
                (Does::Rename, _) => this.rename(place.clone(), window, cx),
                (Does::ResetName, _) => {
                    this.change_page(&key, PageChange { name: Some(String::new()), ..Default::default() }, cx);
                }
                (Does::Up, _) => before.iter().for_each(|there| this.put(&key, there, cx)),
                (Does::Down, _) => after.iter().for_each(|there| this.put(&key, there, cx)),
                (Does::Edit, Some(program)) => ask_for_change(program.clone(), window, cx),
                (Does::Delete, Some(program)) => {
                    let this = cx.weak_entity();
                    let failed = move |words: SharedString, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| {
                            this.trouble = Some(words);
                            cx.notify();
                        });
                    };
                    ask_to_remove(program.clone(), failed, window, cx);
                }
                _ => {}
            });
        })
        .into_any_element()
    }

    fn line(&self, all: &[Place], at: usize, cx: &mut Context<Self>) -> AnyElement {
        let place = &all[at];
        let style = cx.style();
        let c = style.colors.clone();
        let is_dragged = self.dragged.as_ref().is_some_and(|(key, _)| *key == place.key) && cx.has_active_drag();
        let key = place.key.clone();
        let turn = cx.listener(move |this, on: &bool, _, cx| {
            this.change_page(&key, PageChange { hidden: Some(!on), ..Default::default() }, cx);
        });
        let shown = !place.is_hidden;
        let id = SharedString::from(format!("shows-{}", place.key));
        let label = format!("Show {}", place.name);
        // Nobody can hide the settings, so that they always find their way back.
        let shows = match place.is {
            Is::Settings => div().flex_none().w(ON_OFF).into_any_element(),
            _ => on_off(id, label, shown, cx, move |on, window, cx| turn(&on, window, cx)).into_any_element(),
        };
        let there = place.key.clone();
        let next = |by: isize| Some(all.get(at.checked_add_signed(by)?)?.key.clone());
        let (before, after) = (next(-1), next(1));
        let dragged = Dragged { key: place.key.clone(), name: place.name.clone(), icon: place.icon, window: None };
        let quiet = match (place.name != place.usual_name, place.is_private) {
            (true, _) => Some(place.usual_name.clone()),
            (_, true) => Some("Private".into()),
            _ => None,
        };
        div()
            .id(SharedString::from(format!("page-{}", place.key)))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(LINE)
            .pl(px(10.))
            .pr(px(10.))
            .when(at > 0, |this| this.border_t_1().border_color(c.divider))
            .when(is_dragged, |this| this.bg(c.selected))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<Dragged>, _, cx| {
                if event.bounds.contains(&event.event.position) {
                    this.dragged_over(event.drag(cx).key.clone(), &there, cx);
                }
            }))
            .child(
                div()
                    .id(SharedString::from(format!("move-{}", place.key)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(26.))
                    .rounded(style.metrics.control_radius)
                    .cursor_grab()
                    .hover(|this| this.bg(c.subtle_hover))
                    .text_color(c.text_tertiary)
                    .child(Icon::Named("move").size(px(16.)))
                    .on_drag(dragged, |dragged, _, window, cx| {
                        let (key, name, icon) = (dragged.key.clone(), dragged.name.clone(), dragged.icon);
                        let window = Some(window.window_handle().window_id());
                        cx.new(|_| Dragged { key, name, icon, window })
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .when(place.is_hidden, |this| this.opacity(0.5))
                    .child(AppIcon::new(place.icon, px(24.)))
                    .child(div().text_strong(&style).truncate().child(place.name.clone()))
                    .children(
                        quiet.map(|words| {
                            div().text_caption(&style).truncate().text_color(c.text_tertiary).child(words)
                        }),
                    ),
            )
            .child(shows)
            .child(self.more(place, before, after, cx))
            .into_any_element()
    }

    fn pages(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let all = self.places(cx);
        let lines: Vec<_> = (0..all.len()).map(|at| self.line(&all, at, cx)).collect();
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let whose = is_in_charge.then(|| {
            let choose = cx.listener(|this, index: &usize, _, cx| {
                this.for_everyone = *index == 1;
                this.just_now = Arrangement::default();
                cx.notify();
            });
            Segmented::new(
                "whose-pages",
                &["Private", "Everyone at home"],
                self.for_everyone.into(),
                move |index, window, cx| {
                    choose(&index, window, cx);
                },
            )
            .notes([ONLY_YOU, FOR_EVERYONE])
        });
        let reset = Button::new("reset", "Reset")
            .icon(Icon::Undo)
            .on_click(cx.listener(|this, _, _, cx| this.change(Arrangement { reset: true, ..Default::default() }, cx)));
        let words = match self.for_everyone {
            true => FOR_EVERYONE,
            false => ONLY_YOU,
        };
        let front = Icon::Named("screen").size(px(24.)).text_color(cx.style().colors.text_secondary);
        let actions = whose.map(IntoElement::into_any_element).into_iter().chain([reset.into_any_element()]);
        let head = row(front, "Pages", words, actions.collect(), true, cx);
        Card::new().flush().child(head).child(
            div().id("pages").flex().flex_col().border_t_1().border_color(cx.style().colors.divider).children(lines),
        )
    }
}

impl Render for Dragged {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        if self.window != Some(window.window_handle().window_id()) {
            return div();
        }
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(38.))
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .on_glass(glass(style.metrics.control_radius).high(1.6))
            .font_family(style.text_font.clone())
            .text_strong(&style)
            .text_color(c.text)
            .child(AppIcon::new(self.icon, px(22.)))
            .child(self.name.clone())
    }
}

impl Render for Customizing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        // Dropped where nothing takes it.
        if self.dragged.is_some() && !cx.has_active_drag() {
            self.dropped(cx);
        }
        let is_empty = self.wish.read(cx).value().trim().is_empty();
        let ask = Card::new().child(
            div()
                .flex()
                .items_end()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().child(
                    Field::new(&self.wish, "Ask your assistant to add or change something").icon(Icon::Assistant),
                ))
                .child(
                    Button::new("ask", "Ask")
                        .large()
                        .primary()
                        .needs(is_empty.then_some("Describe what you want"))
                        .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx))),
                ),
        );
        let heading = |words: &'static str| div().pt(px(8.)).text_subtitle(&style).child(words);
        let body = div()
            .id("customize-body")
            .flex()
            .flex_col()
            .gap(px(16.))
            .on_drop(cx.listener(|this, _: &Dragged, _, cx| this.dropped(cx)))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words)))
            .child(ask)
            .child(div().pt(px(8.)).child(self.requests.clone()))
            .child(div().pt(px(8.)).child(self.add_ons.clone()))
            .child(self.pages(cx))
            .child(heading("Elements"))
            .child(self.elements.clone())
            .child(heading("Activity"))
            .child(self.activity.clone());
        page("customize", "Customize", "Reorder, hide, and rename pages. Undo changes to the app.", body, cx)
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::customize::PAGES;

    #[test]
    fn the_hub_knows_every_page_that_can_be_customized() {
        for section in crate::sections::sections().filter(|section| !section.setting && !section.unlisted) {
            assert!(PAGES.iter().any(|page| page.id == section.id && page.name == section.name), "{}", section.id);
        }
    }
}

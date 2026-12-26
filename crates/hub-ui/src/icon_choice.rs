//! Choosing an icon for something of one's own, such as a calendar, a list or an album.

use std::rc::Rc;

use gpui_kit::component::{Selectable, popover::Popover};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, Focusable, Role, SharedString, Window, div, px,
};
use hub_emoji::Emoji;

use crate::{ActiveStyle, EmojiPicker, Icon, PickedEmoji, PickedNone, Picture, StyledText, emoji::languages};

/// A button with the icon that something has. A click opens all there are, with those first that fit its name. Belongs
/// in front of the [`Field`](crate::Field) with the name.
pub struct IconChoice {
    chosen: Option<&'static Emoji>,
    /// The icon it has as long as nobody chooses one, such as that of its calendar.
    inherited: Option<&'static Emoji>,
    suggested: Vec<&'static Emoji>,
    /// The guess is taken without asking, until somebody chooses something.
    takes_guess: bool,
    name: String,
    picker: Entity<EmojiPicker>,
    is_open: bool,
    /// What the button for having none of its own is called.
    without: Option<SharedString>,
    looks: Option<Looks>,
}

/// Draws the icon that something has, if it is not to look like a button.
type Looks = Rc<dyn Fn(Option<&str>, &App) -> AnyElement>;

/// The icon that fits a name best, for something that nobody chose one for. None if it has that already from
/// `inherited`. `people` are names in it that say nothing about what it is.
pub fn fitting_icon(name: &str, people: &[&str], inherited: Option<&str>) -> Option<String> {
    let best = *hub_emoji::suggest(name, people, languages()).first()?;
    (Some(best) != inherited.and_then(hub_emoji::find)).then(|| best.as_str().to_owned())
}

/// Somebody chose another icon, or none.
pub struct IconChosen;

impl EventEmitter<IconChosen> for IconChoice {}

impl IconChoice {
    pub fn new(chosen: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let picker = cx.new(|cx| EmojiPicker::new(window, cx));
        cx.subscribe(&picker, |this, _, PickedEmoji(emoji), cx| this.choose(hub_emoji::find(emoji), cx)).detach();
        cx.subscribe(&picker, |this, _, _: &PickedNone, cx| this.choose(None, cx)).detach();
        Self {
            chosen: chosen.and_then(hub_emoji::find),
            inherited: None,
            suggested: Vec::new(),
            takes_guess: false,
            name: String::new(),
            picker,
            is_open: false,
            without: None,
            looks: None,
        }
    }

    /// Instead of a button beside a field, this is what people click on: the icon as it is anywhere else.
    pub fn looks(mut self, draw: impl Fn(Option<&str>, &App) -> AnyElement + 'static) -> Self {
        self.looks = Some(Rc::new(draw));
        self
    }

    /// What it is called to have no icon of its own.
    pub fn without(mut self, words: impl Into<SharedString>) -> Self {
        self.without = Some(words.into());
        self
    }

    /// Shows all the icons, as a click does.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_open = true;
        let suggested = self.suggested.clone();
        let usual = if self.inherited.is_some() { "Same as calendar" } else { "No icon" };
        let none = self.without.clone().unwrap_or(usual.into());
        let none = self.chosen.is_some().then_some(none);
        self.picker.update(cx, |picker, cx| {
            picker.offer_none(none);
            picker.start_with(suggested, window, cx);
        });
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.is_open {
            self.is_open = false;
            cx.notify();
        }
    }

    /// For something new: it gets the icon that fits its name best, which people see and can change.
    pub fn takes_guess(mut self) -> Self {
        self.takes_guess = true;
        self
    }

    /// What to save. None if it has no icon of its own.
    pub fn icon(&self) -> Option<String> {
        self.chosen.map(|emoji| emoji.as_str().to_owned())
    }

    /// It has this one now, because somebody chose it elsewhere. An empty one is none.
    pub fn set_icon(&mut self, emoji: &str, cx: &mut Context<Self>) {
        let now = hub_emoji::find(emoji);
        if self.chosen != now {
            self.chosen = now;
            cx.notify();
        }
    }

    /// Call when the name changes. `people` are names in it that say nothing about what it is.
    pub fn set_name(&mut self, name: &str, people: &[&str], cx: &mut Context<Self>) {
        if self.name == name {
            return;
        }
        self.name = name.to_owned();
        self.suggested = hub_emoji::suggest(name, people, languages());
        if self.takes_guess {
            self.chosen = self.best();
        }
        cx.notify();
    }

    /// Something made this icon the right one, such as the kind of calendar. People can still change it. Without one it
    /// is what fits the name again.
    pub fn set_guess(&mut self, emoji: &str, cx: &mut Context<Self>) {
        if self.takes_guess {
            self.chosen = hub_emoji::find(emoji).or_else(|| self.best());
            cx.notify();
        }
    }

    pub fn set_inherited(&mut self, emoji: Option<&str>, cx: &mut Context<Self>) {
        self.inherited = emoji.and_then(hub_emoji::find);
        if self.takes_guess {
            self.chosen = self.best();
        }
        cx.notify();
    }

    /// What fits the name, unless it has that already.
    fn best(&self) -> Option<&'static Emoji> {
        self.suggested.first().copied().filter(|best| Some(*best) != self.inherited)
    }

    fn choose(&mut self, emoji: Option<&'static Emoji>, cx: &mut Context<Self>) {
        self.chosen = emoji;
        self.takes_guess = false;
        self.is_open = false;
        cx.emit(IconChosen);
        cx.notify();
    }
}

impl Render for IconChoice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let trigger = Trigger {
            shown: self.chosen.or(self.inherited),
            is_own: self.chosen.is_some(),
            is_open: false,
            looks: self.looks.clone(),
        };
        let change = cx.listener(|this, open: &bool, window, cx| match open {
            true => this.open(window, cx),
            false => this.close(cx),
        });
        let picker = self.picker.clone();
        let radius = px(8.);
        div().child(
            Popover::new("icon-choice")
                .trigger(trigger)
                .anchor(Anchor::TopLeft)
                .rounded(radius)
                .p(px(14.))
                .open(self.is_open)
                .track_focus(&self.picker.focus_handle(cx))
                .on_open_change(move |open, window, cx| change(open, window, cx))
                .content(move |_, _, _| div().text_body(&style).child(picker.clone())),
        )
    }
}

/// As high as a field, so that the two stand side by side.
#[derive(IntoElement)]
struct Trigger {
    shown: Option<&'static Emoji>,
    is_own: bool,
    is_open: bool,
    looks: Option<Looks>,
}

impl Selectable for Trigger {
    fn selected(mut self, selected: bool) -> Self {
        self.is_open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.is_open
    }
}

impl RenderOnce for Trigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let content = match self.shown {
            Some(emoji) => Picture::new(emoji.as_str())
                .size(px(20.))
                .when(!self.is_own, |this| this.opacity(0.55))
                .into_any_element(),
            // Pale, so that nobody takes it for the icon.
            None => div().opacity(0.4).child(Icon::Smile.size(px(20.))).into_any_element(),
        };
        let name: SharedString = match self.shown {
            Some(emoji) => format!("Icon: {}", emoji.name()).into(),
            None => "Choose an icon".into(),
        };
        if let Some(draw) = &self.looks {
            // What it lies on gets a little lighter or darker around it.
            let around = if self.is_open { c.subtle_pressed } else { gpui_kit::transparent_black() };
            return div()
                .id("icon")
                .role(Role::Button)
                .aria_label(name)
                .flex_none()
                .p(px(3.))
                .m(px(-3.))
                .rounded_full()
                .cursor_pointer()
                .bg(around)
                .hover(|this| this.bg(c.subtle_pressed))
                .child(draw(self.shown.map(|emoji| emoji.as_str()), cx));
        }
        div()
            .id("icon")
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(style.metrics.control_height + px(4.))
            .rounded(style.metrics.control_radius)
            .border_1()
            .border_color(if self.is_open { c.accent } else { c.control_border })
            .bg(if self.is_open { c.control_pressed } else { c.control })
            .hover(|this| this.bg(c.control_hover))
            .child(content)
    }
}

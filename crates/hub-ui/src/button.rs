use std::{mem::take, rc::Rc, time::Duration};

use gpui_kit::component::{Selectable, tooltip::Tooltip};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, App, ClickEvent, Div, ElementId, FontWeight, Hsla, Pixels, Role, SharedString, Stateful, Task, Window,
    anchored, div, point, px, relative, transparent_black,
};

use crate::{
    ActiveStyle, Colors, Icon, StyledText,
    cancel::{Out, leads_out},
    choose::floats,
    dialog::is_in_dialog,
    focus::KeyboardFocus,
    frame::page_width,
    in_front::{MARGIN, foremost},
    motion::{Appears, Late, Lights, Opener, Surface},
    parts::{fold_arrow, progress_ring_on},
    style::wide,
    tools::{Look, tool_in_another},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// The one thing most people came to do. Use it once per screen.
    Primary,
    #[default]
    Standard,
    /// No background until the pointer is over it.
    Subtle,
    /// For what cannot be undone. It is red where somebody is asked, in a dialog or an alert. On a page it only leads to
    /// that question, so it looks like every other button there, as on a Mac.
    Danger,
}

/// A narrower page has none for the words on a button that [`folds`](Button::folds).
const ROOM_FOR_WORDS: f32 = 620.;

pub(crate) type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement, Clone)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    name: Option<SharedString>,
    icon: Option<Icon>,
    kind: Kind,
    large: bool,
    small: bool,
    wide: bool,
    in_toolbar: bool,
    /// See [`Button::in_toolbar`].
    is_tool: bool,
    folds: bool,
    busy: bool,
    disabled: bool,
    /// See [`Button::needs`].
    needs: Option<SharedString>,
    held: bool,
    leads_to_menu: bool,
    is_open: Option<bool>,
    out: Option<Out>,
    hint: Option<SharedString>,
    explained: Option<SharedString>,
    count: Option<SharedString>,
    without_tab: bool,
    on_click: Option<OnClick>,
}

impl Button {
    /// What is between the edge of a button and its words. One without a ground goes so far to the left that its icon or
    /// its words begin exactly where the text above them does.
    pub const EDGE: Pixels = px(14.);
    /// The same for a small one.
    pub const SMALL_EDGE: Pixels = px(11.);

    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self { label: Some(label.into()), ..Self::empty(id.into()) }
    }

    /// Leaves something as it was. Escape does the same for as long as this is shown.
    pub fn cancel(id: impl Into<ElementId>) -> Self {
        Self { out: Some(Out::Cancel), ..Self::new(id, "Cancel") }
    }

    /// A button with only an icon. `name` is what a screen reader says.
    pub fn icon_only(id: impl Into<ElementId>, icon: Icon, name: impl Into<SharedString>) -> Self {
        Self { icon: Some(icon), name: Some(name.into()), kind: Kind::Subtle, ..Self::empty(id.into()) }
    }

    /// The arrow to where somebody came from.
    pub fn back(id: impl Into<ElementId>) -> Self {
        Self::icon_only(id, Icon::Back, "Back").leads_back()
    }

    /// Going back in a browser or on a phone does the same as a click on this, for as long as it is shown.
    pub fn leads_back(mut self) -> Self {
        self.out = Some(Out::Back);
        self
    }

    /// Only the arrow that [`unfolds`](Self::unfolds) shows. `name` is what a screen reader says.
    pub fn arrow_only(id: impl Into<ElementId>, is_open: bool, name: impl Into<SharedString>) -> Self {
        Self { is_open: Some(is_open), name: Some(name.into()), kind: Kind::Subtle, ..Self::empty(id.into()) }
    }

    fn empty(id: ElementId) -> Self {
        Self {
            id,
            label: None,
            name: None,
            icon: None,
            kind: Kind::default(),
            large: false,
            small: false,
            wide: false,
            in_toolbar: false,
            is_tool: false,
            folds: false,
            busy: false,
            disabled: false,
            needs: None,
            held: false,
            leads_to_menu: false,
            is_open: None,
            out: None,
            hint: None,
            explained: None,
            count: None,
            without_tab: false,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    pub fn primary(self) -> Self {
        self.kind(Kind::Primary)
    }

    /// As high as a [`Field`](crate::Field), to stand beside one or as the main action of a form.
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// For a place between lines of text, where a usual one would push them apart.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// As wide as whatever it is in.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    /// Whether it has no words, so that it can share its ground with others.
    pub(crate) fn is_quiet(&self) -> bool {
        self.label.is_none() && self.kind == Kind::Subtle
    }

    /// With a color of its own, so that it stands on nothing else.
    pub(crate) fn is_colored(&self) -> bool {
        self.kind == Kind::Primary
    }

    /// A little larger, as everything on a [`Toolbar`](crate::Toolbar) is. An icon keeps its size, because it has the
    /// ground of its group around it, and so do words in a group.
    pub(crate) fn id(&self) -> &ElementId {
        &self.id
    }

    pub(crate) fn put_in_toolbar(&mut self, look: Look) {
        // One that opens a flyout draws its ground by itself, and is put on that later.
        self.fold(look.folded);
        if self.is_tool {
            return;
        }
        self.in_toolbar = !look.in_group || self.label.is_none();
        if look.in_group && self.kind == Kind::Standard {
            self.kind = Kind::Subtle;
        }
    }

    /// Leaves only the icon, or all of it, whatever [`folds`](Self::folds) says.
    fn fold(&mut self, folded: Option<bool>) {
        self.folds &= folded.is_none();
        if folded == Some(true) && self.can_fold() {
            (self.name, self.hint, self.leads_to_menu) = (self.label.take(), None, false);
        }
    }

    /// Whether its icon alone still says what it does.
    pub(crate) fn can_fold(&self) -> bool {
        self.icon.is_some() && self.label.is_some()
    }

    /// Only a circle with an icon in it.
    pub(crate) fn is_only_icon(&self) -> bool {
        self.label.is_none() && self.count.is_none() && !self.is_tool
    }

    /// Looks the same and does nothing, to find out how wide it is.
    pub(crate) fn only_drawn(self) -> Self {
        Self { out: None, on_click: None, needs: None, ..self }
    }

    /// For one that a [`Toolbar`](crate::Toolbar) can't see, because it opens a flyout or a view draws it.
    pub fn in_toolbar(mut self) -> Self {
        self.is_tool = true;
        self
    }

    /// Only its icon in a narrow window, so that what is beside it keeps its room. On a
    /// [`Toolbar`](crate::Toolbar) every button with an icon does so by itself.
    pub fn folds(mut self) -> Self {
        self.folds = true;
        self
    }

    /// The Tab key passes over it, because the keyboard gets to the same in another way, such as in a menu. It is for what
    /// stands beside each of very many things.
    pub fn without_tab(mut self) -> Self {
        self.without_tab = true;
        self
    }

    /// Shows that work is under way, and ignores clicks until it is done.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Can't be clicked before somebody has done something, such as "Enter a name". It says so to whoever clicks it anyway,
    /// because nothing is worse than a button on which nothing happens.
    pub fn needs(mut self, what: Option<impl Into<SharedString>>) -> Self {
        self.needs = what.map(Into::into);
        self.disabled |= self.needs.is_some();
        self
    }

    /// With quiet words after the label, such as the keys that do the same.
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// What there is to know about the label, for whoever points at it. It takes no room, unlike a [`hint`](Self::hint).
    pub fn explained(mut self, words: impl Into<SharedString>) -> Self {
        self.explained = Some(words.into());
        self
    }

    /// How much there is, next to an icon, such as how many people like something. Nothing if there is none.
    pub fn count(mut self, count: usize) -> Self {
        self.count = (count > 0).then(|| count.to_string().into());
        self
    }

    /// With a small arrow, so that a word does not look like a label when a menu opens from it.
    pub fn opens_menu(mut self) -> Self {
        self.leads_to_menu = true;
        self
    }

    /// With an arrow that says whether what this button opens and closes below it is open.
    pub fn unfolds(mut self, is_open: bool) -> Self {
        self.is_open = Some(is_open);
        self
    }

    pub fn on_click(mut self, listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(listener));
        self
    }
}

/// So that a button can open a flyout, and looks pressed for as long as that is open.
impl Selectable for Button {
    fn selected(mut self, selected: bool) -> Self {
        self.held = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.held
    }
}

impl RenderOnce for Button {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if take(&mut self.is_tool) {
            return tool_in_another(self, cx).into_any_element();
        }
        if self.folds && page_width(window, cx) < wide(ROOM_FOR_WORDS) {
            self.fold(Some(true));
        }
        if self.kind == Kind::Danger && !is_in_dialog(window) {
            self.kind = Kind::Standard;
        }
        let style = cx.style();
        let c = &style.colors;
        let is_on_bar = self.in_toolbar && !self.is_quiet();
        let height = match () {
            () if self.in_toolbar => style.metrics.tool_height,
            () if self.large => style.metrics.control_height + px(4.),
            () if self.small => style.metrics.control_height - px(6.),
            () => style.metrics.control_height,
        };
        // Round at both ends, and an icon alone is in a circle.
        let radius = height / 2.;
        let only_icon = self.label.is_none();
        let is_round = only_icon && self.count.is_none();
        let quiet = self.disabled || self.busy;
        if let Some(out) = self.out {
            leads_out(out, &self.id, self.on_click.clone().filter(|_| !quiet), window, cx);
        }
        let name = self.name.clone().or_else(|| self.label.clone()).unwrap_or_default();
        // An icon alone does not say to everybody what it does.
        let tip = self.explained.clone().or(self.name.filter(|_| only_icon));
        let text = match self.kind {
            _ if self.disabled => c.text_disabled,
            Kind::Primary => c.on_accent,
            Kind::Danger => c.on_critical_control,
            Kind::Standard | Kind::Subtle => c.text,
        };

        let front = self.icon.map(|icon| {
            let sized = icon.size(px(match () {
                () if self.small => 14.,
                () if self.in_toolbar => 18.,
                () => 16.,
            }));
            // A heart that somebody gave is red everywhere.
            if icon == Icon::Loved { sized.painted() } else { sized }
        });
        let hint_color =
            if self.kind == Kind::Primary && !self.disabled { c.on_accent.opacity(0.75) } else { c.text_tertiary };
        let hint = self
            .hint
            .map(|hint| div().text_caption(&style).text_color(hint_color).font_weight(FontWeight::NORMAL).child(hint));
        let arrow = self.leads_to_menu.then(|| Icon::ChevronDown.size(px(12.)).plain().text_color(c.text_tertiary));
        let folds = self.is_open.map(|is_open| fold_arrow(is_open, px(if only_icon { 16. } else { 12. }), cx));
        let words = div().flex().items_center().gap(px(7.));
        let words = words
            .children(front)
            .children(self.label)
            .children(self.count)
            .children(hint)
            .children(arrow)
            .children(folds);
        // The ring takes the place of the words, so that the button keeps its size.
        let words = match self.busy {
            true => words.late("makes-room", |this, t| this.opacity(1. - t)).into_any_element(),
            false => words.into_any_element(),
        };
        let ring = self.busy.then(|| {
            let ring = progress_ring_on("busy", px(16.), text);
            div().absolute().inset_0().flex().items_center().justify_center().child(ring)
        });

        let needs = self.needs.clone().filter(|_| !self.busy).map(|what| (self.id.clone(), what));
        let focus = (!self.disabled).then(|| KeyboardFocus::of(&self.id, window, cx));
        let [rest, lit] = surfaces(self.kind, self.disabled, &style.colors);
        let lit = if quiet { rest } else { lit };
        let pressed = match self.kind {
            Kind::Primary => c.accent_pressed,
            Kind::Danger => stronger(c.critical_control, 1.6),
            _ => c.control_pressed,
        };

        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(name)
            // Who points at it sees the same beside it.
            .when_some(self.needs.clone().or(self.explained.clone()), |this, words| this.aria_description(words))
            .aria_disabled(self.disabled)
            .when_some(self.is_open, |this, is_open| this.aria_expanded(is_open))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(height)
            .when(is_round, |this| this.w(height))
            .when(!is_round, |this| {
                this.px(if self.large {
                    px(22.)
                } else if self.small {
                    Self::SMALL_EDGE
                } else if is_on_bar {
                    px(16.)
                } else {
                    Self::EDGE
                })
            })
            .when(self.wide, |this| this.w_full())
            .rounded(radius)
            .text_body(&style)
            .when(self.small, |this| this.letters(style.metrics.caption))
            .text_color(text)
            .font_weight(FontWeight::MEDIUM)
            .when_some(focus.as_ref(), |this, focus| {
                this.track_focus(&focus.handle.clone().tab_stop(!self.without_tab))
            })
            .lights(self.held, [rest, lit])
            .when(!quiet, |this| {
                this.active(|this| this.bg(pressed)).when_some(self.on_click, |this, on_click| {
                    this.on_click(move |event, window, cx| on_click(event, window, cx))
                })
            })
            .when_some(needs, |this, (id, what)| asks(this, id, what, window, cx))
            .child(words)
            .children(ring)
            .children(focus.as_ref().and_then(|focus| focus.ring(radius, &style)))
            // While its menu is open, that says it.
            .when_some(tip.filter(|_| !self.held), |this, tip| {
                this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .into_any_element()
    }
}

/// How long a button says what it needs.
const SAYS_FOR: Duration = Duration::from_secs(4);

/// A button that can't be clicked yet, see [`Button::needs`]. It says what is missing above itself to whoever clicks it.
fn asks(button: Stateful<Div>, id: ElementId, what: SharedString, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let says = window.use_keyed_state(ElementId::from((id, "needs")), cx, |_, _| None::<Task<()>>);
    let words = says.read(cx).is_some().then(|| {
        let words = floats().px(px(12.)).py(px(7.)).max_w(px(280.)).text_body(&cx.style()).child(what.clone());
        // It grows out of the button.
        let words = words.pops_out_of(Opener::beside(point(0.5, 1.)), "says");
        let words = anchored().anchor(Anchor::BottomCenter).snap_to_window_with_margin(MARGIN).child(words);
        // The button can be in something that floats itself.
        let words = foremost(words, gpui_kit::base::TOP_PRIORITY + 1);
        div().absolute().top(px(-8.)).left(relative(0.5)).child(words)
    });
    button
        // Nothing gives way under the pointer.
        .active(|this| this)
        .on_click(move |_, _, cx| {
            says.update(cx, |says, cx| {
                *says = Some(cx.spawn(async move |says, cx| {
                    cx.background_executor().timer(SAYS_FOR).await;
                    let _ = says.update(cx, |says, cx| {
                        *says = None;
                        cx.notify();
                    });
                }));
                cx.notify();
            });
        })
        .children(words)
}

fn stronger(ground: Hsla, times: f32) -> Hsla {
    ground.alpha(ground.a * times)
}

fn surfaces(kind: Kind, is_disabled: bool, c: &Colors) -> [Surface; 2] {
    let none = transparent_black();
    if is_disabled {
        return [(if kind == Kind::Subtle { none } else { c.control_disabled }, none); 2];
    }
    match kind {
        Kind::Primary => [(c.accent_ground, none), (c.accent_hover, none)],
        Kind::Standard => [(c.control, none), (c.control_hover, none)],
        Kind::Subtle => [(none, none), (c.subtle_hover, none)],
        Kind::Danger => [(c.critical_control, none), (stronger(c.critical_control, 1.25), none)],
    }
}

/// Text that does something when clicked.
#[derive(IntoElement)]
pub struct Link {
    id: ElementId,
    label: SharedString,
    on_click: OnClick,
    in_text: bool,
    comes_last: bool,
    /// What it opened is still there.
    held: bool,
}

impl Link {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on_click: Rc::new(on_click),
            in_text: false,
            comes_last: false,
            held: false,
        }
    }

    /// One that opens a flyout, which takes care of the click.
    pub fn opens(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self::new(id, label, |_, _, _| {})
    }

    /// Stands for a name among other words, which can be too long for its place and goes on in the next line.
    pub fn in_text(mut self) -> Self {
        self.in_text = true;
        self
    }

    /// For one between two fields that somebody fills in one after the other. Tab goes from the first field to the second,
    /// and gets to the link at the end.
    pub fn comes_last(mut self) -> Self {
        self.comes_last = true;
        self
    }
}

impl Selectable for Link {
    fn selected(mut self, selected: bool) -> Self {
        self.held = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.held
    }
}

impl RenderOnce for Link {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let handle = focus.handle.clone().tab_index(if self.comes_last { 1 } else { 0 });
        let on_click = self.on_click;
        div()
            .id(self.id)
            .role(Role::Link)
            .aria_label(self.label.clone())
            .relative()
            .map(|this| if self.in_text { this.min_w_0() } else { this.flex_none() })
            .px(px(6.))
            .py(px(3.))
            .mx(px(-6.))
            .when(self.in_text, |this| this.my(px(-3.)))
            .rounded(style.metrics.control_radius)
            .text_body(&style)
            .text_color(style.colors.accent_text)
            .cursor_pointer()
            .track_focus(&handle)
            .when(self.held, |this| this.bg(style.colors.subtle_pressed))
            .when(!self.held, |this| this.hover(|this| this.bg(style.colors.subtle_hover)))
            .active(|this| this.bg(style.colors.subtle_pressed))
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .child(self.label)
            .children(focus.ring(style.metrics.control_radius, &style))
    }
}

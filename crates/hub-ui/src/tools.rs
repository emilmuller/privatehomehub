//! What people do on a [`Toolbar`](crate::Toolbar): buttons, menus and views that float on glass over the page. Where
//! there is no room for all of them, their words go and their icons stay.

use std::any::Any;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Div, ElementId, Font, FontWeight, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, SharedString, Size, Style as Layout, TextRun, Window, div, px, relative, size,
};

use crate::{
    ActiveStyle, OnGlass, Style,
    button::Button,
    choose::{Menu, Segmented},
    field::Field,
    flyout::Flyout,
    glass::capsule,
    motion::Appears,
};

/// Between the tools on a bar.
pub(crate) const GAP: Pixels = px(8.);
/// Between those that share one ground.
const IN_GROUP: Pixels = px(1.);
/// A field to search in is no narrower than this, so that what it says can be read. With less room it is a button.
const LEAST_TO_SEARCH: Pixels = px(196.);
/// The line between the parts of a group.
const LINE: Pixels = px(1.);

/// How something is on a bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Look {
    /// It shares its ground with others.
    pub in_group: bool,
    /// Whether it is only an icon, because there is no room for its words. Nothing where nobody knows how much room there
    /// is.
    pub folded: Option<bool>,
}

/// Something that people do on a [`Toolbar`](crate::Toolbar).
pub(crate) struct Tool {
    draw: Box<dyn FnOnce(Look) -> AnyElement>,
    /// Whether it stands on a ground that the toolbar gives it. Something with a color of its own does not.
    is_on_ground: bool,
    /// Only an icon. Those next to each other share one ground, so that few shapes stand on the bar.
    is_quiet: bool,
    id: Option<ElementId>,
    has: Has,
    /// See [`Look::folded`].
    folded: Option<bool>,
    /// How wide it is as it is, and folded, once [`fit`] has looked.
    takes: [Pixels; 2],
}

/// What a tool has that can go where there is no room.
enum Has {
    /// The words beside an icon.
    Words(Button),
    /// The names of all views, instead of which one button says the picked one.
    Views(Segmented),
    /// A field to search in, instead of which there is a button that leads to it. It would like to be this wide.
    Search(Field, Pixels),
    /// [`Tools`] that share one ground.
    Several(Vec<Tool>),
    Nothing,
}

impl Tool {
    pub fn new<T: IntoElement + 'static>(mut tool: T) -> Self {
        let it: &mut dyn Any = &mut tool;
        let several = it.downcast_mut::<Tools>().map(|tools| std::mem::take(&mut tools.0));
        let it: &dyn Any = &tool;
        let (button, menu) = (it.downcast_ref::<Button>(), it.downcast_ref::<Menu>());
        let (views, flyout) = (it.downcast_ref::<Segmented>(), it.downcast_ref::<Flyout>());
        let opener = button.or(menu.and_then(Menu::button));
        let is_colored = opener.is_some_and(Button::is_colored);
        let id = button.map(Button::id).or(menu.map(Menu::id)).or(views.map(Segmented::id)).cloned();
        let has = match (opener.or(flyout.and_then(Flyout::button)), views, several) {
            (Some(button), ..) => Has::Words(button.clone()),
            (_, Some(views), _) => Has::Views(views.clone()),
            (.., Some(tools)) => Has::Several(tools),
            _ => Has::Nothing,
        };
        let (is_quiet, is_on_ground) = (opener.is_some_and(Button::is_quiet), !is_colored && id.is_some());
        let draw = |mut tool: T, look| {
            let it: &mut dyn Any = &mut tool;
            if let Some(button) = it.downcast_mut::<Button>() {
                button.put_in_toolbar(look);
            } else if let Some(menu) = it.downcast_mut::<Menu>() {
                menu.put_in_toolbar(look);
            } else if let Some(views) = it.downcast_mut::<Segmented>() {
                views.put_in_toolbar(look);
            } else if let Some(flyout) = it.downcast_mut::<Flyout>() {
                flyout.put_in_toolbar(look);
            }
            tool.into_any_element()
        };
        let draw = Box::new(move |look| draw(tool, look));
        Self { draw, is_on_ground, is_quiet, id, has, folded: None, takes: Default::default() }
    }

    /// A field that would like to be `width` wide. It gets narrower before the title does, and then it is a button.
    pub fn search(field: Field, width: Pixels) -> Self {
        let id = Some("search".into());
        Self { id, has: Has::Search(field, width), ..Self::new(div()) }
    }

    /// The field that is only a button now.
    pub fn folded_search(&self) -> Option<&Field> {
        match &self.has {
            Has::Search(field, _) if self.folded == Some(true) => Some(field),
            _ => None,
        }
    }

    /// See [`Tool::is_on_ground`].
    fn has_ground(&self) -> bool {
        self.is_on_ground || self.folded_search().is_some()
    }

    fn draw(self, look: Look) -> AnyElement {
        match self.has {
            Has::Several(tools) => Tools(tools).into_any_element(),
            Has::Search(field, _) if look.folded == Some(true) => {
                let mut button = field.behind_button();
                button.put_in_toolbar(look);
                button.into_any_element()
            }
            Has::Search(field, _) => field.into_any_element(),
            _ => (self.draw)(look),
        }
    }

    /// What the ground of a group is called that begins with this.
    fn ground(&self) -> Option<ElementId> {
        let is_field = matches!(self.has, Has::Search(..)) && !self.has_ground();
        self.id.clone().filter(|_| !is_field).map(|id| (id, "ground").into())
    }

    fn is_icon(&self) -> bool {
        let is_folded = self.folded == Some(true) && self.is_on_ground;
        let is_bare = is_folded && matches!(&self.has, Has::Words(button) if button.can_fold());
        self.is_quiet || is_bare || self.folded_search().is_some()
    }

    /// Finds out how wide it is, for which it can be necessary to draw it already.
    fn measure(&mut self, window: &mut Window, cx: &mut App) {
        self.folded = Some(false);
        let looks = [false, true].map(|folded| Look { in_group: self.is_on_ground, folded: Some(folded) });
        self.takes = match &mut self.has {
            Has::Search(..) => [LEAST_TO_SEARCH, cx.style().metrics.tool_height],
            Has::Several(tools) => {
                tools.iter_mut().for_each(|tool| tool.measure(window, cx));
                Default::default()
            }
            Has::Words(button) if button.is_only_icon() => [cx.style().metrics.tool_height; 2],
            Has::Words(button) => looks.map(|look| {
                let mut button = button.clone();
                button.put_in_toolbar(look);
                width_of(&mut button.only_drawn().into_any_element(), window, cx)
            }),
            Has::Views(views) => looks.map(|look| {
                let mut views = views.clone();
                views.put_in_toolbar(look);
                width_of(&mut views.into_any_element(), window, cx)
            }),
            Has::Nothing => {
                let draw = std::mem::replace(&mut self.draw, Box::new(|_| div().into_any_element()));
                let drawn = Drawn::new(draw(looks[0]), window, cx);
                let width = drawn.width();
                self.draw = Box::new(|_| drawn.into_any_element());
                [width; 2]
            }
        };
    }

    fn takes(&self) -> Pixels {
        match &self.has {
            Has::Several(tools) if share_ground(tools) => {
                let between = (LINE + IN_GROUP * 2.) * tools.len().saturating_sub(1) as f32;
                tools.iter().map(Tool::takes).sum::<Pixels>() + between
            }
            Has::Several(tools) => takes(tools) - GAP,
            _ => self.takes[usize::from(self.folded == Some(true))],
        }
    }

    /// Folds what `goes`.
    fn fold(&mut self, goes: fn(&Has) -> bool) {
        if let Has::Several(tools) = &mut self.has {
            tools.iter_mut().for_each(|tool| tool.fold(goes));
        } else if goes(&self.has) {
            self.folded = Some(true);
        }
    }
}

/// Folds as many of these as it takes for all of them to be no wider than `room`. Whatever only says what an icon shows as
/// well goes first, then the field to search in, then the names of the views, and the main action last. Returns how wide
/// they are then.
pub(crate) fn fit(mut parts: [&mut Vec<Tool>; 3], room: Pixels, window: &mut Window, cx: &mut App) -> Pixels {
    parts.iter_mut().flat_map(|tools| tools.iter_mut()).for_each(|tool| tool.measure(window, cx));
    let steps: [fn(&Has) -> bool; 4] = [
        |has| matches!(has, Has::Words(button) if !button.is_colored()),
        |has| matches!(has, Has::Search(..)),
        |has| matches!(has, Has::Views(_)),
        |has| matches!(has, Has::Words(button) if button.is_colored()),
    ];
    let mut wide = parts.iter().map(|tools| takes(tools)).sum::<Pixels>();
    for goes in steps {
        if wide <= room {
            break;
        }
        parts.iter_mut().flat_map(|tools| tools.iter_mut()).for_each(|tool| tool.fold(goes));
        wide = parts.iter().map(|tools| takes(tools)).sum();
    }
    if wide > room {
        eprintln!("BAR over {:?} at {:?}", wide - room, window.viewport_size()); // TEMPORARY
    }
    wide
}

/// Whether all of these stand on the same piece of glass.
fn share_ground(tools: &[Tool]) -> bool {
    !tools.is_empty() && tools.iter().all(Tool::has_ground)
}

/// How wide these are together, with the gap before each group.
fn takes(tools: &[Tool]) -> Pixels {
    let mut in_group = false;
    let widths = tools.iter().map(|tool| {
        let gap = if in_group && tool.is_icon() { IN_GROUP } else { GAP };
        in_group = tool.is_icon();
        gap + tool.takes()
    });
    widths.sum()
}

/// What the tools of a group float on: a round piece of glass over the page. `is_parted` puts a line between them, for
/// steps back and forward.
fn group(tools: Vec<Tool>, is_parted: bool, style: &Style) -> Div {
    let height = style.metrics.tool_height;
    let id = tools[0].ground().unwrap_or_else(|| "ground".into());
    let mut drawn = Vec::new();
    for tool in tools {
        if is_parted && !drawn.is_empty() {
            drawn.push(div().flex_none().w(LINE).h(px(16.)).bg(style.colors.divider).into_any_element());
        }
        let look = Look { in_group: true, folded: tool.folded };
        drawn.push(tool.draw(look));
    }
    let ground = div().relative().flex().flex_none().items_center().h(height).rounded(height / 2.);
    let tools = div().relative().flex().items_center().gap(IN_GROUP).children(drawn);
    div().flex_none().child(ground.on_glass(capsule(height / 2.)).child(tools).swells(id))
}

/// Tools in their order. Icons next to each other are a group, and everything else has a ground of its own.
pub(crate) fn tools(tools: Vec<Tool>, cx: &App) -> Vec<Div> {
    let style = cx.style();
    let mut groups: Vec<(bool, Vec<Tool>)> = Vec::new();
    for tool in tools {
        match groups.last_mut() {
            Some((true, group)) if tool.is_icon() => group.push(tool),
            _ => groups.push((tool.is_icon(), vec![tool])),
        }
    }
    let alone = |tools: Vec<Tool>| {
        let tools = tools.into_iter().map(|tool| {
            let (id, look) = (tool.ground(), Look { in_group: false, folded: tool.folded });
            match id {
                // A button with a color is its own piece of glass.
                Some(id) if !tool.has_ground() => tool.draw(look).swells(id).into_any_element(),
                _ => tool.draw(look),
            }
        });
        div().flex_none().children(tools)
    };
    let draw = |tools: Vec<Tool>| match tools[0].has {
        _ if share_ground(&tools) => group(tools, false, &style),
        Has::Search(_, width) => alone(tools).flex_shrink(1000.).w(width).min_w(LEAST_TO_SEARCH),
        _ => alone(tools),
    };
    groups.into_iter().map(|(_, tools)| draw(tools)).collect()
}

/// A tool inside of something else that is one, such as what opens a flyout. It leaves presses to that as well, so it
/// doesn't keep them from what is behind it like [`Tools`].
pub(crate) fn tool_in_another(tool: impl IntoElement + 'static, cx: &App) -> Div {
    div().flex().flex_none().children(tools(vec![Tool::new(tool)], cx))
}

/// The same without a ground, for a tool that something else gives one.
pub(crate) fn bare_tool(tool: impl IntoElement + 'static) -> AnyElement {
    Tool::new(tool).draw(Look { in_group: true, folded: None })
}

/// Tools that belong together and share one ground, such as those beside the title of a list, or the steps to the days
/// before and after with the word for today between them.
#[derive(IntoElement, Default)]
pub struct Tools(Vec<Tool>);

impl Tools {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tool(mut self, tool: impl IntoElement + 'static) -> Self {
        self.0.push(Tool::new(tool));
        self
    }
}

impl RenderOnce for Tools {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // Nothing of what is behind them gets a press between them.
        let row = div().flex().flex_none().items_center().gap(GAP).occlude();
        if share_ground(&self.0) {
            row.child(group(self.0, true, &cx.style()))
        } else {
            row.children(tools(self.0, cx))
        }
    }
}

/// How wide a line of these words is.
pub(crate) fn text_width(
    words: &SharedString,
    size: Pixels,
    weight: FontWeight,
    style: &Style,
    window: &Window,
) -> Pixels {
    let font = Font { weight, ..gpui_kit::font(style.text_font.clone()) };
    let run = TextRun { len: words.len(), font, color: style.colors.text, ..Default::default() };
    window.text_system().shape_line(words.clone(), size, &[run], None).width
}

fn width_of(element: &mut AnyElement, window: &mut Window, cx: &mut App) -> Pixels {
    element.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx).width
}

/// Something that was laid out already, so that others know how much room it leaves them.
pub(crate) struct Drawn {
    element: AnyElement,
    size: Size<Pixels>,
}

impl Drawn {
    pub fn new(element: impl IntoElement, window: &mut Window, cx: &mut App) -> Self {
        let mut element = element.into_any_element();
        let room = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        let size = element.layout_as_root(room, window, cx);
        Self { element, size }
    }

    pub fn width(&self) -> Pixels {
        self.size.width
    }
}

impl Element for Drawn {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let layout = Layout { size: self.size.map(Into::into), flex_shrink: 0., ..Layout::default() };
        (window.request_layout(layout, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element.prepaint_at(bounds.origin, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element.paint(window, cx);
    }
}

type InThatRoom = Box<dyn FnOnce(Pixels, &mut Window, &mut App) -> AnyElement>;

/// Fills what it is in, and is only drawn once it is known how wide that is.
pub(crate) struct InRoom(Option<InThatRoom>);

impl InRoom {
    pub fn new(draw: impl FnOnce(Pixels, &mut Window, &mut App) -> AnyElement + 'static) -> Self {
        Self(Some(Box::new(draw)))
    }
}

impl Element for InRoom {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let layout = Layout { size: size(relative(1.).into(), relative(1.).into()), ..Layout::default() };
        (window.request_layout(layout, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let mut drawn = (self.0.take()?)(bounds.size.width, window, cx);
        drawn.prepaint_as_root(bounds.origin, bounds.size.map(AvailableSpace::Definite), window, cx);
        Some(drawn)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        drawn: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(drawn) = drawn {
            drawn.paint(window, cx);
        }
    }
}

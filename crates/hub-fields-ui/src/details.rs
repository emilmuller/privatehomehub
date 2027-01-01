//! All that is known about a thing, below its other parts: what it is, who can see it, to copy with a click.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, AsyncWindowContext, ClipboardItem, Context, Div, ElementId, Entity, SharedString, Window, div, px,
};
use hub_app::{AccessChip, Account, Fact, Go, Loaded, Reference, online, open_address, seen_by_whom};
use hub_client::{
    Session,
    protocol::{
        Audience,
        tables::{ColumnKind, Field, ThingFields},
    },
};
use hub_design::is_safe_link;
use hub_ui::{ActiveStyle, Button, FormGroup, Icon, Link, Reachable, StyledText, form_block, form_clickable, smooth};
use uuid::Uuid;

use crate::form;

/// The part of a page about a thing that shows its fields. It is there right away, and what it shows comes when the hub has
/// answered.
pub struct Details {
    thing: Uuid,
    name: SharedString,
    /// Who should see what is added, as long as nobody says otherwise. Empty for only whoever adds it.
    people: Vec<Uuid>,
    /// It takes no room as long as there is nothing to show.
    is_quiet: bool,
    fields: Loaded<ThingFields>,
}

impl Details {
    pub fn new(thing: Uuid, name: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        // A field can be in any table, also in one that is only made when somebody adds the first one.
        let call = move |session: Session| async move { session.fields(thing).await };
        Loaded::follow_closely(cx, &["entities"], |this: &mut Self| &mut this.fields, call, |_| true);
        Self { thing, name: name.into(), people: Vec::new(), is_quiet: false, fields: Loaded::Loading }
    }

    /// Where a part without anything in it would only be in the way, see [`first`](Self::first).
    pub fn quiet(mut self) -> Self {
        self.is_quiet = true;
        self
    }

    /// Whether there is nothing to show, or nobody knows yet.
    pub fn is_empty(&self) -> bool {
        self.fields.ready().is_none_or(|fields| fields.fields.is_empty())
    }

    /// The way to add the first one, for a page that shows nothing else as long as there is none. Nothing until the hub
    /// has said so.
    pub fn first(this: &Entity<Self>, cx: &App) -> Option<Link> {
        let has_none = this.read(cx).fields.ready().is_some_and(|fields| fields.fields.is_empty());
        has_none.then(|| Self::add(this))
    }

    fn add(this: &Entity<Self>) -> Link {
        let this = this.clone();
        Link::new("add-detail", "Add detail", move |_, window, cx| {
            let details = this.read(cx);
            let thing = (details.thing, details.name.clone());
            form::add(thing, details.others(), details.people.clone(), window, cx);
        })
    }

    /// Whether there is a field with this title.
    pub fn has(&self, title: &str) -> bool {
        let title = title.to_lowercase();
        self.fields.ready().is_some_and(|all| all.fields.iter().any(|one| one.column.title.to_lowercase() == title))
    }

    /// What it is called now, and who looks after it, such as the parents of a child.
    pub fn tell(&mut self, name: impl Into<SharedString>, people: &[Uuid]) {
        (self.name, self.people) = (name.into(), people.to_vec());
    }

    fn others(&self) -> Vec<String> {
        self.fields.ready().map(|fields| fields.others.clone()).unwrap_or_default()
    }

    fn line(&self, at: usize, field: &Field, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let value = SharedString::from(field.is.reads().to_owned());
        let title = SharedString::from(field.column.title.clone());
        let id = |part: &'static str| ElementId::from((part, at));
        let edited = field.clone();
        let edit = cx.listener(move |this, _, window, cx| {
            form::edit(this.thing, edited.clone(), this.others(), window, cx);
        });
        let chip = AccessChip::of(id("access"), field.of, seen_by_whom(field.of, cx), [Fact::in_the_database()]);
        let name = div()
            .flex()
            .gap(px(6.))
            .text_caption(&style)
            .text_color(c.text_secondary)
            .child(div().min_w_0().truncate().child(title.clone()))
            .child(chip.plain());
        let copied = value.clone();
        let copy = Button::icon_only(id("copy"), Icon::Copy, "Copy")
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string())));
        let open = leads_to(field, cx)
            .map(|go| Button::icon_only(id("open"), Icon::Apart, "Open").on_click(move |_, window, cx| go(window, cx)));
        let row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .id(id("field"))
                    .flex_1()
                    .min_w_0()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(style.metrics.control_radius)
                    .hover(|this| this.bg(c.subtle_hover))
                    .active(|this| this.bg(c.subtle_pressed))
                    .as_button(format!("Edit {title}"), cx)
                    .on_click(edit)
                    .child(name)
                    .child(div().text_body(&style).child(value)),
            )
            .children(open)
            .child(copy);
        form_clickable(row).into_any_element()
    }
}

/// Asks for a new field, for a menu of something that shows no [`Details`] as long as there are none.
pub fn add_to(thing: Uuid, name: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    let (name, session) = (name.into(), Account::session(cx));
    let known = online(cx, async move { session.fields(thing).await });
    let ask = async move |cx: &mut AsyncWindowContext| {
        // Without an answer, there is simply nothing to choose from.
        let others = known.await.map(|known| known.others).unwrap_or_default();
        let _ = cx.update(|window, cx| form::add((thing, name), others, Vec::new(), window, cx));
    };
    window.spawn(cx, ask).detach();
}

/// Opens what a field leads to: another thing at home, a page on the web, or a program for writing to somebody or calling
/// them.
fn leads_to(field: &Field, cx: &App) -> Option<Go> {
    let is = field.is.is.as_deref()?.trim();
    if field.column.kind == ColumnKind::Thing {
        let id = is.parse().ok()?;
        let (source, kind) = ("home".into(), "person".into());
        return Reference { source, id, kind, part: None, at: None, audience: Audience::Home, spot: None }.way(cx);
    }
    let address = address_in(is)?;
    Some(std::rc::Rc::new(move |_: &mut Window, cx: &mut App| open_address(&address, cx)))
}

/// The address that this is, if it is nothing else.
fn address_in(is: &str) -> Option<String> {
    if is.contains(char::is_whitespace) {
        return None;
    }
    if is_safe_link(is) {
        return Some(is.to_owned());
    }
    let is_site = is.starts_with("www.") && is.split('.').filter(|part| !part.is_empty()).count() > 2;
    let is_mail = is.split_once('@').is_some_and(|(name, home)| {
        !name.is_empty()
            && !home.contains('@')
            && home.split_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
    });
    let address = match () {
        () if is_site => format!("https://{is}"),
        () if is_mail => format!("mailto:{is}"),
        () => return None,
    };
    is_safe_link(&address).then_some(address)
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let Some(all) = self.fields.ready().filter(|all| !self.is_quiet || !all.fields.is_empty()) else {
            return smooth("details");
        };
        let lines: Vec<AnyElement> =
            all.fields.iter().enumerate().map(|(at, field)| self.line(at, field, cx)).collect();
        let group = FormGroup::new().title("Details").aside(Self::add(&cx.entity()));
        let group = if lines.is_empty() {
            let words = "Anything worth looking up later. You choose who can see each detail.";
            let words: Div = form_block().text_body(&style).text_color(style.colors.text_secondary).child(words);
            group.child(words)
        } else {
            group.children(lines)
        };
        smooth("details").child(group)
    }
}

#[cfg(test)]
mod tests {
    use super::address_in;

    #[test]
    fn only_what_is_nothing_but_an_address_opens() {
        for (is, address) in [
            ("https://example.com/a", "https://example.com/a"),
            ("www.example.com", "https://www.example.com"),
            ("kari@example.com", "mailto:kari@example.com"),
        ] {
            assert_eq!(address_in(is).as_deref(), Some(address));
        }
        for is in ["AB 12345", "see https://example.com", "@kari", "kari@home", "file:///C:/a.exe", "42", "www."] {
            assert_eq!(address_in(is), None, "{is}");
        }
    }
}

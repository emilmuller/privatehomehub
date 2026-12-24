//! Who sees a post: always everybody at home, and other homes if somebody says so.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Entity, Role, Window, div, px};
use hub_app::{Loaded, keep};
use hub_client::protocol::homes::{HOMES, HomeState, Homes, OtherHome};
use hub_ui::{ActiveStyle, Icon, StyledText};
use uuid::Uuid;

/// The homes that are connected with this one. All posts share this.
pub struct Friends(Loaded<Homes>);

impl Friends {
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            Loaded::follow(cx, &[HOMES], |this: &mut Self| &mut this.0, |session| async move { session.homes().await });
            Self(Loaded::Loading)
        })
    }

    fn all(&self) -> &[OtherHome] {
        self.0.ready().map(|homes| homes.homes.as_slice()).unwrap_or_default()
    }

    /// Those that a post can go to.
    pub fn connected(&self) -> impl Iterator<Item = &OtherHome> {
        self.all().iter().filter(|home| !matches!(home.state, HomeState::Ended { .. }))
    }

    pub fn names(&self, homes: &[Uuid]) -> Vec<String> {
        self.all().iter().filter(|home| homes.contains(&home.id)).map(|home| home.name.clone()).collect()
    }
}

/// Everybody who sees it, in as few words as there is room for beside a time.
pub fn in_words(names: &[String]) -> String {
    match names {
        [] => "Only at home".into(),
        [one] => format!("At home and {one}"),
        [one, other] => format!("At home, {one} and {other}"),
        [one, rest @ ..] => format!("At home, {one} and {} more homes", rest.len()),
    }
}

/// Somebody who sees it or not, to press. Without `on_click` it always does.
pub fn chip(
    id: impl Into<gpui_kit::ElementId>,
    icon: Icon,
    name: String,
    is_on: bool,
    on_click: Option<impl Fn(&mut Window, &mut App) + 'static>,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let is_fixed = on_click.is_none();
    div()
        .id(id)
        .role(if is_fixed { Role::Label } else { Role::CheckBox })
        .aria_label(name.clone())
        .aria_selected(is_on)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(30.))
        .max_w(px(220.))
        .pl(px(9.))
        .pr(px(12.))
        .rounded_full()
        .border_1()
        .text_body(&style)
        .map(|this| match is_on {
            true => this.bg(c.selected).border_color(c.selected_border).text_color(c.accent_text),
            false => this.border_color(c.control_border).text_color(c.text_secondary),
        })
        .when_some(on_click, |this, on_click| {
            this.cursor_pointer()
                .hover(|this| if is_on { this.opacity(0.88) } else { this.bg(c.subtle_hover) })
                .active(|this| this.opacity(0.75))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_click(window, cx);
                })
        })
        // The tick takes the place of the icon, so the chip stays as wide as it is.
        .child(if is_on && !is_fixed { Icon::Check } else { icon }.size(px(14.)).plain().text_color(match is_on {
            true => c.accent_text,
            false => c.text_secondary,
        }))
        .child(div().min_w_0().truncate().child(name))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_homes_are_counted() {
        let names = |names: &[&str]| in_words(&names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>());
        assert_eq!(names(&[]), "Only at home");
        assert_eq!(names(&["The Hansens"]), "At home and The Hansens");
        assert_eq!(names(&["The Hansens", "Grandma", "Eva"]), "At home, The Hansens and 2 more homes");
    }
}

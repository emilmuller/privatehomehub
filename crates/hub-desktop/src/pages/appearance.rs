use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window, div, px};
use hub_app::Section;
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{ActiveStyle, Appearance, Card, Icon, Segmented, page, row};

use crate::look;

pub const APPEARANCE: Section =
    Section::new("appearance", "Appearance", Icon::Moon, |_, cx| cx.new(Looks::new).into()).setting();

const LOOKS: [Appearance; 4] = [Appearance::System, Appearance::Sky, Appearance::Light, Appearance::Dark];
const NAMES: [&str; 4] = ["System", "Sunset to sunrise", "Light", "Dark"];

/// Light or dark, and the photo on Home. Everybody chooses that for themselves.
struct Looks {
    photo: Entity<PhotoOfTheDay>,
}

impl Looks {
    fn new(cx: &mut Context<Self>) -> Self {
        let photo = cx.new(PhotoOfTheDay::new);
        cx.observe(&photo, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<Appearance>(|_, cx| cx.notify()).detach();
        Self { photo }
    }
}

impl Render for Looks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const PHOTO: [(Icon, &str, &str); 2] = [
            (Icon::Photos, "Photo on Home", "Private photos aren't used unless you select them."),
            (Icon::Clock, "Change photo", "To skip a photo, select “Not this one” on it."),
        ];
        let secondary = cx.style().colors.text_secondary;
        let front = |icon: Icon| icon.size(px(24.)).text_color(secondary);
        let current = *cx.global::<Appearance>();
        let words = match current {
            Appearance::System => "Follows your system setting.",
            Appearance::Sky => "Light during the day, dark after sunset.",
            Appearance::Light => "Always light.",
            Appearance::Dark => "Always dark.",
        };
        let selected = LOOKS.iter().position(|look| *look == current).unwrap_or(0);
        let pick = Segmented::new("look", &NAMES, selected, |index, _, cx| look::set_appearance(LOOKS[index], cx));
        let theme = row(front(Icon::Moon), "Theme", words, vec![pick.into_any_element()], true, cx);
        let choices = PhotoOfTheDay::choices(&self.photo, cx).into_iter().zip(PHOTO).enumerate();
        let mut photo = Card::new().flush();
        for (index, (choice, (icon, title, words))) in choices {
            photo = photo.child(row(front(icon), title, words, vec![choice], index == 0, cx));
        }
        let body = div().flex().flex_col().gap(px(16.)).child(Card::new().flush().child(theme)).child(photo);
        page("appearance", "Appearance", "Theme and the photo on Home. Only you see these changes.", body, cx)
    }
}

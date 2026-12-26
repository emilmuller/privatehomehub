//! One photo in what the AI has designed.

use std::{cell::Cell, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, Context, Corners, Entity, Pixels, Role, Window, canvas, div, px};
use hub_app::Loaded;
use hub_client::{
    Session,
    protocol::{File, design::Photo},
};
use hub_elements_ui::Live;
use hub_ui::{ActiveStyle, Icon};

use crate::{
    cover::{follow, photo, whole},
    files::{as_photo, open_from_anywhere},
    pictures::Pictures,
};

/// From this width on, the small preview is not sharp enough.
const LARGE: Pixels = px(300.);

struct Designed {
    photo: Photo,
    corners: Corners<Pixels>,
    opens: bool,
    file: Loaded<File>,
    pictures: Entity<Pictures>,
    width: Rc<Cell<Pixels>>,
}

/// Fills its place with a photo. The hub only gives it to people who may see it.
pub fn designed_photo(
    photo: &Photo,
    corners: Corners<Pixels>,
    opens: bool,
    _: &mut Window,
    cx: &mut Context<Live>,
) -> AnyView {
    let photo = photo.clone();
    Live::with(cx, |cx| {
        let id = photo.id;
        let fetch = move |session: Session| async move { session.file(id).await };
        Loaded::follow(cx, &["files"], |this: &mut Designed| &mut this.file, fetch);
        let pictures = follow(cx);
        Designed { photo, corners, opens, file: Loaded::Loading, pictures, width: Rc::default() }
    })
}

impl Render for Designed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let place = div().absolute().inset_0();
        let file = self.file.ready().filter(|file| file.trashed_at.is_none());
        let Some((file, it)) = file.and_then(|file| Some((file.clone(), as_photo(file)?))) else {
            let c = &style.colors;
            let is_gone = !matches!(self.file, Loaded::Loading);
            let Corners { top_left, top_right, bottom_right, bottom_left } = self.corners;
            let place = place.bg(c.subtle_hover).flex().items_center().justify_center();
            let place = place.rounded_tl(top_left).rounded_tr(top_right).rounded_br(bottom_right);
            let sign = is_gone.then(|| Icon::Photos.size(px(20.)).text_color(c.text_tertiary));
            return place.rounded_bl(bottom_left).children(sign).into_any_element();
        };
        let picture = if self.photo.whole {
            whole(&it, false, self.corners, &self.pictures, window, cx)
        } else {
            photo(&it, self.width.get() > LARGE, self.corners, 1., &self.pictures, window, cx)
        };
        let (width, this) = (self.width.clone(), cx.weak_entity());
        let measure = canvas(
            move |bounds, window, _| {
                let before = width.replace(bounds.size.width);
                if (before > LARGE) != (bounds.size.width > LARGE) {
                    window.on_next_frame(move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, (), _, _| {},
        );
        let place = place.child(measure.absolute().inset_0()).child(picture);
        if !self.opens {
            return place.into_any_element();
        }
        place
            .id("photo")
            .role(Role::Button)
            .aria_label(file.title().to_owned())
            .cursor_pointer()
            .on_click(move |_, _, cx| open_from_anywhere(&file, cx))
            .into_any_element()
    }
}

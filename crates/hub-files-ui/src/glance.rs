//! What Home shows of the photos: the newest ones.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window, div, px};
use hub_app::Loaded;
use hub_client::protocol::WallPhoto;
use hub_ui::{ActiveStyle, StyledText, motion::Rise};

use crate::{cover, pictures::Pictures};

const SHOWN: usize = 4;

pub struct Newest {
    photos: Loaded<Vec<WallPhoto>>,
    pictures: Entity<Pictures>,
}

impl Newest {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &["files"],
            |this: &mut Self| &mut this.photos,
            async |session| {
                let wall = session.wall().await?;
                Ok(wall.into_iter().filter(|photo| photo.glimpse.is_some()).take(SHOWN).collect())
            },
        );
        Self { photos: Loaded::Loading, pictures: cover::follow(cx) }
    }
}

impl Render for Newest {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(photos) = self.photos.ready().cloned() else {
            return self.photos.show(cx, |_| div().into_any_element());
        };
        if photos.is_empty() {
            let words = "Your photos, kept at home";
            return div().text_caption(&cx.style()).child(words).into_any_element();
        }
        let photos = photos.iter().enumerate().map(|(turn, photo)| {
            div()
                .relative()
                .flex_1()
                .max_w(px(96.))
                .h_full()
                .child(cover::photo(photo, false, px(9.), 1., &self.pictures, window, cx))
                .rise(("newest", turn), turn)
        });
        div().flex().gap(px(6.)).h(px(66.)).children(photos.collect::<Vec<_>>()).into_any_element()
    }
}

//! Photos and files between other things, such as the words of the AI.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, Context, Entity, FontWeight, Role, SharedString, Window, black, div, px, relative, white,
};
use hub_app::{Loaded, show, words};
use hub_client::{
    Error, Session,
    protocol::{File, FileKind, ProblemCode, WallPhoto, screens::Part},
};
use hub_elements_ui::Live;
use hub_ui::{ActiveStyle, Icon, Style, StyledText};
use uuid::Uuid;

use crate::{
    cover::{follow, photo},
    files::{as_photo, icon_of, open_from_anywhere},
    pictures::Pictures,
    viewer::Viewer,
};

/// How many photos are in view. The last one leads to the others.
const PHOTOS: usize = 9;
const FILES: usize = 12;
const GAP: f32 = 4.;

/// Draws the parts that are about photos and files.
pub fn element(part: &Part, _: &mut Window, cx: &mut Context<Live>) -> Option<AnyView> {
    let (ids, search, title, is_photos) = match part.clone() {
        Part::Photos { ids, search, title } => (ids, search, title, true),
        Part::Files { ids, search, title } => (ids, search, title, false),
        _ => return None,
    };
    Some(Live::with(cx, |cx| {
        let fetch = move |session| fetch(session, ids.clone(), search.clone());
        Loaded::follow(cx, &["files"], |this: &mut Shown| &mut this.files, fetch);
        Shown { title: title.map(Into::into), is_photos, files: Loaded::Loading, pictures: follow(cx) }
    }))
}

/// The newest photos that somebody is in.
pub fn photos_of(person: Uuid, cx: &mut App) -> Entity<Shown> {
    cx.new(|cx| {
        let fetch = move |session: Session| async move { session.photos_of(person, 0).await };
        Loaded::follow(cx, &["files"], |this: &mut Shown| &mut this.files, fetch);
        Shown { title: None, is_photos: true, files: Loaded::Loading, pictures: follow(cx) }
    })
}

pub struct Shown {
    title: Option<SharedString>,
    is_photos: bool,
    files: Loaded<Vec<File>>,
    pictures: Entity<Pictures>,
}

async fn fetch(session: Session, ids: Vec<Uuid>, search: Option<String>) -> Result<Vec<File>, Error> {
    let mut files = Vec::new();
    for id in ids {
        match session.file(id).await {
            Ok(file) if file.trashed_at.is_none() => files.push(file),
            // Deleted in the meantime, or never for whoever looks.
            Ok(_) => {}
            Err(Error::Refused(problem)) if problem.code == ProblemCode::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if let Some(words) = search {
        let found = session.search(None, &words).await?.files;
        files.extend(
            found.into_iter().filter(|found| !files.iter().any(|file| file.id == found.id)).collect::<Vec<_>>(),
        );
    }
    Ok(files)
}

/// How wide a photo is compared to its height. Very long ones are cut.
fn shape(photo: &WallPhoto) -> f32 {
    match (photo.width, photo.height) {
        (Some(width), Some(height)) if height > 0 => (width as f32 / height as f32).clamp(0.6, 2.2),
        _ => 1.,
    }
}

/// Puts photos into rows that are all about as high, without a single one left over in the last row.
fn rows(photos: &[WallPhoto]) -> Vec<usize> {
    let count = photos.len();
    let in_a_row = if count <= 4 { 2 } else { 3 };
    let rows = if count <= 3 { usize::from(count > 0) } else { count.div_ceil(in_a_row) };
    (0..rows).map(|row| count / rows + usize::from(row < count % rows)).collect()
}

impl Shown {
    fn photos(&self, photos: Vec<WallPhoto>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let photos = Arc::new(photos);
        let shown = photos.len().min(PHOTOS);
        let more = photos.len() - shown;
        let mut index = 0;
        let mut lines = Vec::new();
        for count in rows(&photos[..shown]) {
            let row = &photos[index..index + count];
            let width: f32 = row.iter().map(shape).sum();
            // As high as the photos of a row want it, but one alone is not larger than it has to be.
            let mut cells = Vec::new();
            for it in row {
                let (at, all) = (index, photos.clone());
                let is_last = more > 0 && at + 1 == shown;
                let words = format!("Photo, {}", words::ago(it.taken_at));
                let cell = div()
                    .id(("photo", at))
                    .role(Role::Button)
                    .aria_label(words)
                    .relative()
                    .h_full()
                    .flex_basis(px(0.))
                    .flex_grow(shape(it))
                    .min_w_0()
                    .rounded(px(10.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(style.colors.subtle_hover)
                    .on_click(move |_, _, cx| {
                        if let Some(thing) = Viewer::apart(all.clone(), at, Vec::new()) {
                            show(thing, cx);
                        }
                    })
                    .child(photo(it, count < 3, px(10.), 1., &self.pictures, window, cx))
                    .when(it.video && !is_last, |this| {
                        this.child(
                            div()
                                .absolute()
                                .left(px(8.))
                                .bottom(px(8.))
                                .p(px(5.))
                                .rounded_full()
                                .bg(black().opacity(0.5))
                                .child(Icon::Video.size(px(14.)).text_color(white())),
                        )
                    })
                    .when(is_last, |this| {
                        this.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(10.))
                                .bg(black().opacity(0.5))
                                .text_color(white())
                                .child(div().heading(&style, px(24.)).text_color(white()).child(format!("+{more}"))),
                        )
                    });
                cells.push(cell);
                index += 1;
            }
            let alone = photos.len() == 1;
            let line = div().flex().gap(px(GAP)).children(cells);
            lines.push(match alone {
                true => line.h(px(320.)).w(px(320. * width)).max_w_full(),
                false => line.w_full().aspect_ratio(width.max(2.4)),
            });
        }
        div().flex().flex_col().gap(px(GAP)).children(lines).into_any_element()
    }

    fn lines(&self, files: &[File], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let left = files.len().saturating_sub(FILES);
        let lines = files.iter().take(FILES).enumerate().map(|(index, file)| {
            let hover = c.subtle_hover;
            let picture = as_photo(file).filter(|_| file.has_preview).map(|it| {
                let picture = photo(&it, false, px(8.), 1., &self.pictures, window, cx);
                div().relative().flex_none().size(px(36.)).child(picture).into_any_element()
            });
            let note = match file.kind {
                FileKind::Folder => "Folder".to_owned(),
                _ => words::size(file.size as i64),
            };
            let sign = || {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(36.))
                    .rounded(px(8.))
                    .bg(c.subtle_hover)
                    .child(icon_of(file).size(px(20.)).text_color(c.text_secondary))
                    .into_any_element()
            };
            let to_open = file.clone();
            div()
                .id(("file", index))
                .role(Role::Button)
                .aria_label(file.name.clone())
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(10.))
                .py(px(7.))
                .rounded(style.metrics.control_radius)
                .cursor_pointer()
                .hover(move |this| this.bg(hover))
                .on_click(move |_, _, cx| open_from_anywhere(&to_open, cx))
                .child(picture.unwrap_or_else(sign))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div().truncate().text_body(&style).font_weight(FontWeight::MEDIUM).child(file.name.clone()),
                        )
                        .child(div().text_caption(&style).child(format!("{note} · {}", words::ago(file.added_at)))),
                )
                .into_any_element()
        });
        let mut lines: Vec<AnyElement> = lines.collect();
        if left > 0 {
            let more = format!("and {left} more");
            lines.push(div().px(px(10.)).py(px(6.)).text_caption(&style).child(more).into_any_element());
        }
        div().flex().flex_col().p(px(6.)).children(lines).into_any_element()
    }
}

fn nothing(is_photos: bool, style: &Style) -> AnyElement {
    // As far in as the photos or the lines would be.
    let (icon, words, inset) = match is_photos {
        true => (Icon::Photos, "No photos yet", px(0.)),
        false => (Icon::File, "No files to show", px(16.)),
    };
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .p(inset)
        .text_body(style)
        .text_color(style.colors.text_secondary)
        .child(icon.size(px(18.)))
        .child(words)
        .into_any_element()
}

impl Render for Shown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let shown = match self.files.ready().cloned() {
            None => self.files.show(cx, |_| div().into_any_element()),
            Some(files) => {
                let photos: Vec<WallPhoto> = files.iter().filter_map(as_photo).collect();
                match self.is_photos {
                    true if !photos.is_empty() => self.photos(photos, window, cx),
                    false if !files.is_empty() => self.lines(&files, window, cx),
                    is_photos => nothing(is_photos, &style),
                }
            }
        };
        let title = self.title.clone().map(|title| {
            let inset = if self.is_photos { 0. } else { 16. };
            div().px(px(inset)).when(!self.is_photos, |this| this.pt(px(12.))).text_strong(&style).child(title)
        });
        div().w_full().min_w(relative(0.)).flex().flex_col().gap(px(8.)).children(title).child(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_photo_is_left_alone() {
        let photo = WallPhoto {
            id: Uuid::nil(),
            space: hub_client::protocol::Space::Household,
            video: false,
            seconds: None,
            width: None,
            height: None,
            taken_at: Default::default(),
            glimpse: None,
        };
        let of = |count| rows(&vec![photo.clone(); count]);
        assert!(of(0).is_empty());
        assert_eq!((of(1), of(3), of(4), of(5)), (vec![1], vec![3], vec![2, 2], vec![3, 2]));
        assert_eq!((of(7), of(9)), (vec![3, 2, 2], vec![3, 3, 3]));
    }
}

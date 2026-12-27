//! Photos and files between other things, such as the words of the AI.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, Context, Entity, FontWeight, Role, SharedString, Window, div, px, relative};
use hub_app::{Loaded, words};
use hub_client::{
    Error, Session,
    protocol::{Audience, File, FileKind, ProblemCode, WallPhoto, screens::Part},
};
use hub_elements_ui::Live;
use hub_ui::{ActiveStyle, Reachable, Style, StyledText};
use hub_views::files::date_of;
use uuid::Uuid;

use crate::{
    cover::photo,
    files::{as_photo, icon_of, open_from_anywhere},
    mosaic::{Room, open_photos},
    pictures::Pictures,
};

const FILES: usize = 12;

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
        Shown { title: title.map(Into::into), is_photos, files: Loaded::Loading, pictures: Pictures::of(cx) }
    }))
}

/// The newest photos that somebody is in.
pub fn photos_of(person: Uuid, cx: &mut App) -> Entity<Shown> {
    shown(true, move |session| async move { session.photos_of(person, 0).await }, cx)
}

/// The newest photos that can be seen by a group, or by whoever else.
pub fn photos_in(space: Audience, cx: &mut App) -> Entity<Shown> {
    shown(true, move |session| async move { session.photos(Some(space), None).await }, cx)
}

/// What lies in the files of a group, or of whoever else, the newest first.
pub fn files_in(space: Audience, cx: &mut App) -> Entity<Shown> {
    let fetch = move |session: Session| async move {
        let mut files = session.files(space, None, 0).await?;
        files.sort_by_key(|file| std::cmp::Reverse(file.added_at));
        Ok(files)
    };
    shown(false, fetch, cx)
}

fn shown<F>(is_photos: bool, fetch: impl Fn(Session) -> F + Clone + 'static, cx: &mut App) -> Entity<Shown>
where
    F: Future<Output = Result<Vec<File>, Error>> + Send + 'static,
{
    cx.new(|cx| {
        Loaded::follow(cx, &["files"], |this: &mut Shown| &mut this.files, fetch);
        Shown { title: None, is_photos, files: Loaded::Loading, pictures: Pictures::of(cx) }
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
        let found = session.search(None, &words, None).await?.files;
        files.extend(
            found.into_iter().filter(|found| !files.iter().any(|file| file.id == found.id)).collect::<Vec<_>>(),
        );
    }
    Ok(files)
}

impl Shown {
    /// Whether there is nothing to show, or not yet.
    pub fn is_empty(&self) -> bool {
        self.files.ready().is_none_or(Vec::is_empty)
    }

    /// Whether the hub has said that there is nothing.
    pub fn has_nothing(&self) -> bool {
        self.files.ready().is_some_and(Vec::is_empty)
    }

    fn lines(&self, files: &[File], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let left = files.len().saturating_sub(FILES);
        let lines = files.iter().take(FILES).enumerate().map(|(index, file)| {
            let hover = c.subtle_hover;
            let picture = as_photo(file).filter(|_| file.has_preview).map(|it| {
                let picture = photo(&it, false, px(8.), &self.pictures, window, cx);
                div().relative().flex_none().size(px(36.)).child(picture).into_any_element()
            });
            let note = match file.kind {
                _ if let Some(within) = &file.within => within.written(),
                FileKind::Folder => format!("Folder · {}", words::ago(file.added_at)),
                _ => format!("{} · {}", words::size(file.size as i64), words::ago(date_of(file))),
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
                .aria_label(file.title().to_owned())
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(10.))
                .py(px(7.))
                .rounded(style.metrics.control_radius)
                .hover(move |this| this.bg(hover))
                .reachable(cx)
                .on_click(move |_, _, cx| open_from_anywhere(&to_open, cx))
                .child(picture.unwrap_or_else(sign))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_body(&style)
                                .font_weight(FontWeight::MEDIUM)
                                .child(file.title().to_owned()),
                        )
                        .child(div().truncate().text_caption(&style).child(note)),
                )
                .into_any_element()
        });
        let mut lines: Vec<AnyElement> = lines.collect();
        if left > 0 {
            let more = format!("{left} more");
            lines.push(div().px(px(10.)).py(px(6.)).text_caption(&style).child(more).into_any_element());
        }
        div().flex().flex_col().p(px(6.)).children(lines).into_any_element()
    }
}

fn nothing(is_photos: bool, style: &Style) -> AnyElement {
    // As far in as the photos or the lines would be.
    let (words, inset) = match is_photos {
        true => ("No photos yet", px(0.)),
        false => ("No files to show", px(16.)),
    };
    div().p(inset).text_body(style).text_color(style.colors.text_secondary).child(words).into_any_element()
}

impl Render for Shown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let shown = match self.files.ready().cloned() {
            None => self.files.show(cx, |_| div().into_any_element()),
            Some(files) => {
                let photos: Vec<WallPhoto> = files.iter().filter_map(as_photo).collect();
                match self.is_photos {
                    true if !photos.is_empty() => open_photos(&photos, Room::Little, &self.pictures, window, cx),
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

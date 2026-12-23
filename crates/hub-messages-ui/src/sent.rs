//! The files of a chat: how they look in it, and what happens when somebody clicks one. New and old chats share it.

use std::{collections::HashSet, time::Duration};

use gpui_kit::base::SelectableText;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, HighlightStyle, Hsla, Pixels, Point, Role, SharedString, Window,
    anchored, deferred, div, px,
};
use hub_app::{Account, failure, online, open, words::length};
use hub_chat_ui::{bubble::Side, look};
use hub_client::messenger::Attachment;
use hub_ui::{ActiveStyle, Button, Icon, StyledText, motion::Rise, progress_ring, progress_ring_on};
use uuid::Uuid;

use crate::{photo, pictures::Pictures, rows::links};

pub struct Files {
    chat: Uuid,
    pictures: Entity<Pictures>,
    viewing: Option<Attachment>,
    saving: HashSet<Uuid>,
    trouble: Option<SharedString>,
}

/// For the ids of elements.
pub fn number(id: Uuid) -> u64 {
    id.as_u128() as u64
}

impl Files {
    pub fn new(chat: Uuid, cx: &mut Context<Self>) -> Self {
        let pictures = Pictures::of(cx);
        cx.observe(&pictures, |_, _, cx| cx.notify()).detach();
        Self { chat, pictures, viewing: None, saving: HashSet::new(), trouble: None }
    }

    /// Saves a file among the downloads and shows it there.
    pub fn save(&mut self, file: &Attachment, cx: &mut Context<Self>) {
        if !self.saving.insert(file.id) {
            return;
        }
        let (session, chat, id, sent) = (Account::session(cx), self.chat, file.id, file.into());
        let folder = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
        let path = free_path(&folder, &file.name);
        let answer = online(cx, async move {
            session.save_chat_file(chat, &sent, &path).await?;
            Ok::<_, hub_client::Error>(path)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.saving.remove(&id);
                match answer {
                    Ok(path) => cx.reveal_path(&path),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Shows a file in the program this person likes to use for it. Programs are only saved, so that nothing somebody
    /// sent starts with a single click.
    fn open(&mut self, file: &Attachment, cx: &mut Context<Self>) {
        if open::is_program(&file.name) {
            return self.save(file, cx);
        }
        if !self.saving.insert(file.id) {
            return;
        }
        let (session, chat, id, sent) = (Account::session(cx), self.chat, file.id, file.into());
        let fetch = async move |path: std::path::PathBuf| session.save_chat_file(chat, &sent, &path).await;
        let opened = open::open(id, &file.name, fetch, cx);
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                this.saving.remove(&id);
                this.trouble = opened.err().map(|error| failure(&error, cx));
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// The files of one message, pictures first. `id` stands for the message, and `room` is how wide the whole chat is.
    pub fn of(
        &self,
        files: &[Attachment],
        id: u64,
        side: Side,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (pictures, others): (Vec<_>, Vec<_>) = files.iter().partition(|file| file.is_picture() || file.is_video());
        let photos = (!pictures.is_empty()).then(|| self.photos(&pictures, id, room, window, cx));
        photos.into_iter().chain(others.into_iter().map(|file| self.file(file, side, cx))).collect()
    }

    fn photos(
        &self,
        files: &[&Attachment],
        id: u64,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const LARGE: (f32, f32) = (360., 340.);
        // The edges of the page, a face, and the button beside the message are not for pictures.
        let fit = ((room.as_f32() - 130.) / LARGE.0).clamp(0.3, 1.);
        let small = 172. * fit;
        let chat = self.chat;
        let round = px(16.);
        let one = |index: usize, file: &Attachment, width: f32, height: f32, cx: &mut Context<Self>| {
            let picture = photo::photo(chat, file, false, round, &self.pictures, window, cx);
            let play = file.is_video().then(|| self.play_mark(file, height));
            let file = file.clone();
            div()
                .id(("photo", id.wrapping_add(index as u64)))
                .role(Role::Button)
                .aria_label(format!("Open {}", file.name))
                .relative()
                .flex_none()
                .w(px(width))
                .h(px(height))
                .rounded(round)
                .overflow_hidden()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if file.is_video() {
                        this.open(&file, cx);
                    } else {
                        this.viewing = Some(file.clone());
                    }
                    cx.notify();
                }))
                .child(picture)
                .children(play)
        };
        let place = div().p(px(4.)).flex().flex_wrap().gap(px(4.));
        match files {
            [file] => {
                let (width, height) = file.shape.unwrap_or((4, 3));
                let (width, height) = (width.max(1) as f32, height.max(1) as f32);
                let scale = (LARGE.0 / width).min(LARGE.1 / height) * fit;
                // Very long ones are cut off instead of becoming a thin line.
                let (width, height) = ((width * scale).max(140. * fit), (height * scale).max(110. * fit));
                place.child(one(0, file, width, height, cx)).into_any_element()
            }
            files => {
                let is_odd = files.len() % 2 == 1;
                let tiles: Vec<_> = files
                    .iter()
                    .enumerate()
                    .map(|(index, file)| {
                        let is_wide = is_odd && index == 0;
                        one(index, file, if is_wide { small * 2. + 4. } else { small }, small, cx)
                    })
                    .collect();
                place.w(px(small * 2. + 12.)).children(tiles).into_any_element()
            }
        }
    }

    /// Says that a tile is a video, how long it is, and that it is on its way to the player.
    fn play_mark(&self, file: &Attachment, height: f32) -> AnyElement {
        let size = if height > 200. { 64. } else { 48. };
        let ink = gpui_kit::hsla(0.07, 0.2, 0.12, 1.);
        let face = if self.saving.contains(&file.id) {
            div().child(progress_ring_on(("coming", number(file.id)), px(size * 0.42), ink))
        } else {
            // A triangle looks centred when it is a little to the right.
            div().pl(px(size * 0.05)).child(Icon::Play.size(px(size * 0.36)).plain().text_color(ink))
        };
        let time = file.seconds.map(|seconds| {
            div()
                .absolute()
                .right(px(9.))
                .bottom(px(9.))
                .px(px(8.))
                .py(px(2.))
                .rounded_full()
                .bg(gpui_kit::black().opacity(0.55))
                .text_size(px(11.5))
                .line_height(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui_kit::white())
                .child(length(seconds as f32))
        });
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(gpui_kit::white().opacity(0.92))
                    .shadow_lg()
                    .child(face),
            )
            .children(time)
            .into_any_element()
    }

    fn file(&self, file: &Attachment, side: Side, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let ink = if side == Side::Mine { c.on_said } else { c.text };
        let icon = match file.media.split('/').next() {
            Some("video") => Icon::Video,
            Some("image") => Icon::Attach,
            _ => Icon::File,
        };
        let is_saving = self.saving.contains(&file.id);
        let (open, shown) = (file.clone(), file.clone());
        div()
            .id(("sent-file", number(file.id)))
            .role(Role::Button)
            .aria_label(format!("Open {}", file.name))
            .m(px(5.))
            .flex()
            .items_center()
            .gap(px(12.))
            .w(px(290.))
            .pl(px(12.))
            .pr(px(6.))
            .h(px(58.))
            .rounded(px(15.))
            .bg(ink.opacity(0.07))
            .hover(|this| this.bg(ink.opacity(0.12)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open(&open, cx);
            }))
            .child(match is_saving {
                true => progress_ring(("saving", number(file.id)), px(22.), cx).into_any_element(),
                false => icon.size(px(20.)).into_any_element(),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_size(px(14.)).line_height(px(19.)).truncate().child(file.name.clone()))
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(ink.opacity(0.65))
                            .child(hub_app::words::size(file.size as i64)),
                    ),
            )
            .child(Button::icon_only(("save", number(file.id)), Icon::Download, "Save it").on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.save(&shown, cx);
                },
            )))
            .into_any_element()
    }

    /// What did not work, until somebody clicks it away.
    pub fn trouble(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = self.trouble.clone()?;
        let style = cx.style();
        let trouble = div()
            .id("trouble")
            .w_full()
            .pb(px(8.))
            .text_caption(&style)
            .text_color(style.colors.critical)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.trouble = None;
                cx.notify();
            }))
            .child(words);
        Some(trouble.into_any_element())
    }

    /// The picture that somebody looks at, over everything else.
    pub fn viewer(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let file = self.viewing.clone()?;
        let size = window.viewport_size();
        let (width, height) = file.shape.unwrap_or((4, 3));
        let (width, height) = (width.max(1) as f32, height.max(1) as f32);
        let room = (size.width / px(1.) - 120., size.height / px(1.) - 150.);
        let scale = (room.0 / width).min(room.1 / height).min(1.5);
        let picture = photo::photo(self.chat, &file, true, px(14.), &self.pictures, window, cx);
        let close = cx.listener(|this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
            this.viewing = None;
            cx.notify();
        });
        let again = cx.listener(|this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
            this.viewing = None;
            cx.notify();
        });
        let style = cx.style();
        let saved = file.clone();
        let content = div()
            .id("viewer")
            .occlude()
            .w(size.width)
            .h(size.height)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(18.))
            .bg(gpui_kit::black().opacity(0.86))
            .on_click(close)
            .child(
                div()
                    .id("viewed")
                    .relative()
                    .w(px(width * scale))
                    .h(px(height * scale))
                    .rounded(px(14.))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(picture),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_body(&style)
                    .text_color(gpui_kit::white().opacity(0.75))
                    .child(file.name.clone())
                    .child(Button::new("save-viewed", "Save").icon(Icon::Download).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.save(&saved, cx);
                        },
                    )))
                    .child(Button::new("close-viewer", "Close").on_click(again)),
            );
        let content = content.rise_for(Duration::from_millis(160), 0., ("viewer", number(file.id)), 0);
        Some(deferred(anchored().position(Point::default()).child(content)).with_priority(3).into_any_element())
    }
}

/// A name that is not taken yet in this folder.
fn free_path(folder: &std::path::Path, name: &str) -> std::path::PathBuf {
    let name = &open::safe_name(name);
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) => (stem, format!(".{ending}")),
        None => (name.as_str(), String::new()),
    };
    let names = (1..).map(|count| if count == 1 { name.clone() } else { format!("{stem} ({count}){ending}") });
    let mut paths = names.map(|name| folder.join(name));
    paths.find(|path| !path.exists()).unwrap_or_else(|| folder.join(name))
}

/// What somebody wrote, to select, with a button for each page it leads to.
pub fn written(id: u64, text: &str, ink: Hsla, cx: &App) -> AnyElement {
    let style = cx.style();
    let (size, height) = (look::text_size(&style), px(22.));
    let links = links(text);
    let shown = HighlightStyle {
        underline: Some(gpui_kit::UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
        ..HighlightStyle::default()
    };
    let pages: Vec<AnyElement> = links
        .iter()
        .take(3)
        .enumerate()
        .map(|(index, range)| {
            let url = text[range.clone()].to_owned();
            let name = url.split("://").nth(1).unwrap_or(&url).split('/').next().unwrap_or_default().to_owned();
            div()
                .id(("page", index))
                .role(Role::Link)
                .aria_label(format!("Open {name}"))
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(10.))
                .h(px(30.))
                .rounded(px(10.))
                .bg(ink.opacity(0.09))
                .hover(|this| this.bg(ink.opacity(0.16)))
                .cursor_pointer()
                .text_size(px(13.))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.open_url(&url);
                })
                .child(Icon::Globe.size(px(14.)))
                .child(name)
                .into_any_element()
        })
        .collect();
    div()
        .text_size(size)
        .line_height(height)
        .child(
            SelectableText::new(("words", id), text.to_owned())
                .in_paint_order()
                .highlights(links.iter().map(|range| (range.clone(), shown))),
        )
        .when(!pages.is_empty(), |this| {
            this.child(div().flex().flex_wrap().gap(px(6.)).pt(px(7.)).pb(px(3.)).children(pages))
        })
        .into_any_element()
}

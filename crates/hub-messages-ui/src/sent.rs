//! The files of a chat: how they look in it, and what happens when somebody clicks one. New and old chats share it.

use std::{cell::Cell, collections::HashSet, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, ClickEvent, Context, Entity, FontWeight, Hsla, Pixels, Role, SharedString, Window, canvas, div,
    fill, point, px, size,
};
use hub_app::{Account, failure, online, open, words::length};
use hub_chat_ui::bubble::{self, Side};
use hub_client::messenger::Attachment;
use hub_ui::{
    ActiveStyle, Button, Icon, Style, StyledText, high, motion::Opener, over_window, progress_ring, progress_ring_on,
};
use uuid::Uuid;

use crate::{photo, pictures::Pictures, voices::Voices};

pub struct Files {
    chat: Uuid,
    pictures: Entity<Pictures>,
    voices: Entity<Voices>,
    /// With where it came from.
    viewing: Option<(Attachment, Opener)>,
    saving: HashSet<Uuid>,
    /// Long voice messages of which somebody wants to read everything.
    unfolded: HashSet<Uuid>,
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
        let voices = Voices::of(cx);
        cx.observe(&voices, |_, _, cx| cx.notify()).detach();
        Self { chat, pictures, voices, viewing: None, saving: HashSet::new(), unfolded: HashSet::new(), trouble: None }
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
        if !open::can_open(&file.name) {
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

    /// The files of one message, pictures first. `heard` is what is said in some of them, `id` stands for the message, and
    /// `room` is how wide the whole chat is.
    #[allow(clippy::too_many_arguments)]
    pub fn of(
        &self,
        files: &[Attachment],
        heard: &[(Uuid, String)],
        id: u64,
        side: Side,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (pictures, others): (Vec<_>, Vec<_>) = files.iter().partition(|file| file.is_picture() || file.is_video());
        let photos = (!pictures.is_empty()).then(|| self.photos(&pictures, id, room, window, cx));
        let others = others.into_iter().map(|file| match file.is_voice() {
            true => {
                let said = heard.iter().find(|(id, text)| *id == file.id && !text.is_empty());
                let voice = self.voice(file, side, cx);
                let said = said.map(|(_, text)| self.said(file.id, text, side, cx));
                div().flex().flex_col().child(voice).children(said).into_any_element()
            }
            false => self.file(file, side, cx),
        });
        photos.into_iter().chain(others).collect()
    }

    /// What somebody says in a voice message. Of a long one only the beginning, until somebody wants to read on.
    fn said(&self, id: Uuid, text: &str, side: Side, cx: &mut Context<Self>) -> AnyElement {
        /// Characters that are always there. A few more make no difference.
        const SHORT: usize = 280;
        let style = cx.style();
        let c = &style.colors;
        let ink = if side == Side::Mine { c.on_said } else { c.text };
        let is_long = text.chars().count() > SHORT + SHORT / 4;
        let is_whole = !is_long || self.unfolded.contains(&id);
        let shown = match is_whole {
            true => text.to_owned(),
            false => format!("{}…", text.chars().take(SHORT).collect::<String>().trim_end()),
        };
        let more = is_long.then(|| {
            div()
                .id(("more-said", number(id)))
                .role(Role::Button)
                .cursor_pointer()
                .pt(px(2.))
                .font_weight(FontWeight::SEMIBOLD)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !this.unfolded.remove(&id) {
                        this.unfolded.insert(id);
                    }
                    cx.notify();
                }))
                .child(if is_whole { "Show less" } else { "Show more" })
        });
        div()
            .w(px(292.))
            .px(px(14.))
            .pb(px(10.))
            .text_caption(&style)
            .text_color(ink.opacity(bubble::QUIET))
            .child(shown)
            .children(more)
            .appears(("said-in", number(id)))
            .into_any_element()
    }

    /// A voice message: a button to play it, how loud it is over time, and where it is.
    fn voice(&self, file: &Attachment, side: Side, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let voicing = self.voices.read(cx).voicing(file);
        let (ink, button, on_button) = match side {
            Side::Mine => (c.on_said, c.on_said.opacity(0.18), c.on_said),
            _ => (c.text, c.accent_ground, c.on_accent),
        };
        let (chat, id) = (self.chat, number(file.id));
        let icon = if voicing.is_loading {
            progress_ring_on(("voice-comes", id), px(18.), on_button).into_any_element()
        } else if voicing.is_playing {
            Icon::Named("pause").size(px(18.)).text_color(on_button).into_any_element()
        } else {
            // A triangle looks centred when it is a little to the right.
            div().pl(px(2.)).child(Icon::Play.size(px(17.)).plain().text_color(on_button)).into_any_element()
        };
        let played = file.clone();
        let play = div()
            .id(("play-voice", id))
            .role(Role::Button)
            .aria_label(if voicing.is_playing { "Pause voice message" } else { "Play voice message" })
            .flex_none()
            .size(px(40.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(button)
            .hover(|this| this.opacity(0.9))
            .active(|this| this.opacity(0.75))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.voices.update(cx, |voices, cx| voices.play_or_pause(chat, &played, cx));
            }))
            .child(icon);

        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (known, sought) = (place.clone(), file.clone());
        let waves = voicing.waves.unwrap_or_else(|| [30; 48].into());
        let share = voicing.share.unwrap_or_default();
        let waves = div()
            .id(("voice-waves", id))
            .role(Role::Slider)
            .aria_label("Position")
            .h(high(28.))
            .w_full()
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                let bounds = place.get();
                let share = (event.position().x - bounds.left()) / bounds.size.width.max(px(1.));
                this.voices.update(cx, |voices, cx| voices.play_from(chat, &sought, share, cx));
            }))
            .child(
                canvas(
                    move |bounds, _, _| known.set(bounds),
                    move |bounds, (), window, _| {
                        for (bar, color) in bars(&waves, share, bounds, ink) {
                            window.paint_quad(fill(bar, color).corner_radii(bar.size.width / 2.));
                        }
                    },
                )
                .size_full(),
            );

        let time = match (voicing.trouble, voicing.seconds) {
            (Some(words), _) => words,
            (None, Some(seconds)) if voicing.share.is_some() => clock(share * seconds).into(),
            (None, Some(seconds)) => length(seconds).into(),
            (None, None) => SharedString::default(),
        };
        let speed = (voicing.is_playing || voicing.share.is_some()).then(|| {
            div()
                .id(("voice-speed", id))
                .role(Role::Button)
                .aria_label("Playback speed")
                .px(px(8.))
                .rounded_full()
                .bg(ink.opacity(0.1))
                .hover(|this| this.bg(ink.opacity(0.18)))
                .font_weight(FontWeight::SEMIBOLD)
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.voices.update(cx, Voices::faster);
                }))
                .child(format!("{}×", voicing.speed))
        });
        div()
            .id(("voice", id))
            .m(px(5.))
            .flex()
            .items_center()
            .gap(px(12.))
            .w(px(282.))
            .pl(px(6.))
            .pr(px(10.))
            .py(px(4.))
            .child(play)
            .child(
                div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(waves).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_fine(&style)
                        .text_color(ink.opacity(bubble::QUIET))
                        .child(time)
                        .children(speed),
                ),
            )
            .into_any_element()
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
            let play = file.is_video().then(|| self.play_mark(file, height, &cx.style()));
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
                .hover(|this| this.opacity(0.92))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if file.is_video() {
                        this.open(&file, cx);
                    } else {
                        this.viewing = Some((file.clone(), Opener::clicked(window)));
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
    fn play_mark(&self, file: &Attachment, height: f32, style: &Style) -> AnyElement {
        let size = if height > 200. { 64. } else { 48. };
        let ink = gpui_kit::hsla(0., 0., 0.12, 1.);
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
                .text_fine(style)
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
            .h(high(58.))
            .rounded(px(15.))
            .bg(ink.opacity(0.07))
            .hover(|this| this.bg(ink.opacity(0.12)))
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
                    .child(div().letters(style.metrics.body).truncate().child(file.name.clone()))
                    .child(
                        div()
                            .letters(style.metrics.caption)
                            .text_color(ink.opacity(bubble::QUIET))
                            .child(hub_app::words::size(file.size as i64)),
                    ),
            )
            .child(Button::icon_only(("save", number(file.id)), Icon::Download, "Download").on_click(cx.listener(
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
            .on_click(cx.listener(|this, _, _, cx| {
                this.trouble = None;
                cx.notify();
            }))
            .child(words);
        Some(trouble.into_any_element())
    }

    /// The picture that somebody looks at, over everything else.
    pub fn viewer(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (file, opener) = self.viewing.clone()?;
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
                    .child(Button::new("save-viewed", "Download").icon(Icon::Download).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.save(&saved, cx);
                        },
                    )))
                    .child(Button::new("close-viewer", "Close").on_click(again)),
            );
        let ground = gpui_kit::black().opacity(0.86);
        Some(over_window(("viewer", number(file.id)), opener, ground, content, window).into_any_element())
    }
}

/// Where a voice message is at the moment.
fn clock(seconds: f32) -> String {
    format!("{}:{:02}", seconds as u32 / 60, seconds as u32 % 60)
}

/// The bars of a voice message, in the middle of the line. What was heard already is stronger.
pub fn bars(waves: &[u8], share: f32, room: Bounds<Pixels>, ink: Hsla) -> impl Iterator<Item = (Bounds<Pixels>, Hsla)> {
    let count = waves.len().max(1) as f32;
    let each = room.size.width / count;
    let width = (each * 0.6).max(px(1.));
    waves.iter().enumerate().map(move |(index, wave)| {
        let height = (room.size.height * (f32::from(*wave) / 255.)).max(width);
        let corner = point(room.left() + each * index as f32, room.top() + (room.size.height - height) / 2.);
        let heard = (share * count - index as f32).clamp(0., 1.);
        (Bounds::new(corner, size(width, height)), ink.opacity(0.32 + 0.63 * heard))
    })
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

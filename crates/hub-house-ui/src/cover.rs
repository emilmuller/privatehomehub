//! The pictures of what TVs and speakers play, such as the cover of an album. They are kept in memory only.

use std::{collections::HashSet, sync::Arc};

use gpui_kit::{
    AnyElement, App, BoxShadow, Context, Entity, IntoElement, ObjectFit, ParentElement, Pixels, RenderImage, Styled,
    StyledImage, div, img, prelude::FluentBuilder, px,
};
use hub_app::{Account, AskHub, keep};
use hub_client::{
    Error,
    protocol::house::{Device, DeviceKind},
};
use hub_ui::{ActiveStyle, StyledText, read_picture};
use hub_views::house::remote::has_remote;
use uuid::Uuid;

use crate::signs;

/// More than all devices of a home play at once, and what they played just before.
const KEPT: usize = 24;
/// Music has little else to look at. A TV shows itself what it plays, and its remote control comes first.
const OF_MUSIC: Pixels = px(208.);
const OF_TV: Pixels = px(72.);

/// Those that somebody has seen, the newest last.
#[derive(Default)]
struct Covers {
    /// None where there is nothing to see.
    kept: Vec<(Uuid, Option<Arc<RenderImage>>)>,
    loading: HashSet<Uuid>,
}

impl Covers {
    fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self::default())
    }

    /// The picture if it's there. Otherwise it's fetched.
    fn picture(&mut self, device: Uuid, cover: Uuid, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        if let Some((_, there)) = self.kept.iter().find(|(name, _)| *name == cover) {
            return there.clone();
        }
        if self.loading.insert(cover) {
            let session = Account::session(cx);
            let fetch = async move {
                let file = session.device_cover(device, cover).await?;
                Ok::<_, Error>(read_picture(file).await.ok())
            };
            cx.ask(fetch, move |this, answer, cx| {
                this.loading.remove(&cover);
                match answer {
                    // Asked for again when it's drawn the next time.
                    Err(Error::Unreachable) => return,
                    answer => this.kept.push((cover, answer.ok().flatten())),
                }
                if this.kept.len() > KEPT
                    && let (_, Some(gone)) = this.kept.remove(0)
                {
                    cx.drop_image(gone, None);
                }
                cx.notify();
            })
            .detach();
        }
        None
    }
}

/// What a device plays looks like this, if anybody knows.
fn of(device: &Device, cx: &mut App) -> Option<Arc<RenderImage>> {
    let cover = device.details.cover.filter(|_| device.reachable && device.state.as_deref() != Some("off"))?;
    Covers::of(cx).update(cx, |covers, cx| covers.picture(device.id, cover, cx))
}

/// Its cover, or else its icon.
pub fn badge(device: &Device, size: Pixels, cx: &mut App) -> AnyElement {
    match of(device, cx) {
        Some(picture) => shown(picture, size, size, size * 0.2).into_any_element(),
        None => signs::badge(device, size, &cx.style()).into_any_element(),
    }
}

fn shown(picture: Arc<RenderImage>, width: Pixels, height: Pixels, round: Pixels) -> impl IntoElement {
    let picture = img(picture).size_full().rounded(round).object_fit(ObjectFit::Cover);
    div().flex_none().w(width).h(height).rounded(round).overflow_hidden().child(picture)
}

/// What is playing, with its cover. Nothing if there is none, because the words are in the heading too.
pub fn playing(device: &Device, cx: &mut App) -> Option<AnyElement> {
    if device.kind != DeviceKind::Media {
        return None;
    }
    let picture = of(device, cx)?;
    let style = cx.style();
    let c = &style.colors;
    let details = &device.details;
    let is_music = !has_remote(device);
    let size = picture.size(0);
    let shape = (size.width.0 as f32 / size.height.0.max(1) as f32).clamp(0.6, 1.8);
    let height = if is_music { OF_MUSIC / shape.max(1.) } else { OF_TV };
    let cover = div()
        .rounded(px(12.))
        .when(is_music, |this| {
            this.shadow(vec![BoxShadow::new(px(0.), px(8.), gpui_kit::black().opacity(0.28)).blur_radius(px(28.))])
        })
        .child(shown(picture, height * shape, height, if is_music { px(12.) } else { px(8.) }));
    let other = [&details.by, &details.album].into_iter().flatten().filter(|text| !text.trim().is_empty());
    let words = div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .when(is_music, |this| this.w_full().items_center().text_center())
        .children(details.title.clone().map(|title| div().max_w_full().text_strong(&style).line_clamp(2).child(title)))
        .children(other.map(|text| {
            div().max_w_full().truncate().text_caption(&style).text_color(c.text_secondary).child(text.clone())
        }));
    let row = div().flex().items_center().gap(px(14.)).when(is_music, |this| this.flex_col());
    Some(row.child(cover).child(words).into_any_element())
}

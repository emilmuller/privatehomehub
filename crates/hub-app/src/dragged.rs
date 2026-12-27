//! Things that people drag from one place in the app to another, also between windows.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, FontWeight, Pixels, Point, SharedString, Task, Window, div, px};
use hub_client::Error;
use hub_ui::{ActiveStyle, Icon, OnGlass, StyledText, glass, high};
use uuid::Uuid;

use crate::{Account, online};

/// Files, folders and photos on their way to another place, by their ids on the hub.
#[derive(Clone)]
pub struct DraggedFiles {
    pub ids: Arc<[Uuid]>,
    icon: Icon,
    name: SharedString,
    /// Where the pointer took hold of what is dragged.
    held: Point<Pixels>,
}

impl DraggedFiles {
    /// `name` is what stands next to the pointer.
    pub fn new(ids: impl Into<Arc<[Uuid]>>, icon: Icon, name: impl Into<SharedString>) -> Self {
        Self { ids: ids.into(), icon, name: name.into(), held: Point::default() }
    }

    /// What goes with the pointer. `held` is where that took hold, as the listener of a drag gets it.
    pub fn held(&self, held: Point<Pixels>) -> Self {
        Self { held, ..self.clone() }
    }

    pub fn icon(&self) -> Icon {
        self.icon
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Some of them.
    pub fn only(&self, ids: impl Into<Arc<[Uuid]>>) -> Self {
        Self { ids: ids.into(), ..self.clone() }
    }

    /// Brings them to this computer, for a place that can only take them from there, such as a chat, where they are
    /// locked with other keys. Folders stay behind.
    pub fn bring(&self, cx: &App) -> Task<Result<Vec<PathBuf>, Error>> {
        let (session, ids) = (Account::session(cx), self.ids.clone());
        let answer = online(cx, async move {
            let mut paths = Vec::new();
            for &id in ids.iter() {
                let file = session.details(id).await?.file;
                if file.kind == hub_client::protocol::FileKind::Folder {
                    continue;
                }
                let folder = for_a_moment().join(id.to_string());
                hub_disk::create_dir_all(&folder).await.map_err(|_| Error::Protocol)?;
                let path = folder.join(crate::open::safe_name(&file.name));
                session.download(id, &path).await?;
                paths.push(path);
            }
            Ok(paths)
        });
        cx.spawn(async move |_| answer.await)
    }
}

/// Where files are that only have to be on this computer for a moment.
pub fn for_a_moment() -> PathBuf {
    hub_disk::for_now().join("PrivateHomeHub").join("dragged")
}

/// What was brought to this computer is of no use any more once somebody leaves, and nobody else should find it.
pub(crate) fn clean() {
    hub_disk::forget(for_a_moment());
}

impl Render for DraggedFiles {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        drag_label(self.icon, self.name.clone(), self.ids.len(), self.held, cx)
    }
}

/// What goes with the pointer while somebody drags one or more things. `held` is where the pointer took hold.
pub fn drag_label(icon: Icon, name: SharedString, count: usize, held: Point<Pixels>, cx: &App) -> impl IntoElement {
    let style = cx.style();
    let c = &style.colors;
    let label = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(high(34.))
        .max_w(px(260.))
        .px(px(12.))
        .rounded(style.metrics.control_radius)
        .on_glass(glass(style.metrics.control_radius).high(1.6))
        .font_family(style.text_font.clone())
        .text_body(&style)
        .child(icon.size(px(16.)).flex_none().text_color(c.text_secondary))
        .child(div().truncate().child(name))
        .when(count > 1, |this| {
            this.child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .rounded_full()
                    .bg(c.accent_ground)
                    .text_color(c.on_accent)
                    .text_caption(&style)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(count.to_string()),
            )
        });
    // A photo is much larger than this, so without it the label would be where the photo has its corner.
    div().pl(held.x + px(14.)).pt(held.y + px(10.)).child(label)
}

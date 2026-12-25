//! Picks a folder on another computer. For the one that somebody sits at, the system has a dialog of its own.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, FocusHandle, KeyDownEvent, SharedString, Task, Window, div, px};
use hub_client::protocol::ai::computers::{Ask, FolderThere, FoldersThere};
use hub_ui::{
    ActiveStyle, Asked, Button, FileIcon, Icon, Kind, NameForm, Notice, StyledText, Tone, ask_name, close_dialog,
    dialog_buttons, high, open_dialog, progress_ring, smooth,
};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{assistant::Assistant, hands};

struct Browse {
    computer: Uuid,
    /// Where it begins. Nobody means all of their own files when they pick a folder for a project.
    start: Option<String>,
    there: Option<FoldersThere>,
    trouble: Option<SharedString>,
    chosen: Option<oneshot::Sender<String>>,
    focus: FocusHandle,
    _loads: Option<Task<()>>,
}

/// Returns nothing if the person closes it.
pub fn browse(title: &str, computer: Uuid, window: &mut Window, cx: &mut App) -> Task<Option<String>> {
    let (chosen, answer) = oneshot::channel();
    let name = Assistant::listening(cx).read(cx).computer(computer).map(|computer| computer.name.clone());
    let title = name.map_or_else(|| title.to_owned(), |name| format!("{title} on {name}"));
    let make = move |_: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| {
            let mut this = Browse {
                computer,
                start: None,
                there: None,
                trouble: None,
                chosen: Some(chosen),
                focus: cx.focus_handle(),
                _loads: None,
            };
            this.go(None, cx);
            this
        });
        let focus = view.read(cx).focus.clone();
        Asked::focused(view, focus)
    };
    open_dialog(title, px(520.), make, window, cx);
    cx.spawn(async move |_| answer.await.ok())
}

impl Browse {
    /// What was there before stays in view until the other folder is there.
    fn go(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        let answer = hands::ask::<FoldersThere>(self.computer, Ask::Folders { folder }, cx);
        self._loads = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(there) => {
                        this.start.get_or_insert_with(|| there.folder.clone());
                        (this.there, this.trouble) = (Some(there), None);
                    }
                    Err(trouble) => this.trouble = Some(trouble),
                }
                this._loads = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn go_up(&mut self, cx: &mut Context<Self>) {
        if let Some(around) = self.there.as_ref().and_then(|there| there.around.clone()) {
            self.go(Some(around), cx);
        }
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.there.as_ref().map(|there| there.folder.clone()).filter(|_| self.can_choose()) else {
            return;
        };
        if let Some(chosen) = self.chosen.take() {
            let _ = chosen.send(folder);
        }
        close_dialog(window, cx);
    }

    fn can_choose(&self) -> bool {
        self.there.as_ref().is_some_and(|there| there.around.is_some() && self.start.as_ref() != Some(&there.folder))
    }

    fn ask_new_folder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(within) = self.there.as_ref().map(|there| there.folder.clone()) else { return };
        let this = cx.weak_entity();
        let make = move |window: &mut Window, cx: &mut Context<NameForm>| {
            NameForm::new("Name", "Create", window, cx, move |name, window, cx| {
                close_dialog(window, cx);
                let _ = this.update(cx, |this, cx| this.make_folder(name, within.clone(), cx));
            })
        };
        ask_name("New folder", make, window, cx);
    }

    fn make_folder(&mut self, name: String, within: String, cx: &mut Context<Self>) {
        let made = hands::ask::<String>(self.computer, Ask::NewFolder { name, within: Some(within) }, cx);
        cx.spawn(async move |this, cx| {
            let made = made.await;
            this.update(cx, |this, cx| match made {
                Ok(folder) => this.go(Some(folder), cx),
                Err(trouble) => {
                    this.trouble = Some(trouble);
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let there = self.there.as_ref();
        let path = there.map(|there| there.folder.clone()).filter(|folder| !folder.is_empty());
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                Button::icon_only("up", Icon::Up, "Parent folder")
                    .disabled(there.is_none_or(|there| there.around.is_none()))
                    .on_click(cx.listener(|this, _, _, cx| this.go_up(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_middle()
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child(SharedString::from(path.unwrap_or_else(|| "All drives".into()))),
            )
            .child(
                Button::new("new-folder", "New folder")
                    .icon(Icon::Named("folder-add"))
                    .kind(Kind::Subtle)
                    .disabled(there.is_none_or(|there| there.folder.is_empty()))
                    .on_click(cx.listener(|this, _, window, cx| this.ask_new_folder(window, cx))),
            )
    }

    fn folder(&self, index: usize, folder: &FolderThere, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let path = folder.path.clone();
        let project = folder.is_project.then(|| {
            div()
                .flex_none()
                .px(px(7.))
                .rounded_full()
                .bg(c.selected)
                .text_caption(&style)
                .text_color(c.accent_text)
                .child("Project")
        });
        div()
            .id(("folder", index))
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(36.))
            .px(px(10.))
            .rounded(px(8.))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.go(Some(path.clone()), cx)))
            .child(div().flex_none().child(FileIcon::folder().size(px(18.))))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).child(folder.name.clone()))
            .children(project)
            .child(Icon::Named("chevron-right").size(px(14.)).flex_none().text_color(c.text_tertiary))
            .into_any_element()
    }
}

impl Render for Browse {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let quiet = |words: &'static str| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_body(&style)
                .text_color(style.colors.text_tertiary)
                .child(words)
                .into_any_element()
        };
        let folders = match &self.there {
            Some(there) if there.folders.is_empty() => quiet("No folders in here"),
            Some(there) => {
                let rows = there.folders.iter().enumerate().map(|(index, folder)| self.folder(index, folder, cx));
                let rows = rows.collect::<Vec<_>>();
                // Every folder begins at its top.
                let id = SharedString::from(there.folder.clone());
                div().id(id).size_full().overflow_y_scroll().p(px(6.)).children(rows).into_any_element()
            }
            None if self.trouble.is_some() => quiet(""),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(progress_ring("comes", px(22.), cx))
                .into_any_element(),
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let choose = Button::new("choose", "Select folder")
            .primary()
            .disabled(!self.can_choose())
            .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)));
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                "backspace" => this.go_up(cx),
                "enter" => this.choose(window, cx),
                _ => {}
            }))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.head(cx))
            .child(
                div()
                    .h(px(320.))
                    .rounded(style.metrics.card_radius)
                    .border_1()
                    .border_color(style.colors.divider)
                    .overflow_hidden()
                    .child(folders),
            )
            .child(smooth("trouble").children(trouble))
            .child(dialog_buttons(choose, cancel, None, cx))
    }
}

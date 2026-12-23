//! Small menus that several places share.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, App, Context, ElementId, Entity, Focusable, PathPromptOptions, SharedString, Subscription, Window, div, px,
};
use hub_app::{Account, failure, online};
use hub_client::protocol::{Album, NewAlbum, Person, Space};
use hub_ui::{Asked, Button, Field, Icon, Kind, Picked, close_dialog, dialog_buttons, menu, open_dialog};
use uuid::Uuid;

use crate::uploads::{Target, Uploads};

/// Asks for files and who may see them.
pub fn upload_button(uploads: Entity<Uploads>) -> impl IntoElement {
    let trigger = Button::new("upload", "Add photos").icon(Icon::Upload).primary();
    let options =
        vec![Picked::from("For everyone at home").icon(Icon::People), Picked::from("Only for me").icon(Icon::Lock)];
    menu("upload-menu", trigger, Anchor::TopRight, options, move |index, _, cx| {
        let space = if index == 0 { Space::Household } else { Space::Private };
        ask_for(uploads.clone(), Target { space, folder: None }, Wanted::Photos, cx);
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wanted {
    Photos,
    Files,
    Folder,
}

pub fn ask_for(uploads: Entity<Uploads>, target: Target, wanted: Wanted, cx: &mut App) {
    let asked = cx.prompt_for_paths(PathPromptOptions {
        files: wanted != Wanted::Folder,
        directories: wanted == Wanted::Folder,
        multiple: true,
        prompt: Some("Bring home".into()),
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = asked.await {
            uploads.update(cx, |uploads, cx| uploads.add(paths, target, wanted == Wanted::Photos, cx));
        }
    })
    .detach();
}

/// Lets somebody pick an album, or make a new one. `space` is who can see it then.
pub fn album(
    id: impl Into<ElementId>,
    trigger: Button,
    albums: Vec<Album>,
    space: Space,
    on_pick: impl Fn(Uuid, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let albums: Vec<Album> = albums.into_iter().filter(|album| album.space == space).collect();
    let mut options = vec![Picked::from("New album…").icon(Icon::Add)];
    options.extend(albums.iter().enumerate().map(|(index, album)| {
        let option = Picked::from(album.name.clone()).icon(Icon::Album);
        if index == 0 { option.divided() } else { option }
    }));
    let on_pick = std::rc::Rc::new(on_pick);
    menu(id, trigger, Anchor::BottomCenter, options, move |index, window, cx| {
        match index.checked_sub(1).and_then(|index| albums.get(index)) {
            Some(album) => on_pick(album.id, window, cx),
            None => {
                let on_pick = on_pick.clone();
                let form = move |window: &mut Window, cx: &mut Context<NameForm>| {
                    NameForm::new("Name", "Create", window, cx, move |name, window, cx| {
                        let session = Account::session(cx);
                        let on_pick = on_pick.clone();
                        let made = online(cx, async move { session.create_album(&NewAlbum { space, name }).await });
                        window
                            .spawn(cx, async move |cx| {
                                let made = made.await;
                                cx.update(|window, cx| match made {
                                    Ok(album) => {
                                        close_dialog(window, cx);
                                        on_pick(album.id, window, cx);
                                    }
                                    Err(error) => {
                                        failure(&error, cx);
                                        close_dialog(window, cx);
                                    }
                                })
                            })
                            .detach();
                    })
                };
                ask_name("New album", form, window, cx);
            }
        }
    })
}

pub fn person(
    id: impl Into<ElementId>,
    trigger: Button,
    people: Vec<Person>,
    on_pick: impl Fn(Person, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let options = people.iter().map(|person| Picked::from(person.name.clone()).icon(Icon::Person)).collect();
    menu(id, trigger, Anchor::BottomCenter, options, move |index, window, cx| {
        on_pick(people[index].clone(), window, cx);
    })
}

pub fn quiet(id: &'static str, label: &'static str, icon: Icon) -> Button {
    Button::new(id, label).icon(icon).kind(Kind::Subtle)
}

/// Asks for a name in a dialog.
pub fn ask_name(
    title: &'static str,
    make: impl FnOnce(&mut Window, &mut Context<NameForm>) -> NameForm + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let make = |window: &mut Window, cx: &mut App| {
        let form = cx.new(|cx| make(window, cx));
        let focus = form.focus_handle(cx);
        Asked::focused(form, focus)
    };
    open_dialog(title, px(420.), make, window, cx);
}

type OnName = Box<dyn Fn(String, &mut Window, &mut App)>;

/// The inside of a dialog that asks for a name.
pub struct NameForm {
    name: Entity<InputState>,
    label: SharedString,
    button: SharedString,
    busy: bool,
    on_name: OnName,
    _changes: Subscription,
}

impl NameForm {
    pub fn new(
        label: impl Into<SharedString>,
        button: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_name: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let changes = cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.done(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let (label, button) = (label.into(), button.into());
        Self { name, label, button, busy: false, on_name: Box::new(on_name), _changes: changes }
    }

    pub fn starting_with(self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        self.name.update(cx, |state, cx| state.set_value(name.to_owned(), window, cx));
        self
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if !name.is_empty() && !self.busy {
            self.busy = true;
            (self.on_name)(name, window, cx);
            cx.notify();
        }
    }
}

impl Focusable for NameForm {
    fn focus_handle(&self, cx: &App) -> gpui_kit::FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for NameForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.name.read(cx).value().trim().is_empty();
        div().flex().flex_col().gap(px(20.)).child(Field::new(&self.name, self.label.clone())).child(dialog_buttons(
            Button::new("name-done", self.button.clone())
                .primary()
                .busy(self.busy)
                .disabled(empty)
                .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
            Button::new("name-cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}

use std::{path::PathBuf, rc::Rc};

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, ElementId, Entity, ExternalPaths, SharedString, Stateful, Task, WeakEntity,
    Window, div, px,
};
use hub_app::{
    Account, AttachmentsOf, DraggedFiles, ask_files, can_undo, did_not_work, failure, gone, online, seen_by,
};
use hub_client::{
    Error,
    protocol::{
        Audience,
        attachments::{Attachable, ChangeAttachments},
        search::Named,
    },
};
use hub_files_ui::{Shelf, upload_one_into};
use hub_find_ui::{Choice, choose};
use hub_ui::{ActiveStyle, Button, FormGroup, Icon, Kind, Link, Menu, Picked, StyledText, form_block, in_order, menu};
use hub_views::search::ATTACHABLE;
use tokio::sync::watch;
use uuid::Uuid;

use crate::{
    changes::{Save, save_to},
    rows::{Item, Stage, id_of},
};

/// Where files from this computer are kept that somebody attaches to something. They can be moved from there.
const FOLDER: &str = "Attachments";
const ADD: &str = "Add attachment";
const CHOICE: Choice = Choice { title: ADD, filters: &ATTACHABLE, source_for: None };

/// Asks what has to be known to save a change, such as which times of a repeating event are meant, and goes on with it.
type Asks = Rc<dyn Fn(Then, &mut Window, &mut App)>;
/// Goes on with what saves a change.
pub type Then = Box<dyn FnOnce(Save, &mut Window, &mut App)>;

/// What is attached to one thing, with all that people can do about it.
///
/// It is not drawn in a frame of its own. [`takes_drops`](Self::takes_drops) lets people drop files on whatever it is in.
pub struct AttachmentList {
    /// Nothing for what is not on the hub yet.
    there: Option<Entity<AttachmentsOf>>,
    /// Who can see what these are attached to. Files from this computer are for the same people.
    pub(crate) audience: Audience,
    /// Nothing in a form, which is saved as a whole.
    asks: Option<Asks>,
    /// What came from the hub or the web and is not saved yet.
    chosen: Vec<Item>,
    uploads: Vec<Upload>,
    /// What nobody should see here any more, until the hub says the same.
    removed: Vec<Attachable>,
    count: usize,
    pub(crate) shelf: Shelf,
    /// The title around it has the way to add something, see [`group`](Self::group).
    is_in_group: bool,
}

/// A file or folder of this computer.
struct Upload {
    number: usize,
    path: PathBuf,
    name: SharedString,
    stage: Stage,
    /// It is on the hub, and what is missing is to attach it.
    is_there: Option<Uuid>,
}

impl AttachmentList {
    /// For something that is shown. Every change is saved at once.
    pub fn new(of: Named, audience: Audience, cx: &mut App) -> Entity<Self> {
        let to = of.clone();
        Self::asking(of, audience, move |then, window, cx| then(save_to(to.clone()), window, cx), cx)
    }

    /// The same for a [`group`](Self::group).
    pub fn for_group(of: Named, audience: Audience, cx: &mut App) -> Entity<Self> {
        let this = Self::new(of, audience, cx);
        this.update(cx, |this, _| this.is_in_group = true);
        this
    }

    /// The same where somebody has to be asked first, or where more is saved with it. `asks` finds that out and goes on
    /// with what saves the change.
    pub fn asking(
        of: Named,
        audience: Audience,
        asks: impl Fn(Then, &mut Window, &mut App) + 'static,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| Self::with(Some(of), audience, Some(Rc::new(asks)), cx))
    }

    /// For a form about something, or about something new. It keeps the changes until [`upload_all`](Self::upload_all).
    pub fn for_form(of: Option<Named>, audience: Audience, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self::with(of, audience, None, cx))
    }

    fn with(of: Option<Named>, audience: Audience, asks: Option<Asks>, cx: &mut Context<Self>) -> Self {
        let there = of.map(|of| AttachmentsOf::new(of, cx));
        if let Some(there) = &there {
            cx.observe(there, |this, there, cx| this.settle(&there, cx)).detach();
        }
        Self {
            there,
            audience,
            asks,
            chosen: Vec::new(),
            uploads: Vec::new(),
            removed: Vec::new(),
            count: 0,
            shelf: Shelf::new(cx),
            is_in_group: false,
        }
    }

    pub(crate) fn is_in_form(&self) -> bool {
        self.asks.is_none()
    }

    /// The thing is for these people now.
    pub fn is_for(&mut self, audience: Audience, cx: &mut Context<Self>) {
        if self.audience != audience {
            self.audience = audience;
            cx.notify();
        }
    }

    /// Whether the hub knows nothing of what these are attached to, such as an event that is only in a calendar of others.
    pub fn is_missing(&self, cx: &App) -> bool {
        self.there.as_ref().is_some_and(|there| there.read(cx).is_missing())
    }

    /// What is attached by now, without what was removed here.
    fn on_hub<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a hub_client::protocol::attachments::Attachment> {
        let there = self.there.as_ref().map(|there| there.read(cx).attachments()).unwrap_or_default();
        there.iter().filter(|attachment| !self.removed.contains(&attachment.what.itself()))
    }

    fn has(&self, what: &Attachable, cx: &App) -> bool {
        self.chosen.iter().any(|item| item.what == *what) || self.on_hub(cx).any(|there| there.what.itself() == *what)
    }

    /// The hub has the last word. What it says too does not have to be kept here.
    fn settle(&mut self, there: &Entity<AttachmentsOf>, cx: &mut Context<Self>) {
        let there: Vec<Attachable> = there.read(cx).attachments().iter().map(|there| there.what.itself()).collect();
        if !self.is_in_form() {
            self.removed.retain(|gone| there.contains(gone));
        }
        self.chosen.retain(|item| !there.contains(&item.what));
        self.uploads.retain(|upload| upload.is_there.is_none_or(|id| !there.contains(&Attachable::file(id))));
        cx.notify();
    }

    /// Finds out how to save a change and goes on with that.
    fn ask(&self, then: impl FnOnce(Save, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
        let Some(asks) = self.asks.clone() else { return };
        // Whoever is asked may want to look at this list.
        window.defer(cx, move |window, cx| asks(Box::new(then), window, cx));
    }

    // Files from this computer

    /// Uploads files and folders, now or with the form.
    pub fn add_files(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if self.is_in_form() {
            self.wait_for(paths, Stage::Waits);
            return cx.notify();
        }
        let this = cx.weak_entity();
        let then = move |save: Save, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let numbers = this.wait_for(paths, Stage::Uploads(0.));
                this.upload_and_save(numbers, save, cx);
            });
        };
        self.ask(then, window, cx);
    }

    fn wait_for(&mut self, paths: Vec<PathBuf>, stage: Stage) -> Vec<usize> {
        let first = self.count;
        self.count += paths.len();
        let new = paths.into_iter().zip(first..).map(|(path, number)| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned().into();
            Upload { number, path, name, stage: stage.clone(), is_there: None }
        });
        self.uploads.extend(new);
        (first..self.count).collect()
    }

    pub(crate) fn try_again(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let then = move |save: Save, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.upload_and_save(vec![number], save, cx));
        };
        self.ask(then, window, cx);
    }

    pub(crate) fn leave_out(&mut self, number: usize, cx: &mut Context<Self>) {
        self.uploads.retain(|upload| upload.number != number);
        cx.notify();
    }

    fn at(&mut self, number: usize) -> Option<&mut Upload> {
        self.uploads.iter_mut().find(|upload| upload.number == number)
    }

    fn is_at(&mut self, number: usize, stage: Stage, cx: &mut Context<Self>) {
        if let Some(upload) = self.at(number) {
            upload.stage = stage;
            cx.notify();
        }
    }

    /// Uploads one of them, unless somebody has left it out by now or it is there already.
    fn upload(&mut self, number: usize, cx: &mut Context<Self>) -> Task<Result<Option<Uuid>, Error>> {
        let audience = self.audience;
        let Some(upload) = self.at(number) else { return Task::ready(Ok(None)) };
        if upload.is_there.is_some() {
            return Task::ready(Ok(upload.is_there));
        }
        let path = upload.path.clone();
        self.is_at(number, Stage::Uploads(0.), cx);
        let (says, mut share) = watch::channel(0.);
        let folder = vec![FOLDER.to_owned()];
        let uploaded = upload_one_into(folder, audience, path, move |now| _ = says.send(now), cx);
        cx.spawn(async move |this, cx| {
            // This ends with the upload.
            while share.changed().await.is_ok() {
                let now = *share.borrow_and_update();
                let is_wanted = this.update(cx, |this, cx| {
                    this.is_at(number, Stage::Uploads(now), cx);
                    this.at(number).is_some()
                });
                if !is_wanted.unwrap_or_default() {
                    return Ok(None);
                }
            }
            let id = uploaded.await;
            let _ = this.update(cx, |this, cx| match &id {
                Ok(id) => {
                    if let Some(upload) = this.at(number) {
                        upload.is_there = *id;
                    }
                }
                Err(error) => {
                    let why = failure(error, cx);
                    this.is_at(number, Stage::Failed(why), cx);
                }
            });
            id
        })
    }

    fn upload_and_save(&mut self, numbers: Vec<usize>, save: Save, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut add = Vec::new();
            for number in &numbers {
                let Ok(uploaded) = this.update(cx, |this, cx| this.upload(*number, cx)) else { return };
                // Those that did not work say so, and the others go on.
                match uploaded.await {
                    Ok(Some(id)) => add.push(Attachable::file(id)),
                    Ok(None) => drop(this.update(cx, |this, cx| this.leave_out(*number, cx))),
                    Err(_) => {}
                }
            }
            if add.is_empty() {
                return;
            }
            let saved = cx.update(|cx| save(ChangeAttachments::add(add), cx)).await;
            cx.update(|cx| match saved {
                Ok(back) => can_undo(back, cx),
                Err(error) => {
                    let why = failure(&error, cx);
                    let _ = this.update(cx, |this, cx| {
                        numbers.iter().for_each(|number| this.is_at(*number, Stage::Failed(why.clone()), cx));
                    });
                }
            });
        })
        .detach();
    }

    /// Uploads what waits for a form to be saved. The answer is what to save with it.
    pub fn upload_all(&mut self, cx: &mut Context<Self>) -> Task<Result<ChangeAttachments, Error>> {
        let numbers: Vec<usize> = self.uploads.iter().map(|upload| upload.number).collect();
        let mut add: Vec<Attachable> = self.chosen.iter().map(|item| item.what.clone()).collect();
        let remove = self.removed.clone();
        cx.spawn(async move |this, cx| {
            for number in numbers {
                let Ok(uploaded) = this.update(cx, |this, cx| this.upload(number, cx)) else { break };
                add.extend(uploaded.await?.map(Attachable::file));
            }
            Ok(ChangeAttachments { add, remove })
        })
    }

    // What the hub has already

    fn add(&mut self, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<Item> = items.into_iter().filter(|item| !self.has(&item.what, cx)).collect();
        if items.is_empty() {
            return;
        }
        if self.is_in_form() {
            for item in items {
                // Somebody wants it back that they have just removed.
                match self.removed.iter().position(|gone| *gone == item.what) {
                    Some(index) => drop(self.removed.remove(index)),
                    None => self.chosen.push(item),
                }
            }
            return cx.notify();
        }
        let this = cx.weak_entity();
        let then = move |save: Save, _: &mut Window, cx: &mut App| {
            let change = ChangeAttachments::add(items.iter().map(|item| item.what.clone()));
            let _ = this.update(cx, |this, cx| {
                this.chosen.extend(items);
                cx.notify();
            });
            let saved = save(change.clone(), cx);
            cx.spawn(async move |cx| {
                let saved = saved.await;
                cx.update(|cx| match saved {
                    Ok(back) => can_undo(back, cx),
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.chosen.retain(|item| !change.add.contains(&item.what));
                            cx.notify();
                        });
                        did_not_work("Couldn't add the attachment.", &error, cx);
                    }
                });
            })
            .detach();
        };
        self.ask(then, window, cx);
    }

    pub(crate) fn remove(&mut self, item: &Item, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_in_form() {
            let count = self.chosen.len();
            self.chosen.retain(|chosen| chosen.what != item.what);
            if self.chosen.len() == count {
                self.removed.push(item.what.clone());
            }
            return cx.notify();
        }
        let (this, what, name) = (cx.weak_entity(), item.what.clone(), item.name().clone());
        let then = move |save: Save, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.removed.push(what.clone());
                cx.notify();
            });
            let saved = save(ChangeAttachments { add: Vec::new(), remove: vec![what.clone()] }, cx);
            cx.spawn(async move |cx| {
                let saved = saved.await;
                cx.update(|cx| match saved {
                    Ok(back) => gone(format!("Removed “{name}”"), back, cx),
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.removed.retain(|gone| *gone != what);
                            cx.notify();
                        });
                        did_not_work("Couldn't remove the attachment.", &error, cx);
                    }
                });
            })
            .detach();
        };
        self.ask(then, window, cx);
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = ask_files("Add attachments", None, window);
        cx.spawn_in(window, async move |this, cx| {
            let paths = asked.await;
            let _ = this.update_in(cx, |this, window, cx| this.add_files(paths, window, cx));
        })
        .detach();
    }

    fn choose_from_hub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (this, place) = (cx.weak_entity(), window.window_handle());
        let take = move |chosen, cx: &mut App| {
            let item = Item::chosen(&chosen, cx);
            let _ = place.update(cx, |_, window, cx| this.update(cx, |this, cx| this.add(vec![item], window, cx)));
            Task::ready(Ok(()))
        };
        choose(CHOICE, take, window, cx);
    }

    /// Adds what somebody has dragged here from the files or photos of the hub.
    fn add_dragged(&mut self, dragged: &DraggedFiles, window: &mut Window, cx: &mut Context<Self>) {
        let (session, ids) = (Account::session(cx), dragged.ids.clone());
        let files = online(cx, async move {
            let mut files = Vec::new();
            for id in ids.iter() {
                files.push(session.file(*id).await?);
            }
            Ok(files)
        });
        cx.spawn_in(window, async move |this, cx| {
            let files: Result<Vec<_>, Error> = files.await;
            let _ = this.update_in(cx, |this, window, cx| match files {
                Ok(files) => this.add(files.iter().map(Item::file).collect(), window, cx),
                Err(error) => did_not_work("Couldn't add the attachment.", &error, cx),
            });
        })
        .detach();
    }

    // Drawing

    /// Lets people drop files on something, from their computer or from the files and photos of the hub.
    pub fn takes_drops(this: &Entity<Self>, area: Stateful<Div>, cx: &App) -> Stateful<Div> {
        let glow = cx.style().colors.selected;
        let (from_disk, from_hub) = (this.downgrade(), this.downgrade());
        area.drag_over::<ExternalPaths>(move |this, _, _, _| this.bg(glow))
            .drag_over::<DraggedFiles>(move |this, _, _, _| this.bg(glow))
            .on_drop(move |paths: &ExternalPaths, window, cx| {
                let paths = paths.paths().to_vec();
                let _ = from_disk.update(cx, |this, cx| this.add_files(paths, window, cx));
            })
            .on_drop(move |dragged: &DraggedFiles, window, cx| {
                let _ = from_hub.update(cx, |this, cx| this.add_dragged(dragged, window, cx));
            })
    }

    /// A group on the page about something, with the way to add more at the other end of its title, as the groups around it
    /// have it. The list is one [`for_group`](Self::for_group).
    pub fn group(this: &Entity<Self>, cx: &App) -> FormGroup {
        let list = Self::takes_drops(this, div().id("attachments").w_full().child(this.clone()), cx);
        FormGroup::new().title("Attachments").aside(Self::way_to_add(this, Anchor::TopRight, cx)).child(list)
    }

    /// Whether there is nothing to show, or nobody knows yet. Then a page can do without the group.
    pub fn is_empty(&self, cx: &App) -> bool {
        self.on_hub(cx).next().is_none() && self.chosen.is_empty() && self.uploads.is_empty()
    }

    /// The way to add the first one, for a page that shows nothing else as long as there is none. Nothing until the hub
    /// has said so. All of the page can take files that somebody drops, see [`takes_drops`](Self::takes_drops).
    pub fn first(this: &Entity<Self>, cx: &App) -> Option<Menu> {
        let list = this.read(cx);
        let is_known = list.there.as_ref().is_none_or(|there| there.read(cx).is_known());
        (is_known && list.is_empty(cx)).then(|| Self::way_to_add(this, Anchor::TopLeft, cx))
    }

    fn way_to_add(this: &Entity<Self>, anchor: Anchor, cx: &App) -> Menu {
        this.read(cx).menu(this.downgrade(), Link::opens("add-attachment", ADD), anchor, cx)
    }

    /// Where something to attach can come from.
    fn menu(
        &self,
        this: WeakEntity<Self>,
        trigger: impl Selectable + IntoElement + 'static,
        anchor: Anchor,
        cx: &App,
    ) -> Menu {
        // Whoever uploads a file here knows before who gets to see it.
        let who = format!("Visible to: {}", seen_by(self.audience, cx));
        let ways = vec![
            Picked::from("Upload files").icon(Icon::Upload).note(who),
            Picked::from("Choose from your hub").icon(Icon::Search),
        ];
        menu("add", trigger, anchor, ways, move |way, window, cx| {
            let _ = this.update(cx, |this, cx| match way {
                0 => this.choose_files(window, cx),
                _ => this.choose_from_hub(window, cx),
            });
        })
    }

    fn add_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let button = Button::new("add-attachment", ADD).icon(Icon::Add).kind(Kind::Subtle);
        let add = self.menu(cx.weak_entity(), button, Anchor::TopLeft, cx);
        // Its words begin where the names do.
        div().flex().ml(-Button::EDGE).child(add).into_any_element()
    }
}

impl Render for AttachmentList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let there: Vec<Item> = self.on_hub(cx).map(|there| Item::of(there, cx)).collect();
        let items = there.iter().chain(&self.chosen).cloned().collect::<Vec<_>>();
        let items =
            items.iter().map(|item| (ElementId::from(id_of(&item.what)), self.item(item, cx).into_any_element()));
        let mut rows: Vec<_> = items.collect();
        for Upload { number, name, stage, .. } in &self.uploads {
            rows.push((("upload", *number).into(), self.upload_row(*number, name.clone(), stage, cx)));
        }
        let style = cx.style();
        let list = div().flex().flex_col().text_body(&style);
        if !self.is_in_group {
            return list.child(in_order("attachments", px(0.), rows)).child(self.add_button(cx));
        }
        if rows.is_empty() {
            let words = "Files, emails and links. You can also drop files here.";
            let words = form_block().text_color(style.colors.text_secondary).child(words);
            // Until the hub has said what there is, only their place is there.
            let is_known = self.there.as_ref().is_none_or(|there| there.read(cx).is_known());
            return list.child(words.when(!is_known, |words| words.invisible()));
        }
        list.child(form_block().py(px(6.)).child(in_order("attachments", px(0.), rows)))
    }
}

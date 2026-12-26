//! The conversations in one place, and what somebody writes. The search and its filters are above them.

use super::*;
use crate::signs;
use hub_views::mail;

impl MailPage {
    /// What the hub needs somebody for, above everything.
    fn needs(&self, mailboxes: &[Mailbox], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let needs = mailboxes.iter().filter_map(|mailbox| {
            let (title, reason, signs_in) = match &mailbox.state {
                MailboxState::SignIn { reason } => ("needs you to sign in again", reason, true),
                MailboxState::Trouble { reason } => ("can't be reached right now", reason, false),
                _ => return None,
            };
            let about = mailbox.id;
            let notice = Notice::new(Tone::Caution, format!("{} {title}", mailbox.address)).text(reason.clone()).when(
                signs_in,
                |this| {
                    this.child(
                        div().pt(px(8.)).flex().child(
                            Button::new("again", "Sign in again")
                                .on_click(move |_, window, cx| look_at_mailbox(about, window, cx)),
                        ),
                    )
                },
            );
            Some(notice.into_any_element())
        });
        let trouble = self
            .trouble
            .clone()
            .map(|words| Notice::new(Tone::Critical, "Something went wrong").text(words).into_any_element());
        let _ = cx;
        needs.chain(trouble).collect()
    }

    /// Says how long things stay in the trash or among the spam, and offers to delete them all.
    fn emptying(&self, mailboxes: &[Mailbox], cx: &mut Context<Self>) -> Option<AnyElement> {
        let (role, name) = match self.place(cx) {
            Place::Trash => (FolderRole::Trash, "Empty trash"),
            Place::Spam => (FolderRole::Spam, "Delete all spam"),
            _ => return None,
        };
        self.list.ready().filter(|lines| !lines.is_empty())?;
        let style = cx.style();
        let meant = mailboxes.iter().filter(|one| self.mailbox.is_none_or(|id| id == one.id));
        let empty = Button::new("empty", name)
            .icon(ERASE)
            .on_click(cx.listener(move |this, _, window, cx| this.ask_to_empty(role, window, cx)));
        let line = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().text_caption(&style).child(mail::stays(role, meant)))
            .child(div().flex_none().child(empty));
        Some(line.into_any_element())
    }

    pub(super) fn list(
        &mut self,
        mailboxes: &[Mailbox],
        is_alone: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let words = self.words(cx);
        let place = self.place(cx);
        let title: SharedString = match self.here {
            _ if !words.is_empty() => "Search".into(),
            Here::Drafts => "Drafts".into(),
            Here::Scheduled => "Scheduled".into(),
            Here::In(Place::Label(id)) => {
                let label = self.post.read(cx).label(id);
                label.map_or("Label".into(), |label| label.name.clone().into())
            }
            Here::In(Place::Folder(id)) => {
                let all = mailboxes.iter().flat_map(|mailbox| &mailbox.folders);
                all.into_iter()
                    .find(|folder| folder.id == id)
                    .map_or("Folder".into(), |folder| folder.name.clone().into())
            }
            Here::In(place) => mail::place_name(place).into(),
            Here::Assistant | Here::Settings(_) => return div().into_any_element(),
        };
        let is_of_writing = self.lists_drafts(cx);
        let filter = (!is_of_writing).then(|| {
            let options = Filter::ALL.map(|filter| {
                let picked = Picked::from(filter.name())
                    .icon(signs::icon_of_filter(filter))
                    .chosen(self.filters.contains(&filter));
                if filter == Filter::Week { picked.divided() } else { picked }
            });
            let this = cx.weak_entity();
            let trigger = Button::icon_only("filter", Icon::Named("filter"), "Filter");
            menu("filters", trigger, Anchor::TopRight, options.into(), move |index, _, cx| {
                let _ = this.update(cx, |this, cx| this.toggle_filter(Filter::ALL[index], cx));
            })
        });
        let chips = self.filters.iter().filter(|_| !is_of_writing).map(|&filter| {
            Button::new(filter.name(), filter.name())
                .small()
                .icon(Icon::Close)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_filter(filter, cx)))
        });
        let chips: Vec<_> = chips.collect();
        let chips = (!chips.is_empty()).then(|| div().flex().flex_wrap().gap(px(6.)).children(chips));
        let subscriptions = (place == Place::Inbox(Some(Kind::News)) && words.is_empty()).then(|| {
            let mailbox = self.mailbox;
            Button::icon_only("subscriptions", Icon::Settings, "Manage subscriptions").on_click(cx.listener(
                move |this, _, window, cx| {
                    this.go_to(Here::Settings(Topic::Subscriptions), mailbox, window, cx);
                },
            ))
        });
        let head = match is_alone {
            true => {
                let bar = subscriptions.into_iter().fold(Toolbar::new(title).inner(), Toolbar::right);
                filter.into_iter().fold(bar, Toolbar::right).into_any_element()
            }
            false => {
                let tools = subscriptions.into_iter().fold(Tools::new(), Tools::tool);
                list_title(title, filter.into_iter().fold(tools, Tools::tool), cx).into_any_element()
            }
        };
        let kinds = match place {
            Place::Inbox(kind) => Some(self.kinds(kind, cx)),
            _ => None,
        };
        let needs = self.needs(mailboxes, cx);
        let emptying = self.emptying(mailboxes, cx);
        let content = if is_of_writing {
            self.drafts(window, cx)
        } else {
            match self.list.ready().map(Vec::len) {
                Some(0) if self.filters.contains(&Filter::Unread) && self.filters.len() == 1 && words.is_empty() => {
                    nothing(("No unread mail", "You're all caught up."), cx)
                }
                Some(0) if !self.filters.is_empty() => nothing(("No results", "Try fewer filters."), cx),
                Some(0) => nothing(mail::nothing(place), cx),
                Some(_) => self.lines(window, cx),
                None => self.list.show(cx, |_| div().into_any_element()),
            }
        };
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(10.))
                    .px(px(12.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .child(Field::new(&self.search, "Search mail").bare().icon(Icon::Search))
                    .child(smooth("filter-chips").in_gap(px(10.)).children(chips))
                    .children(kinds)
                    .children(emptying)
                    .child(smooth("mail-needs").in_gap(px(10.)).children(needs)),
            )
            .child(div().flex_1().min_h_0().child(content));
        let content = div().size_full().flex().flex_col().child(head).child(div().flex_1().min_h_0().child(content));
        // Beside another page, the list lies on one of its own already.
        let content = if is_alone { on_page(content) } else { content };
        let on_key = cx.listener(|this, key: &ListKey, window, cx| this.on_key(*key, window, cx));
        self.keys
            .around(div(), self.rows(cx), move |key, window, cx| on_key(&key, window, cx))
            .size_full()
            .key_context(KEYS)
            .on_action(cx.listener(|this, _: &Next, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &Before, window, cx| this.step(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Archive, window, cx| {
                this.change(this.meant(cx), Change::Move(FolderRole::Archive), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Trash, window, cx| this.delete(window, cx)))
            .on_action(cx.listener(|this, _: &Erase, window, cx| match this.lists_drafts(cx) {
                true => this.delete_drafts(this.meant_drafts(cx), window, cx),
                false => this.ask_to_erase(this.meant(cx), window, cx),
            }))
            .on_action(cx.listener(|this, _: &Begin, window, cx| {
                if let [id] = this.meant_drafts(cx)[..] {
                    this.edit_draft(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Spam, window, cx| {
                this.change(this.meant(cx), Change::Move(FolderRole::Spam), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Mute, window, cx| {
                this.toggle(|line| line.muted, Change::Mute, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Snooze, window, cx| {
                this.ask_until(this.meant(cx), menu_spot(window, cx), window, cx);
            }))
            .on_action(cx.listener(|this, _: &PutLabel, window, cx| {
                this.ask_label(this.meant(cx), menu_spot(window, cx), window, cx);
            }))
            .on_action(cx.listener(|this, _: &MoveTo, window, cx| {
                this.ask_folder(this.meant(cx), menu_spot(window, cx), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Choose, _, cx| this.choose_open(cx)))
            .on_action(cx.listener(|this, _: &ChooseAll, _, cx| this.choose_all(cx)))
            .on_action(cx.listener(|this, _: &GoInbox, window, cx| {
                this.go_to(Here::In(Place::Inbox(Some(Kind::ForYou))), this.mailbox, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoFlagged, window, cx| {
                this.go_to(Here::In(Place::Flagged), this.mailbox, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoSnoozed, window, cx| {
                this.go_to(Here::In(Place::Snoozed), this.mailbox, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoDrafts, window, cx| {
                this.go_to(Here::Drafts, this.mailbox, window, cx);
            }))
            .on_action(cx.listener(|this, _: &GoSent, window, cx| {
                this.go_to(Here::In(Place::Sent), this.mailbox, window, cx);
            }))
            .on_action(|_: &ShowKeys, window, cx| keys::show(window, cx))
            .on_action(
                cx.listener(|this, _: &Flag, window, cx| this.toggle(|line| line.flagged, Change::Flag, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Unread, window, cx| {
                this.toggle(|line| !line.unread, Change::Read, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Answer, window, cx| {
                this.with_open(cx, |open, cx| open.begin_answer(false, window, cx));
            }))
            .on_action(cx.listener(|this, _: &AnswerAll, window, cx| {
                this.with_open(cx, |open, cx| open.begin_answer(true, window, cx));
            }))
            .on_action(cx.listener(|this, _: &PassOn, window, cx| {
                this.with_open(cx, |open, cx| open.pass_on(window, cx));
            }))
            .on_action(cx.listener(|this, _: &Write, window, cx| this.write_new(window, cx)))
            .on_action(cx.listener(|this, _: &Seek, window, cx| {
                this.search.update(cx, |search, cx| search.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &LetGo, _, cx| this.close(cx)))
            .child(content)
            .into_any_element()
    }

    /// The parts of the inbox, with how much is new in each.
    fn kinds(&self, here: Option<Kind>, cx: &mut Context<Self>) -> AnyElement {
        let counts = self.post.read(cx).counts;
        let count = |kind| match kind {
            Kind::ForYou => counts.for_you,
            Kind::Updates => counts.updates,
            Kind::News => counts.news,
        };
        let names = mail::KINDS.map(|kind| match count(kind) {
            0 => SharedString::from(kind.name()),
            count => format!("{}  {count}", kind.name()).into(),
        });
        let at = mail::KINDS.iter().position(|kind| Some(*kind) == here).unwrap_or(0);
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let mailbox = this.mailbox;
                this.go_to(Here::In(Place::Inbox(Some(mail::KINDS[index]))), mailbox, window, cx);
            });
        };
        let segments = Segmented::of("kinds", names.into(), at, pick);
        // Large text can need more room than the list has.
        div().id("kinds-room").flex().min_w_0().overflow_x_scroll().child(segments).into_any_element()
    }

    /// Lets everything in the list glide to where it is now.
    pub(super) fn arrange(&mut self, ids: impl Iterator<Item = Uuid>, window: &mut Window, cx: &App) {
        self.order.set(0, 1, ids, window, cx);
    }

    /// A line of the list, where it is on its way to its place.
    pub(super) fn placed(&self, id: Uuid, line: impl IntoElement) -> AnyElement {
        let size = size(px(0.), high(lines::HEIGHT));
        self.order.cell(&id, size, div().w_full().child(line)).into_any_element()
    }

    fn lines(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ids: Vec<_> = self.list.ready().into_iter().flatten().map(|line| line.id).collect();
        let count = ids.len();
        self.arrange(ids.into_iter(), window, cx);
        let is_more = usize::from(self.has_more);
        let rows = cx.processor(move |this: &mut Self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>| {
            let post = this.post.read(cx);
            let (mine, labels) = (post.addresses(), post.labels.clone());
            let now = ZonedDateTime::now();
            // In the list of a label, all of them have that one.
            let here = match this.here {
                Here::In(Place::Label(label)) => Some(label),
                _ => None,
            };
            let open = this.open.as_ref().filter(|_| this.writing.is_none()).map(|open| open.read(cx).id);
            let says_to_answer = this.here != Here::In(Place::ToAnswer);
            let is_awaiting = this.here == Here::In(Place::Awaiting);
            let known = this.list.ready().map_or(0, Vec::len);
            if range.end + 12 > known {
                this.load_more(cx);
            }
            let rows = range.map(|at| {
                let Some(line) = this.list.ready().and_then(|lines| lines.get(at)) else {
                    let more = div().h(high(lines::HEIGHT)).flex().items_center().justify_center();
                    return more.child(progress_ring("more-mail", px(20.), cx)).into_any_element();
                };
                let is_chosen = this.chosen.contains(&line.id);
                let is_open = this.chosen.is_empty() && open == Some(line.id);
                let labels = labels.iter().filter(|label| line.labels.contains(&label.id) && Some(label.id) != here);
                let labels: Vec<&Label> = labels.collect();
                let look = lines::Look { mine: &mine, labels: &labels, is_chosen, says_to_answer, is_awaiting };
                let is_here = is_open || is_chosen;
                let row = main_row(is_here, cx, |cx| this.row(line, &look, is_here, &now, cx));
                this.placed(line.id, row)
            });
            rows.collect::<Vec<_>>()
        });
        let list = uniform_list("conversations", count + is_more, rows).track_scroll(&self.scroll);
        with_bar(list.size_full().px(px(6.)), &self.scroll).into_any_element()
    }

    fn row(
        &self,
        line: &ThreadLine,
        look: &lines::Look,
        is_selected: bool,
        now: &ZonedDateTime,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = line.id;
        let tool = |name: &'static str, icon: Icon, hint: &'static str, change: Change, cx: &mut Context<Self>| {
            Button::icon_only((name, id.as_u64_pair().1), icon, hint).on_click(cx.listener(
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.change(vec![id], change, window, cx);
                },
            ))
        };
        let is_gone = matches!(self.here, Here::In(Place::Trash | Place::Spam));
        let snooze = (!is_gone).then(|| {
            Button::icon_only(("snooze", id.as_u64_pair().1), Icon::Clock, "Snooze").on_click(cx.listener(
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.ask_until(vec![id], window.mouse_position(), window, cx);
                },
            ))
        });
        let archive = match self.here {
            Here::In(Place::Spam) => tool("inbox", INBOX, "Not spam", Change::Move(FolderRole::Inbox), cx),
            Here::In(Place::Archive | Place::Trash) => {
                tool("inbox", INBOX, "Move to inbox", Change::Move(FolderRole::Inbox), cx)
            }
            _ => tool("archive", Icon::Archive, "Archive", Change::Move(FolderRole::Archive), cx),
        };
        let trash = match is_gone {
            true => Button::icon_only(("erase", id.as_u64_pair().1), ERASE, "Delete permanently").on_click(
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.ask_to_erase(vec![id], window, cx);
                }),
            ),
            false => tool("trash", Icon::Delete, "Move to trash", Change::Move(FolderRole::Trash), cx),
        };
        let read = match line.unread {
            true => tool("read", ENVELOPE_OPEN, "Mark as read", Change::Read(true), cx),
            false => tool("unread", ENVELOPE, "Mark as unread", Change::Read(false), cx),
        };
        let tools = div().flex().child(read).children(snooze).child(archive).child(trash);
        // A click on the picture picks it, the way other mail programs do.
        let choose = cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.choose(id, cx);
        });
        let threads = if look.is_chosen { self.chosen.iter().copied().collect() } else { vec![id] };
        let dragged = DraggedMail { threads, name: mail::subject(&line.subject).into(), held: Point::default() };
        self.keys
            .row(lines::draw(line, look, now, tools, choose, cx), is_selected, cx)
            .on_drag(dragged, |dragged, held, _, cx| {
                let dragged = DraggedMail { held, ..dragged.clone() };
                cx.new(|_| dragged)
            })
            .on_hover(cx.listener(move |this, is_there: &bool, _, cx| this.point_at(id, *is_there, cx)))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.click(id, event, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if !this.chosen.contains(&id) {
                        this.chosen.clear();
                    }
                    let about = if this.chosen.is_empty() { vec![id] } else { this.meant(cx) };
                    let (options, deeds) = this.deeds(&about, cx);
                    let (this, spot) = (cx.weak_entity(), event.position);
                    let pick = move |index: usize, window: &mut Window, cx: &mut App| {
                        let (about, deed) = (about.clone(), deeds[index].clone());
                        let _ = this.update(cx, |this, cx| this.act(about, deed, spot, window, cx));
                    };
                    open_menu(spot, options, pick, window, cx);
                }),
            )
            .into_any_element()
    }
}

/// Where a menu opens that somebody asked for with a key: at the top of the page, near the buttons that do the same.
fn menu_spot(window: &Window, cx: &App) -> Point<Pixels> {
    let page = page_bounds(window, cx);
    point(page.right() - px(300.), page.top() + px(56.))
}

pub(super) fn nothing((title, note): (&'static str, &'static str), cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(px(24.))
        .pb(px(60.))
        .gap(px(4.))
        .text_center()
        .child(div().text_strong(&style).child(title))
        .child(div().text_body(&style).text_color(style.colors.text_secondary).child(note))
        .into_any_element()
}

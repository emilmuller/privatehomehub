//! The conversations in one place, and what somebody writes. The search and its filters are above them.

use super::*;
use crate::when;

impl MailPage {
    /// What the hub needs somebody for, above everything.
    fn needs(&self, mailboxes: &[Mailbox], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let needs = mailboxes.iter().filter_map(|mailbox| {
            let (title, reason, signs_in) = match &mailbox.state {
                MailboxState::SignIn { reason } => ("needs you to sign in again", reason, true),
                MailboxState::Trouble { reason } => ("can't be reached right now", reason, false),
                _ => return None,
            };
            let about = mailbox.clone();
            let notice = Notice::new(Tone::Caution, format!("{} {title}", mailbox.address)).text(reason.clone()).when(
                signs_in,
                |this| {
                    this.child(
                        div().pt(px(8.)).flex().child(
                            Button::new("again", "Sign in again")
                                .on_click(move |_, window, cx| Connect::look_at(about.clone(), true, window, cx)),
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

    pub(super) fn list(&self, mailboxes: &[Mailbox], is_alone: bool, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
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
            Here::In(place) => words::place(place).0.into(),
            Here::Assistant | Here::Settings(_) => return div().into_any_element(),
        };
        let is_of_writing = matches!(self.here, Here::Drafts | Here::Scheduled) && words.is_empty();
        let filter = (!is_of_writing).then(|| {
            let options = Filter::ALL.map(|filter| {
                let picked = Picked::from(filter.name()).icon(filter.icon()).chosen(self.filters.contains(&filter));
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
        let head = match is_alone {
            true => Toolbar::new(title).inner().bare().right(div().children(filter)).into_any_element(),
            false => div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(style.metrics.title_bar_height)
                .pl(px(16.))
                .pr(px(10.))
                .child(drag_area())
                .child(div().relative().flex_1().min_w_0().truncate().text_subtitle(&style).child(title))
                .child(div().relative().occlude().children(filter))
                .into_any_element(),
        };
        let kinds = match place {
            Place::Inbox(kind) => Some(self.kinds(kind, cx)),
            _ => None,
        };
        let needs = self.needs(mailboxes, cx);
        let content = if is_of_writing {
            if self.here == Here::Drafts { self.drafts(cx) } else { self.scheduled(cx) }
        } else {
            match self.list.ready().map(Vec::len) {
                Some(0) if self.filters.contains(&Filter::Unread) && self.filters.len() == 1 && words.is_empty() => {
                    nothing(("No unread mail", "You're all caught up."), cx)
                }
                Some(0) if !self.filters.is_empty() => nothing(("No results", "Try fewer filters."), cx),
                Some(0) => nothing(words::nothing(place), cx),
                Some(count) => self.lines(count, cx),
                None => self.list.show(cx, |_| div().into_any_element()),
            }
        };
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(10.))
                    .px(px(12.))
                    .pb(px(8.))
                    .child(Field::new(&self.search, "Search mail").bare().icon(Icon::Search))
                    .child(smooth("filter-chips").in_gap(px(10.)).children(chips))
                    .children(kinds)
                    .child(smooth("mail-needs").in_gap(px(10.)).children(needs)),
            )
            .child(div().flex_1().min_h_0().child(content).rise(("list", self.turn), 0));
        let on_key = cx.listener(|this, key: &ListKey, window, cx| this.on_key(*key, window, cx));
        let (count, at) = self.rows(cx);
        self.keys
            .around(div(), Rows::new(count, at), move |key, window, cx| on_key(&key, window, cx))
            .size_full()
            .key_context(KEYS)
            .on_action(cx.listener(|this, _: &Next, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &Before, window, cx| this.step(-1, window, cx)))
            .on_action(cx.listener(|this, _: &Archive, window, cx| {
                this.change(this.meant(cx), Change::Move(FolderRole::Archive), window, cx);
            }))
            .on_action(cx.listener(|this, _: &Trash, window, cx| {
                this.change(this.meant(cx), Change::Move(FolderRole::Trash), window, cx);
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
        let names = words::KINDS.map(|kind| match count(kind) {
            0 => SharedString::from(words::kind(kind)),
            count => format!("{}  {count}", words::kind(kind)).into(),
        });
        let at = words::KINDS.iter().position(|kind| Some(*kind) == here).unwrap_or(0);
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let mailbox = this.mailbox;
                this.go_to(Here::In(Place::Inbox(Some(words::KINDS[index]))), mailbox, window, cx);
            });
        };
        let segments = Segmented::of("kinds", names.into(), at, pick);
        let subscriptions = (here == Some(Kind::News)).then(|| {
            let mailbox = self.mailbox;
            Button::icon_only("subscriptions", Icon::Settings, "Manage subscriptions").on_click(cx.listener(
                move |this, _, window, cx| {
                    this.go_to(Here::Settings(Topic::Subscriptions), mailbox, window, cx);
                },
            ))
        });
        div().flex().items_center().justify_between().child(segments).children(subscriptions).into_any_element()
    }

    fn lines(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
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
                let look = lines::Look { mine: &mine, labels: &labels, is_chosen, says_to_answer };
                this.row(line, &look, is_open || is_chosen, &now, cx)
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
        let is_there = |role| {
            let here = (self.here, role);
            matches!(
                here,
                (Here::In(Place::Archive), FolderRole::Archive) | (Here::In(Place::Trash), FolderRole::Trash)
            )
        };
        let snooze = (!is_there(FolderRole::Trash)).then(|| {
            Button::icon_only(("snooze", id.as_u64_pair().1), Icon::Clock, "Snooze").on_click(cx.listener(
                move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.ask_until(vec![id], window.mouse_position(), window, cx);
                },
            ))
        });
        let archive = match is_there(FolderRole::Archive) || is_there(FolderRole::Trash) {
            true => tool("inbox", ENVELOPE, "Move to inbox", Change::Move(FolderRole::Inbox), cx),
            false => tool("archive", Icon::Archive, "Archive", Change::Move(FolderRole::Archive), cx),
        };
        let trash = (!is_there(FolderRole::Trash))
            .then(|| tool("trash", Icon::Delete, "Move to trash", Change::Move(FolderRole::Trash), cx));
        let read = match line.unread {
            true => tool("read", ENVELOPE_OPEN, "Mark as read", Change::Read(true), cx),
            false => tool("unread", ENVELOPE, "Mark as unread", Change::Read(false), cx),
        };
        let tools = div().flex().child(read).children(snooze).child(archive).children(trash);
        // A click on the picture picks it, the way other mail programs do.
        let choose = cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            this.choose(id, cx);
        });
        let threads = if look.is_chosen { self.chosen.iter().copied().collect() } else { vec![id] };
        let dragged = DraggedMail { threads, name: words::subject(&line.subject), held: Point::default() };
        self.keys
            .row(lines::draw(line, look, now, tools, choose, cx), is_selected, cx)
            .on_drag(dragged, |dragged, held, _, cx| {
                let dragged = DraggedMail { held, ..dragged.clone() };
                cx.new(|_| dragged)
            })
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

    fn drafts(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let drafts: Vec<Draft> = self.post.read(cx).open_drafts().cloned().collect();
        if drafts.is_empty() {
            return nothing(("No drafts", "Unsent emails are saved here."), cx);
        }
        let now = ZonedDateTime::now();
        let open = self.writing.as_ref().map(|writing| writing.read(cx).draft.id);
        let rows = drafts.into_iter().enumerate().map(|(turn, draft)| {
            let to = match draft.content.to.is_empty() {
                true => "No recipient".to_owned(),
                false => format!("To {}", words::people(&draft.content.to, &[])),
            };
            let failed = matches!(draft.state, DraftState::Failed { .. });
            let beginning: String = draft.content.text.split_whitespace().take(24).collect::<Vec<_>>().join(" ");
            let subject = words::subject(&draft.content.subject);
            let row = div()
                .id(draft.id)
                .flex()
                .flex_col()
                .flex_none()
                .px(px(14.))
                .py(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().truncate().text_body(&style).child(to))
                        .when(draft.by_ai, |this| this.child(Icon::Assistant.size(px(14.))))
                        .child(
                            div()
                                .flex_none()
                                .text_caption(&style)
                                .child(hub_chat_ui::days::short_time(draft.changed_at, &now)),
                        ),
                )
                .child(div().truncate().text_body(&style).child(subject))
                .child(match failed {
                    true => div().truncate().text_body(&style).text_color(c.critical).child("Not sent"),
                    false => div().truncate().text_body(&style).text_color(c.text_secondary).child(beginning),
                });
            let is_open = open == Some(draft.id);
            self.keys
                .row(row, is_open, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.write(draft.clone(), false, window, cx)))
                .rise(("draft", turn), turn)
                .into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        div()
            .id("drafts")
            .track_scroll(self.keys.scroll())
            .size_full()
            .scrolls()
            .px(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows)
            .into_any_element()
    }

    /// What goes out at a time that somebody chose, the next one first.
    fn scheduled(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let drafts: Vec<(Timestamp, Draft)> =
            self.post.read(cx).scheduled().into_iter().map(|(at, draft)| (at, draft.clone())).collect();
        if drafts.is_empty() {
            return nothing(("No scheduled emails", "Emails you schedule show up here."), cx);
        }
        let rows = drafts.into_iter().enumerate().map(|(turn, (at, draft))| {
            let id = draft.id;
            let subject = words::subject(&draft.content.subject);
            let to = format!("To {}", words::people(&draft.content.to, &[]));
            let this = cx.weak_entity();
            let options = vec![
                Picked::from("Edit").icon(Icon::Edit),
                Picked::from("Change time").icon(Icon::Clock),
                Picked::from("Send now").icon(Icon::Send),
                Picked::from("Cancel and keep as a draft").icon(Icon::Close).divided(),
            ];
            let more = Button::icon_only(("scheduled-more", turn), Icon::More, "More");
            let more = menu(("scheduled-menu", turn), more, Anchor::TopRight, options, move |index, window, cx| {
                let _ = this.update(cx, |this, cx| match index {
                    0 => this.stop_and_open(id, window, cx),
                    1 => this.reschedule(id, window, cx),
                    2 => this.send_scheduled(id, None, cx),
                    _ => this.stop(id, cx),
                });
            });
            let row = div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .pl(px(14.))
                .pr(px(6.))
                .py(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_body(&style).child(to))
                        .child(div().truncate().text_body(&style).child(subject))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_caption(&style)
                                .text_color(c.accent_text)
                                .child(Icon::Clock.size(px(12.)))
                                .child(when::said_of(at)),
                        ),
                )
                .child(more);
            to_go_to(row, false, cx)
                .on_click(cx.listener(move |this, _, window, cx| this.stop_and_open(id, window, cx)))
                .rise(("scheduled", turn), turn)
                .into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        div()
            .id("scheduled")
            .size_full()
            .scrolls()
            .px(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows)
            .into_any_element()
    }

    fn reschedule(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let now = when::now();
        let moments = when::to_send(now);
        let options = when::options("Send later", &moments, now);
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let this = this.clone();
            let then = move |at, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.send_scheduled(id, Some(at), cx));
            };
            when::picked(&moments, index, "Send later", "Schedule", then, window, cx);
        };
        open_menu(window.mouse_position(), options, pick, window, cx);
    }

    /// Lets it go out at another time, or in a moment.
    pub(super) fn send_scheduled(&mut self, id: Uuid, at: Option<Timestamp>, cx: &mut Context<Self>) {
        let remind_at = self.post.read(cx).drafts.iter().find(|draft| draft.id == id).and_then(|draft| draft.remind_at);
        let how = SendDraft { version: None, at, remind_at };
        self.about_draft(async move |session| session.send_mail(id, &how).await.map(drop), cx);
        if at.is_none() {
            gone("Sending…", async move |session: Session| session.stop_mail(id).await.map(drop), cx);
        }
    }

    fn stop(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.about_draft(async move |session| session.stop_mail(id).await.map(drop), cx);
    }

    /// Nothing goes out while somebody still changes it.
    pub(super) fn stop_and_open(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.stop_mail(id).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(draft) => {
                    this.here = Here::Drafts;
                    this.write(draft, false, window, cx);
                }
                Err(error) => {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                }
            })
        })
        .detach();
    }

    fn about_draft<F>(&mut self, call: impl FnOnce(Session) -> F, cx: &mut Context<Self>)
    where
        F: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let answer = online(cx, call(Account::session(cx)));
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                });
            }
        })
        .detach();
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

//! What the texts of a window say to assistive technology, and that they say
//! the same when their views are drawn again from the last frame. See
//! `crate::fast::said`.

use accesskit::{Live, Node, NodeId, Role};

use crate::{
    Context, Entity, FocusHandle, IntoElement, Render, SharedString, StyledText, TestAppContext, Window,
    WindowHandle, div, prelude::*, px,
};

/// Lists in a list, each with rows that are selected.
struct Lists {
    outer: FocusHandle,
    inner: FocusHandle,
    has_menu: bool,
}

impl Render for Lists {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let row = |name: &'static str, list: &FocusHandle| {
            div()
                .id(name)
                .role(Role::ListItem)
                .aria_active_descendant_of(list)
                .child(name)
        };
        let list = |name: &'static str, focus: &FocusHandle| {
            div().id(name).role(Role::List).track_focus(focus)
        };
        list("outer", &self.outer)
            .child(
                list("inner", &self.inner)
                    .child(row("one", &self.inner))
                    .child(row("two", &self.inner)),
            )
            .children(self.has_menu.then(|| {
                let menu = div().id("menu").role(Role::Menu);
                menu.child(div().id("copy").role(Role::MenuItem).aria_focused().child("Copy"))
            }))
            .child(row("three", &self.outer))
            .child(row("four", &self.outer))
    }
}

#[crate::test]
fn the_first_selected_row_stands_for_its_own_list(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, cx| Lists {
        outer: cx.focus_handle(),
        inner: cx.focus_handle(),
        has_menu: false,
    });
    let focused = |cx: &mut TestAppContext, on: fn(&Lists) -> &FocusHandle| {
        let focus = window.read_with(cx, |lists, _| on(lists).clone()).unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.set_a11y_active_for_tests(true);
            window.focus(&focus, cx);
            window.draw(cx).clear(cx);
            // The same drawn from the last frame.
            crate::fast::retained::draw_next_frame(window);
            window.draw(cx).clear(cx);
            let tree = crate::fast::a11y::last_tree(window).unwrap();
            let node = tree.nodes.iter().find(|(id, _)| *id == tree.focus);
            node.unwrap().1.label().unwrap_or_default().to_owned()
        })
        .unwrap()
    };
    assert_eq!(focused(cx, |lists| &lists.inner), "one");
    assert_eq!(focused(cx, |lists| &lists.outer), "three");
    // The keys go to an open menu, wherever the focus is.
    window.update(cx, |lists, _, _| lists.has_menu = true).unwrap();
    assert_eq!(focused(cx, |lists| &lists.inner), "Copy");
}

/// The row of a chat, with what a chat has: who wrote it, the text, a link in
/// it, the initials of whoever wrote it, and a button.
struct Row {
    text: SharedString,
    label: Option<SharedString>,
    hidden: bool,
}

impl Render for Row {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("row")
            .role(Role::ListItem)
            .when_some(self.label.clone(), |this, label| this.aria_label(label))
            .child(div().aria_hidden().child("AB"))
            .child("Alice")
            .child(" · ")
            .child(div().child(StyledText::new(self.text.clone())))
            .child(
                div()
                    .id("link")
                    .role(Role::Link)
                    .aria_label("Open the plan")
                    .child("plan.pdf"),
            )
            .child(div().when(self.hidden, |this| this.invisible()).child("14:05"))
            .child(div().id("reply").role(Role::Button).child("Reply"))
    }
}

struct Page {
    title: SharedString,
    rows: Vec<Entity<Row>>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.title.clone())
            .child("Second line")
            .child(
                div()
                    .id("rows")
                    .role(Role::List)
                    .h(px(60.))
                    .overflow_y_scroll()
                    .children(self.rows.iter().cloned()),
            )
            .child(div().id("notice").role(Role::Status).child("Saved"))
    }
}

fn row(cx: &mut Context<Page>, text: &'static str) -> Entity<Row> {
    cx.new(|_| Row {
        text: text.into(),
        label: None,
        hidden: false,
    })
}

fn open(cx: &mut TestAppContext) -> WindowHandle<Page> {
    let window = cx.add_window(|_, cx| Page {
        title: "Chats".into(),
        rows: vec![row(cx, "Are you coming?"), row(cx, "Yes")],
    });
    cx.update_window(window.into(), |_, window, _| {
        window.set_a11y_active_for_tests(true)
    })
    .unwrap();
    window
}

/// The nodes of the window, from the first to the last, after drawing it.
fn nodes(cx: &mut TestAppContext, window: WindowHandle<Page>) -> Vec<(NodeId, Node)> {
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        let tree = crate::fast::a11y::last_tree(window).expect("accessibility is active");
        let find = |id| &tree.nodes.iter().find(|(node, _)| *node == id).unwrap().1;
        let mut out = Vec::new();
        let mut open = vec![crate::window::a11y::ROOT_NODE_ID];
        while let Some(id) = open.pop() {
            let node = find(id);
            open.extend(node.children().iter().rev());
            out.push((id, node.clone()));
        }
        assert_eq!(out.len(), tree.nodes.len());
        out
    })
    .unwrap()
}

/// What they say, a line each: the role, the name and the description.
fn said(cx: &mut TestAppContext, window: WindowHandle<Page>) -> Vec<String> {
    let nodes = nodes(cx, window);
    let lines = nodes.iter().map(|(_, node)| {
        let mut line = format!("{:?}", node.role());
        for words in [node.label(), node.value(), node.description()] {
            line += " | ";
            line += words.unwrap_or_default();
        }
        line.trim_end_matches([' ', '|']).to_owned()
    });
    lines.collect()
}

const ALICE: [&str; 7] = [
    "ListItem | Alice, Are you coming? Open the plan, 14:05",
    "Label |  | Alice",
    "Label |  | Are you coming?",
    "Link | Open the plan |  | plan.pdf",
    "Label |  | 14:05",
    "Button | Reply",
    "ListItem | Alice, Yes, Open the plan, 14:05",
];

#[crate::test]
fn text_says_itself(cx: &mut TestAppContext) {
    let window = open(cx);
    let said = said(cx, window);
    assert_eq!(said[..4], ["Window", "Label |  | Chats", "Label |  | Second line", "List"]);
    assert_eq!(said[4..11], ALICE);
    assert_eq!(said.last().unwrap(), "Status | Saved");
    let nodes = nodes(cx, window);
    assert_eq!(nodes.last().unwrap().1.live(), Some(Live::Polite));
    let bounds = nodes[1].1.bounds().unwrap();
    assert!(bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0);
}

#[crate::test]
fn a_name_is_kept_and_the_rest_is_the_description(cx: &mut TestAppContext) {
    let window = open(cx);
    let name = |cx: &mut TestAppContext, name: Option<&'static str>, text: &'static str| {
        window
            .update(cx, |page, _, cx| {
                page.rows[0].update(cx, |row, cx| {
                    row.label = name.map(Into::into);
                    row.text = text.into();
                    cx.notify();
                })
            })
            .unwrap();
    };
    name(cx, Some("Alice: Are you coming?"), "Are you coming?");
    let named = "ListItem | Alice: Are you coming? |  | Open the plan, 14:05";
    assert_eq!(said(cx, window)[4], named);
    // Drawn again from the last frame, more than once.
    for _ in 0..3 {
        window.update(cx, |_, _, cx| cx.notify()).unwrap();
        assert_eq!(said(cx, window)[4], named);
    }
    name(cx, None, "No");
    assert_eq!(said(cx, window)[4], "ListItem | Alice, No, Open the plan, 14:05");
}

#[crate::test]
fn hidden_text_is_not_said_until_it_is_shown(cx: &mut TestAppContext) {
    let window = open(cx);
    for hidden in [true, false] {
        window
            .update(cx, |page, _, cx| {
                page.rows[0].update(cx, |row, cx| {
                    row.hidden = hidden;
                    cx.notify();
                })
            })
            .unwrap();
        let said = said(cx, window);
        assert_eq!(said[4].contains("14:05"), !hidden);
        assert_eq!(said[8] == "Label |  | 14:05", !hidden);
        // The other row is drawn from the last frame.
        assert!(said.contains(&ALICE[6].to_owned()));
    }
}

#[crate::test]
fn a_text_keeps_its_node(cx: &mut TestAppContext) {
    let window = open(cx);
    let before = nodes(cx, window);
    window
        .update(cx, |page, _, cx| {
            page.title = "All chats".into();
            cx.notify();
        })
        .unwrap();
    let after = nodes(cx, window);
    let ids = |nodes: &[(NodeId, Node)]| nodes.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    assert_eq!(ids(&after), ids(&before));
    assert_eq!(after[1].1.value(), Some("All chats"));
}

#[crate::test]
fn an_announcement_is_read_once_and_goes(cx: &mut TestAppContext) {
    let window = open(cx);
    said(cx, window);
    let announce = |cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, _| window.announce("Alice: Hello"))
            .unwrap();
        let nodes = nodes(cx, window);
        let (id, node) = nodes.last().unwrap();
        assert_eq!(node.value(), Some("Alice: Hello"));
        assert_eq!(node.live(), Some(Live::Polite));
        *id
    };
    // The same words twice are two announcements.
    assert_ne!(announce(cx), announce(cx));
}

/// A row with nothing but buttons is called what they are called, or nobody
/// would know that they got there.
struct Buttons;

impl Render for Buttons {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let button = |name: &'static str| div().id(name).role(Role::Button).child(name);
        let row = |name: &'static str| div().id(name).role(Role::ListItem);
        div()
            .child(row("only").child(button("Details")).child(button("Try again")))
            .child(row("words").child("An answer").child(button("Copy")))
    }
}

#[crate::test]
fn a_row_of_buttons_is_called_what_they_are(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, _| Buttons);
    let rows = cx
        .update_window(window.into(), |_, window, cx| {
            window.set_a11y_active_for_tests(true);
            window.draw(cx).clear(cx);
            crate::fast::retained::draw_next_frame(window);
            window.draw(cx).clear(cx);
            let tree = crate::fast::a11y::last_tree(window).unwrap();
            let rows = tree.nodes.iter().filter(|(_, node)| node.role() == Role::ListItem);
            let mut rows: Vec<_> = rows.filter_map(|(_, row)| Some(row.label()?.to_owned())).collect();
            rows.sort();
            rows
        })
        .unwrap();
    assert_eq!(rows, ["An answer", "Details, Try again"]);
}

/// A long list that is on its way to a row and doesn't draw it yet.
struct Glides {
    focus: FocusHandle,
    at: Option<&'static str>,
    drawn: Vec<&'static str>,
}

impl Render for Glides {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rows = self.drawn.iter().map(|name| {
            let row = div().id(*name).role(Role::ListItem).child(*name);
            match self.at == Some(*name) {
                true => row.aria_active_descendant_of(&self.focus),
                false => row,
            }
        });
        let list = div().id("messages").role(Role::List).track_focus(&self.focus);
        list.aria_stays_at_row(self.at.is_some()).children(rows)
    }
}

#[crate::test]
fn a_list_stays_at_its_row_until_the_next_one_is_drawn(cx: &mut TestAppContext) {
    let window = cx.add_window(|_, cx| Glides {
        focus: cx.focus_handle(),
        at: Some("first"),
        drawn: vec!["first", "second"],
    });
    let focused = |cx: &mut TestAppContext, at: Option<&'static str>, drawn: &[&'static str]| {
        window
            .update(cx, |page, window, cx| {
                page.at = at;
                page.drawn = drawn.to_vec();
                window.set_a11y_active_for_tests(true);
                window.focus(&page.focus, cx);
                cx.notify();
            })
            .unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            let tree = crate::fast::a11y::last_tree(window).unwrap();
            let node = tree.nodes.iter().find(|(id, _)| *id == tree.focus);
            let (id, node) = node.unwrap();
            assert!(tree.nodes.iter().any(|(_, node)| node.children().contains(id)));
            node.label().unwrap_or("the list").to_owned()
        })
        .unwrap()
    };
    assert_eq!(focused(cx, Some("first"), &["first", "second"]), "first");
    // On the way to the last one, the first is still there and then it isn't.
    assert_eq!(focused(cx, Some("last"), &["first", "second"]), "first");
    assert_eq!(focused(cx, Some("last"), &["second"]), "first");
    assert_eq!(focused(cx, Some("last"), &["second"]), "first");
    assert_eq!(focused(cx, Some("last"), &["last"]), "last");
    // It was drawn for one frame, before the list began to glide there.
    assert_eq!(focused(cx, Some("last"), &["second"]), "last");
    assert_eq!(focused(cx, None, &["second"]), "the list");
    assert_eq!(focused(cx, Some("first"), &["second"]), "the list");
}

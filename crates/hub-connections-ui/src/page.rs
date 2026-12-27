use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window, div, px};
use hub_accounts_ui::AccountList;
use hub_app::{Account, AnyConnected};
use hub_apps_ui::AppList;
use hub_chat_ui::Websites;
use hub_connectors_ui::{Chosen, ConnectorList, Finder};
use hub_house_ui::PluginList;
use hub_import_ui::PhotoSources;
use hub_ui::{Button, Icon, PAGE_EDGE, Scrolls, Toolbar, intro, page_column, progress_ring, screen};

use crate::add;

pub struct Page {
    kinds: Vec<AnyConnected>,
    /// For whoever has not connected anything. The others get it in a dialog.
    finder: Entity<Finder>,
}

impl Page {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kinds = Self::kinds(cx);
        for kind in &kinds {
            kind.follow(cx);
        }
        let finder = cx.new(|cx| Finder::for_connections(kinds.clone(), window, cx));
        cx.subscribe_in(&finder, window, |_, _, Chosen(hit): &Chosen, window, cx| {
            let hit = hit.clone();
            // A dialog reads the window, so it opens when this update is over.
            window.defer(cx, move |window, cx| hit.connect(window, cx));
        })
        .detach();
        Self { kinds, finder }
    }

    /// In the order in which people see them.
    fn kinds(cx: &mut Context<Self>) -> Vec<AnyConnected> {
        let is_in_charge = cx.global::<Account>().me.role.is_in_charge();
        let mut kinds: Vec<AnyConnected> = vec![cx.new(AccountList::new).into(), cx.new(PhotoSources::new).into()];
        if is_in_charge {
            kinds.push(cx.new(PluginList::new).into());
        }
        kinds.extend([cx.new(ConnectorList::new).into(), cx.new(Websites::new).into(), cx.new(AppList::new).into()]);
        kinds
    }

    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kinds = self.kinds.clone();
        window.defer(cx, move |window, cx| add::add(kinds, window, cx));
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_loading = self.kinds.iter().any(|kind| kind.is_empty(cx).is_none());
        let there: Vec<_> = self.kinds.iter().filter(|kind| kind.is_empty(cx) == Some(false)).collect();
        let add = Button::new("add", "Add connection").primary().icon(Icon::Add);
        let add = add.on_click(cx.listener(|this, _, window, cx| this.add(window, cx)));
        let mut toolbar = Toolbar::new("Connections");
        let column = page_column().gap(px(16.));
        let content = match (&there[..], is_loading) {
            ([], true) => {
                let ring = progress_ring("loading", px(24.), cx);
                column.child(div().flex().justify_center().pt(px(40.)).child(ring))
            }
            ([], false) => column.child(self.finder.clone()),
            (there, _) => {
                toolbar = toolbar.right(add);
                let words = "Everything your hub is connected to, and who can use it.";
                column.child(intro(words, cx)).children(there.iter().map(|kind| kind.view.clone()))
            }
        };
        let content =
            div().id("connections").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(36.)).child(content);
        screen(toolbar, content, cx)
    }
}

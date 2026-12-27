//! Everything that the hub is connected with, on one page: accounts, photo libraries, the smart home, the services of the
//! assistant, and the apps that use the hub.
//!
//! Every kind is a [`Connected`](hub_app::Connected) in the crate that knows it. Another one goes into [`Page::kinds`], and
//! "Add connection" then finds what it offers.

mod add;
mod page;

use gpui_kit::Entity;
use gpui_kit::{App, Window};
use hub_app::{CONNECTIONS as ID, Part, Section, Seen, keep_in};
use hub_ui::Icon;

use page::Page;

pub const CONNECTIONS: Section =
    Section::new(ID, "Connections", Icon::Named("plug"), |window, cx| page(window, cx).into())
        .seen(Seen::Each)
        .about("Accounts, services, devices and apps your hub works with")
        .setting()
        .also("integrations, link account, tilkoblinger")
        .parts(&[
            Part::of("Add connection", Icon::Add).also("connect something, link account, koble til").entered(
                |window, cx| {
                    page(window, cx).update(cx, |page, cx| page.add(window, cx));
                },
            ),
            Part::of("Accounts", Icon::Named("at-sign")),
            Part::of("Email accounts", Icon::Named("mail"))
                .titled("Accounts")
                .also("connect gmail, connect outlook, hotmail, icloud mail, email address, epostkonto"),
            Part::of("Calendar accounts", Icon::Calendar)
                .titled("Accounts")
                .also("google calendar, outlook calendar, icloud calendar, apple calendar, sync calendar"),
            Part::of("Immich", Icon::Photos).titled("Photos"),
            Part::of("Plugins", Icon::Named("puzzle"))
                .titled("Smart home and other plugins")
                .also("home assistant, add lights, smart home, extensions")
                .for_administrators(),
            Part::of("Connectors", Icon::Named("link-place")),
            Part::of("MCP servers", Icon::Server).titled("Connectors"),
            Part::of("Signed-in websites", Icon::Globe),
            Part::of("Connected apps", Icon::Named("plug")).titled("Apps that use your hub"),
            Part::of("App passwords", Icon::Key)
                .titled("Apps that use your hub")
                .also("calendar on my phone, caldav, webdav, favorite calendar app"),
            Part::of("Server addresses", Icon::Server).titled("Apps that use your hub"),
        ]);

fn page(window: &mut Window, cx: &mut App) -> Entity<Page> {
    keep_in(window, cx, Page::new)
}

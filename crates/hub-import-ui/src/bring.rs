use gpui_kit::prelude::*;
use hub_app::{Section, Seen, keep};
use hub_client::protocol::Audience;
use hub_ui::Icon;

use crate::{importer::Importer, page::Bring};

pub const BRING: Section =
    Section::new(hub_app::BRING, "Import", Icon::Named("package"), |_, cx| cx.new(Bring::new).into())
        .seen(Seen::By(Audience::Private, &[(Icon::Edit, "What you import is private until you share it.")]))
        .setting()
        .also("move from google photos, move from facebook, google takeout, bring my old photos, whatsapp, icloud, import contacts, flytte fra")
        // What was interrupted goes on by itself.
        .starts(|cx| {
            keep(cx, Importer::new);
        });

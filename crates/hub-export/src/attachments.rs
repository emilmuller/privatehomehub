//! What is attached to what. People get a table that says where in the export each of them is.

use std::{collections::HashMap, path::Path};

use hub_client::{
    Error,
    protocol::{
        Audience,
        attachments::{Attached, WithAttachments},
        data::{ATTACHED, FilesCopy},
    },
};
use uuid::Uuid;

use crate::{Export, data::Table, json};

impl Export<'_> {
    pub async fn attachments(&mut self, to: &Path, exact: &Path, files: &FilesCopy) -> Result<(), Error> {
        let mut all = self.session.all_attachments().await?;
        for with in &mut all {
            with.attachments.retain(|attachment| self.wanted.shared || attachment.audience != Audience::Home);
        }
        all.retain(|with| !with.attachments.is_empty());
        if all.is_empty() {
            return Ok(());
        }
        let places: HashMap<Uuid, &str> = files.files.iter().map(|file| (file.id, file.path.as_str())).collect();
        self.write(to.join("Attachments.csv"), readable(&all, &places).written()).await?;
        self.write(exact.join(ATTACHED), json(&all)?).await
    }
}

fn readable(all: &[WithAttachments], places: &HashMap<Uuid, &str>) -> Table {
    let mut table = Table::new(&["Attached to", "Attachment", "Location"]);
    for WithAttachments { thing, attachments } in all {
        for attachment in attachments {
            let place = match &attachment.what {
                Attached::Thing(found) => places.get(&found.id).copied().unwrap_or_default(),
                Attached::Web { address, .. } => address,
            };
            table.add([thing.title.as_str(), attachment.what.name(), place].map(str::to_owned));
        }
    }
    table
}

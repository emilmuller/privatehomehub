//! Puts a page together for another home, and says what would leave this one.

use std::collections::BTreeSet;

use hub_home::{Asking, Home, own_tables, reads};
use hub_protocol::{
    Audience,
    add_ons::{
        ADD_ONS, Arrived, Contents, FORMAT, LARGEST_PACKAGE, LONGEST_NOTE, Package, PackedElement, Recipient,
        SendAddOn, Sendable, TableWords,
    },
    features::private_in,
};
use hub_screens::Parts;
use serde_json::Value;
use uuid::Uuid;

use crate::{AddOns, AddOnsError, Result, Sent, needs, tables};

fn refuse<T>(why: impl Into<String>) -> Result<T> {
    Err(AddOnsError::Refused(why.into()))
}

/// The same for the same package, so that nothing goes that somebody has not looked at.
fn mark(package: &Package) -> String {
    let written = serde_json::to_vec(package).unwrap_or_default();
    blake3::hash(&written).to_hex()[..32].to_owned()
}

/// What is in a package, for people.
pub fn contents(package: &Package) -> Contents {
    let words = |name: &str| name.replace('_', " ");
    let tables = package.tables.iter().map(|table| TableWords {
        name: words(&table.name),
        columns: table.columns.iter().map(|column| words(&column.name)).collect(),
    });
    let elements = package.elements.iter().map(|element| format!("\n\n// {}\n{}", element.name, element.program));
    Contents {
        name: package.name.clone(),
        icon: package.icon.clone(),
        about: package.about.clone(),
        needs: package.needs.clone(),
        tables: tables.collect(),
        kinds: package.kinds.iter().map(|kind| words(kind)).collect(),
        libraries: Vec::from_iter::<BTreeSet<_>>(
            package.libraries.iter().flatten().filter_map(|written| hub_libraries::library_name(written)).collect(),
        ),
        program: std::iter::once(package.program.clone()).chain(elements).collect(),
    }
}

/// The same for one that this hub cannot read.
pub fn unreadable(arrived: &Arrived, package: &Value) -> Contents {
    Contents {
        name: arrived.name.clone(),
        icon: arrived.icon.clone(),
        about: arrived.about.clone(),
        needs: vec![],
        tables: vec![],
        kinds: vec![],
        libraries: vec![],
        program: package["program"].as_str().unwrap_or_default().to_owned(),
    }
}

impl AddOns {
    /// What would leave the home if somebody sent this page.
    pub async fn sendable(&self, me: Asking, screen: Uuid) -> Result<Sendable> {
        let package = self.pack(me, screen).await?;
        let homes = &self.0.setup.homes;
        let to = homes.connected().into_iter().map(|home| Recipient {
            can_take_it: homes.knows(home.id, ADD_ONS),
            id: home.id,
            name: home.name,
        });
        let known = self.0.setup.features.private_words().await.map_err(AddOnsError::from)?;
        // All of it, also what the lists for people leave out.
        let written = serde_json::to_string(&package).unwrap_or_default();
        Ok(Sendable {
            contents: contents(&package),
            to: to.collect(),
            private: private_in(&written, &known),
            mark: mark(&package),
        })
    }

    /// Sends a copy, once the other home can be reached.
    pub async fn send(&self, me: Asking, SendAddOn { screen, home, note, mark: seen }: SendAddOn) -> Result<()> {
        let package = self.pack(me, screen).await?;
        if mark(&package) != seen {
            return refuse("This page has just been changed. Look at what would be sent once more");
        }
        let homes = &self.0.setup.homes;
        let Some(to) = homes.connected().into_iter().find(|known| known.id == home) else {
            return refuse("This home isn't connected any more");
        };
        if !homes.knows(home, ADD_ONS) {
            return refuse(format!("{} needs a newer version of the hub to receive add-ons", to.name));
        }
        let note: String = note.trim().chars().take(LONGEST_NOTE).collect();
        let name = package.name.clone();
        let sent = Sent { note, package: serde_json::to_value(package).unwrap_or_default() };
        homes.post_later(home, "/add-ons", &sent).await?;
        homes.sent(me.user, [home], &hub_homes::Parcel::AddOn { page: name });
        Ok(())
    }

    async fn pack(&self, me: Asking, screen: Uuid) -> Result<Package> {
        let family = &self.0.setup.home;
        let Parts { audience, home, row, elements } = self.0.setup.screens.parts(me, screen).await?;
        if row.add_on().is_some() {
            return refuse(format!("“{}” is from another home. Ask them to send it", row.name));
        }
        if !row.brings().page {
            return refuse("Only pages can be sent to another home");
        }
        if row.broken.is_some() {
            return refuse(format!("“{}” has an error at the moment. Have it repaired first", row.name));
        }
        let programs = std::iter::once(&row).chain(elements.iter().map(|(_, element)| element));
        let code = programs.map(|one| one.code.as_str()).collect::<Vec<_>>().join("\n\n");

        let own = own_tables(&home, &code).await?;
        let mut named = reads::all_in(&home, &code).await?;
        let mut kinds = known_kinds(&home).await?;
        let has_family = audience != Audience::Home
            && (code.contains("family_sql") || elements.iter().any(|(of, _)| *of == Audience::Home));
        if has_family {
            if let Some(table) = own_tables(family, &code).await?.first() {
                let table = table.replace('_', " ");
                return refuse(format!(
                    "This page also uses the table “{table}”, which belongs to everyone at home, so it can't be sent on \
                     its own"
                ));
            }
            named.tables.extend(reads::all_in(family, &code).await?.tables);
            kinds.extend(known_kinds(family).await?);
        }
        if let Some(name) = named.views.iter().chain(&named.functions).next() {
            return refuse(format!(
                "This page uses “{name}” from your database, which can't be sent to another home yet"
            ));
        }
        if code.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|word| word == "attributes") {
            return refuse("This page saves details in the shared table of all things, which add-ons can't use");
        }
        let theirs = needs::kinds_in(&code, &kinds);
        let (of_hub, kinds) = theirs.into_iter().partition(|kind| needs::is_of_the_hub(kind));
        let others = named.tables.into_iter().filter(|table| !own.contains(table)).collect();
        let needs = needs::needs(&code, &others, &of_hub)
            .or_else(|what| refuse(format!("This page uses {what}, which add-ons can't do yet")))?;

        let tables = tables::describe(&mut *home.connection().await?, &own).await?;
        tables::check(&tables).or_else(refuse)?;
        let elements = elements.into_iter().filter_map(|(_, row)| {
            let element = row.brings().element?;
            Some(PackedElement { name: row.name, tag: element.tag, program: row.code, example: element.example })
        });
        let package = Package {
            format: FORMAT,
            id: screen,
            name: row.name,
            icon: row.icon,
            about: row.about,
            program: row.code,
            elements: elements.collect(),
            tables,
            kinds: Vec::from_iter::<BTreeSet<String>>(kinds),
            needs,
            libraries: self.0.setup.libraries.used_in(&code).await?,
        };
        if serde_json::to_vec(&package).is_ok_and(|all| all.len() > LARGEST_PACKAGE) {
            return refuse("This page is too large to be sent to another home");
        }
        Ok(package)
    }
}

/// The kinds of things that are there.
pub async fn known_kinds(home: &Home) -> Result<BTreeSet<String>> {
    let kinds: Vec<String> =
        sqlx::query_scalar("select distinct kind from entities").fetch_all(&mut *home.connection().await?).await?;
    Ok(kinds.into_iter().collect())
}

//! Who the family calls when something is the matter, and whom Bob knows from work and tennis. None of the numbers can belong to anybody.

use hub_client::{
    Session,
    protocol::{
        Audience,
        contacts::{Contact, Way, Ways},
    },
};
use jiff::civil::{Date, date};

use crate::family::Family;

struct Known {
    name: &'static str,
    about: &'static str,
    phones: &'static [(&'static str, &'static str)],
    email: &'static str,
    address: &'static str,
    link: &'static str,
    birthday: Option<Date>,
}

const NOBODY: Known = Known { name: "", about: "", phones: &[], email: "", address: "", link: "", birthday: None };

const FOR_ALL: &[Known] = &[
    Known {
        name: "Dr. Ingrid Moe",
        about: "Our family doctor\nPhones are open from 8:00 to 11:30.",
        phones: &[("Office", "+47 00 00 01 42"), ("Out of hours", "+47 00 00 01 43")],
        address: "Stasjonsveien 3, Oslo",
        ..NOBODY
    },
    Known {
        name: "Nordvang School",
        about: "Leo is in class 3B, Emma in 9A",
        phones: &[("Office", "+47 00 00 02 10"), ("After-school club", "+47 00 00 02 15")],
        email: "office@nordvang-school.example",
        address: "Stasjonsveien 14, Oslo",
        link: "https://nordvang-school.example",
        ..NOBODY
    },
    Known {
        name: "Nora",
        about: "Emma's piano teacher",
        phones: &[("", "+47 00 00 03 77")],
        email: "nora@piano.example",
        birthday: Some(date(1991, 1, 19)),
        ..NOBODY
    },
    Known {
        name: "Selma Vik",
        about: "Babysitter, free on weekends",
        phones: &[("", "+47 00 00 04 08")],
        birthday: Some(date(2007, 3, 2)),
        ..NOBODY
    },
    Known {
        name: "Vestby Plumbing",
        about: "Installed the boiler in 2021",
        phones: &[("Emergency", "+47 00 00 05 60")],
        email: "post@vestby-plumbing.example",
        ..NOBODY
    },
];

const OF_BOB: &[Known] = &[
    Known {
        name: "Erik Lund",
        about: "Plays tennis on Thursdays",
        phones: &[("", "+47 00 00 06 21")],
        email: "erik.lund@havna.example",
        ..NOBODY
    },
    Known {
        name: "Maja Strand",
        about: "Works with me at Havna",
        phones: &[("Work", "+47 00 00 06 44")],
        email: "maja.strand@havna.example",
        birthday: Some(date(1988, 1, 8)),
        ..NOBODY
    },
];

pub async fn save(family: &Family) -> anyhow::Result<()> {
    add(&family.bob, Audience::Home, FOR_ALL).await?;
    add(&family.bob, Audience::Private, OF_BOB).await?;
    // How those reach each other who live here.
    for (session, phone) in [(&family.bob, "+47 00 00 07 01"), (&family.alice, "+47 00 00 07 02")] {
        let ways = Ways { phones: vec![way("Mobile", phone)], ..Ways::default() };
        session.save_ways(session.me().await?.person.id, &ways).await?;
    }
    Ok(())
}

async fn add(session: &Session, audience: Audience, some: &[Known]) -> anyhow::Result<()> {
    for known in some {
        let one = |value: &str| (!value.is_empty()).then(|| way("", value)).into_iter().collect();
        let contact = Contact {
            audience,
            name: known.name.into(),
            about: known.about.into(),
            birthday: known.birthday,
            ways: Ways {
                phones: known.phones.iter().map(|(label, value)| way(label, value)).collect(),
                emails: one(known.email),
                addresses: one(known.address),
                links: one(known.link),
            },
            ..Contact::new()
        };
        session.save_contact(&contact).await?;
    }
    Ok(())
}

fn way(label: &str, value: &str) -> Way {
    Way { label: label.into(), value: value.into() }
}

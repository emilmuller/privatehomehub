//! What needs somebody. Everything that matters is offered on its own, and of what is only good to know, the first.

use hub_notice::{Answer, Asked, Notices};
use hub_protocol::{
    front::{HomeKind, HomeSize, HomeThing},
    notices::{Notice, Weight},
};

use crate::{Offer, Offers, Worth};

/// More would be a list of worries.
const MOST: usize = 4;

impl Offers for Notices {
    fn name(&self) -> &'static str {
        "notices"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async {
            let notices = self.of(asked).await.map_err(|error| error.to_string())?;
            Ok(all(&notices))
        })
    }
}

/// They are in order already.
pub fn all(notices: &[Notice]) -> Vec<Offer> {
    let (matter, note): (Vec<_>, Vec<_>) =
        notices.iter().filter(|notice| !notice.private).partition(|notice| notice.weight > Weight::Note);
    let mut offers: Vec<Offer> = matter.into_iter().take(MOST).chain(note.into_iter().take(1)).map(offer).collect();
    let private = notices.iter().filter(|notice| notice.private && notice.weight > Weight::Note).count();
    if private > 0 {
        let why = match private {
            1 => "1 private item needs attention".to_owned(),
            many => format!("{many} private items need attention"),
        };
        let offer = Offer::new(HomeKind::Private, "Private items", &[HomeSize::Small]);
        offers.push(offer.facts(why.clone()).worth(Worth::Matters, why));
    }
    offers
}

fn offer(notice: &Notice) -> Offer {
    let (worth, sizes, why): (_, &'static [HomeSize], _) = match notice.weight {
        Weight::Danger => (Worth::Danger, &[HomeSize::Large], "Warnings about danger always come first"),
        Weight::Urgent => (Worth::Urgent, &[HomeSize::Medium], "Urgent items are always shown"),
        Weight::Matters => (Worth::Matters, &[HomeSize::Medium, HomeSize::Small], "This needs attention"),
        Weight::Note => (Worth::Usual, &[HomeSize::Small, HomeSize::Medium], "This is good to know today"),
    };
    let says = if notice.text.is_empty() { notice.title.clone() } else { format!("{}. {}", notice.title, notice.text) };
    Offer::new(HomeThing::new(HomeKind::Notice, &notice.id), notice.title.clone(), sizes)
        .sort(format!("notice:{}", notice.kind))
        .facts(says)
        .worth(worth, why)
        .tells(notice.about.clone())
}

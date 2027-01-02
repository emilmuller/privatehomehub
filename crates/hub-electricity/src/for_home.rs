//! What there is to say about the price on Home, for whoever wants to have it there.

use hub_front::{Offer, Offers};
use hub_notice::{Answer, Asked};
use hub_protocol::front::{HomeKind, HomeSize};
use jiff::SignedDuration;

use crate::ElectricityService;

impl Offers for ElectricityService {
    fn name(&self) -> &'static str {
        "electricity"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async {
            let now = self.prices(asked.now, asked.now + SignedDuration::from_secs(1));
            let Some(contract) = now.contract else { return Ok(vec![]) };
            let facts = now.prices.first().map(|span| {
                format!("Electricity costs {:.2} {} per kilowatt-hour now", span.price(), contract.currency)
            });
            let sizes = &[HomeSize::Small, HomeSize::Medium];
            let offer = Offer::new(HomeKind::Electricity, "Electricity price", sizes);
            Ok(vec![offer.facts(facts.unwrap_or_default()).only_wanted()])
        })
    }
}

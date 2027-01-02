//! What electricity costs at home, and what each device used of it. Follow the topic `electricity`.

use hub_protocol::electricity::{ContractChoices, Electricity, ElectricityUse, HomeMeter, SaveContract};
use jiff::Timestamp;
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

impl Session {
    /// What the home pays, and what a kilowatt-hour costs between two moments. A hub before 0.5.0 doesn't know it.
    pub async fn electricity(&self, from: Timestamp, until: Timestamp) -> Result<Electricity, Error> {
        let between = [("from", from), ("until", until)];
        read(self.send(Method::GET, "/electricity", |request| request.query(&between)).await?).await
    }

    /// What people can choose from when they enter what the home pays.
    pub async fn electricity_choices(&self) -> Result<ContractChoices, Error> {
        self.get("/electricity/choices").await
    }

    pub async fn save_electricity(&self, contract: &SaveContract) -> Result<(), Error> {
        self.send(Method::PUT, "/electricity", |request| request.json(contract)).await.map(drop)
    }

    pub async fn forget_electricity(&self) -> Result<(), Error> {
        self.send(Method::DELETE, "/electricity", |request| request).await.map(drop)
    }

    /// Which device measures what the whole home uses. Without one, only what the devices measured is known.
    pub async fn set_home_meter(&self, device: Option<Uuid>) -> Result<(), Error> {
        self.send(Method::PUT, "/electricity/meter", |request| request.json(&HomeMeter { device })).await.map(drop)
    }

    /// What each device used between two moments, in so many parts of the same length.
    pub async fn electricity_use(
        &self,
        from: Timestamp,
        until: Timestamp,
        columns: u32,
    ) -> Result<ElectricityUse, Error> {
        let asked = [("from", from.to_string()), ("until", until.to_string()), ("columns", columns.to_string())];
        read(self.send(Method::GET, "/electricity/use", |request| request.query(&asked)).await?).await
    }
}

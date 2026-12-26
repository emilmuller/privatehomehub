use hub_protocol::{
    Audience,
    data::{BroughtData, DataCopy},
};
use reqwest::Method;

use crate::{Error, Session, hub::read};

impl Session {
    /// Everything in the database of some people, for whoever takes their things out of the hub.
    pub async fn take_data(&self, of: Audience) -> Result<DataCopy, Error> {
        read(self.send_large(Method::GET, &format!("/data/{of}"), |request| request).await?).await
    }

    /// Brings what was in the database of another hub. From now on, those in `to` see it. Doing it again only adds what is
    /// new.
    pub async fn bring_data(&self, copy: &DataCopy, to: Audience) -> Result<BroughtData, Error> {
        let build = |request: reqwest::RequestBuilder| request.query(&[("to", to.to_string())]).json(copy);
        read(self.send_large(Method::POST, "/data", build).await?).await
    }
}

//! Keeps the smart home up to date about the weather. Automations go by it, and rooms begin to heat earlier when it's cold.

use std::{sync::Arc, time::Duration};

use futures::future::BoxFuture;
use hub_house_line::Ask;
use hub_live::Changed;
use hub_plugins::FromRules;
use hub_protocol::weather::WeatherHour;
use serde_json::Value;
use tokio::{sync::broadcast::error::RecvError, time::MissedTickBehavior};

use crate::{Automations, Result};

/// The weather at a latitude and a longitude, as the hub has it. Empty if nobody knows, or if the owner doesn't want the hub
/// to ask for it.
pub type Forecast = Arc<dyn Fn(f64, f64) -> BoxFuture<'static, Vec<WeatherHour>> + Send + Sync>;

/// A new forecast is news for everybody. This is for when nobody has looked at the weather for a while.
const AGAIN: Duration = Duration::from_secs(30 * 60);

impl Automations {
    /// For as long as the hub runs.
    pub async fn say_weather(self, forecast: Forecast) {
        let (mut news, mut from_rules) = (self.0.live.listen_for_all(), self.0.plugins.from_rules());
        let mut again = tokio::time::interval(AGAIN);
        again.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut said = None;
        loop {
            tokio::select! {
                changed = news.next() => match changed {
                    None => return,
                    Some(Changed::Topics(topics)) if !topics.contains("weather") && !topics.contains("places") => continue,
                    Some(_) => {}
                },
                one = from_rules.recv() => match one {
                    // It may be another one than before.
                    Ok(FromRules::Connected) => said = None,
                    Ok(_) | Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                },
                _ = again.tick() => {}
            }
            if !self.0.plugins.is_smart_home_there() {
                continue;
            }
            match self.weather_if_new(&forecast, &mut said).await {
                Ok(()) => {}
                Err(error) => tracing::warn!("The weather can't be told to the smart home: {error}"),
            }
        }
    }

    async fn weather_if_new(&self, forecast: &Forecast, said: &mut Option<Vec<WeatherHour>>) -> Result<()> {
        let hours = match self.0.family.location().await? {
            Some(home) => forecast(home.latitude, home.longitude).await,
            None => Vec::new(),
        };
        if said.as_ref() != Some(&hours) {
            self.0.plugins.ask_smart_home::<Value>(&Ask::Weather { hours: hours.clone() }).await?;
            *said = Some(hours);
        }
        Ok(())
    }
}

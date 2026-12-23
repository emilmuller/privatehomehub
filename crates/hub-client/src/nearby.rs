//! Finds hubs on the same network. They say that they are there with DNS-SD over multicast DNS, the way printers do.
//!
//! Anybody on the network can claim to be a hub. That does no harm: a hub proves with every connection that it holds
//! its key, and signing in proves that it is the right one.

use std::{
    collections::HashSet,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use futures::{Stream, StreamExt, stream::BoxStream};
use hub_protocol::HubKey;

use crate::Hub;

/// Somebody who says that they are a hub.
#[derive(Debug, Clone)]
pub struct Sighting {
    key: HubKey,
    addresses: Vec<String>,
}

/// Looks for hubs, for as long as the stream is read.
type Search = Box<dyn Fn() -> BoxStream<'static, Sighting> + Send + Sync>;

static SEARCH: OnceLock<Search> = OnceLock::new();

/// Phones only let their own search look around the network. An app on one passes it on with this, once, at its start.
pub fn look_around_with(search: impl Fn() -> BoxStream<'static, Sighting> + Send + Sync + 'static) {
    let _ = SEARCH.set(Box::new(search));
}

impl Sighting {
    /// `key` is what they publish next to their addresses, as [`NEARBY_KEY`](hub_protocol::NEARBY_KEY).
    pub fn new(key: &str, addresses: impl IntoIterator<Item = String>, port: u16) -> Option<Self> {
        let addresses: Vec<_> = addresses.into_iter().map(|address| format!("{address}:{port}")).collect();
        (!addresses.is_empty()).then_some(Self { key: key.parse().ok()?, addresses })
    }
}

/// Every hub on the same network that answers, each one once. It keeps looking for as long as somebody reads it.
pub fn nearby() -> impl Stream<Item = Hub> + Send {
    let met = Mutex::new(HashSet::new());
    sightings().map(|sighting| Hub::reach_at(sighting.addresses, sighting.key)).buffer_unordered(8).filter_map(
        move |hub| {
            let new = |hub: &Hub| met.lock().unwrap_or_else(|e| e.into_inner()).insert(hub.key());
            std::future::ready(hub.ok().filter(new))
        },
    )
}

/// Where the hub with this key is on this network now.
pub(crate) async fn whereabouts(key: HubKey, patience: Duration) -> Option<Vec<String>> {
    let mut sightings = std::pin::pin!(sightings().filter(|sighting| std::future::ready(sighting.key == key)));
    let sighting = tokio::time::timeout(patience, sightings.next()).await.ok()??;
    Some(sighting.addresses)
}

fn sightings() -> BoxStream<'static, Sighting> {
    if let Some(search) = SEARCH.get() {
        return search();
    }
    system::sightings().unwrap_or_else(|error| {
        tracing::warn!(%error, "hubs on this network cannot be found");
        futures::stream::empty().boxed()
    })
}

/// See [`look_around_with`].
#[cfg(any(target_os = "android", target_os = "ios"))]
mod system {
    use futures::stream::BoxStream;

    pub fn sightings() -> Result<BoxStream<'static, super::Sighting>, &'static str> {
        Err("the app has to look around with the search of the phone")
    }
}

#[cfg(not(any(windows, target_os = "android", target_os = "ios")))]
mod system {
    use futures::{StreamExt, stream::BoxStream};
    use hub_protocol::{NEARBY, NEARBY_KEY};
    use mdns_sd::{ServiceDaemon, ServiceEvent};

    use super::Sighting;

    struct Search(ServiceDaemon);

    impl Drop for Search {
        fn drop(&mut self) {
            let _ = self.0.shutdown();
        }
    }

    pub fn sightings() -> Result<BoxStream<'static, Sighting>, mdns_sd::Error> {
        let search = Search(ServiceDaemon::new()?);
        let events = search.0.browse(&format!("{NEARBY}.local."))?;
        let sightings = futures::stream::unfold((search, events), |(search, events)| async move {
            loop {
                if let ServiceEvent::ServiceResolved(service) = events.recv_async().await.ok()? {
                    let addresses = service.get_addresses_v4().into_iter().map(|address| address.to_string());
                    let key = service.get_property_val_str(NEARBY_KEY).unwrap_or_default();
                    if let Some(sighting) = Sighting::new(key, addresses, service.get_port()) {
                        return Some((sighting, (search, events)));
                    }
                }
            }
        });
        Ok(sightings.boxed())
    }
}

/// Windows looks around by itself. A program that did it on its own would make the firewall ask questions.
#[cfg(windows)]
mod system {
    use futures::{
        StreamExt,
        channel::mpsc::{UnboundedSender, unbounded},
        stream::BoxStream,
    };
    use hub_protocol::{NEARBY, NEARBY_KEY};
    use windows::{
        Devices::Enumeration::{DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher},
        Foundation::{IReference, IReferenceArray, TypedEventHandler},
        core::{HSTRING, IInspectable, Interface, Result},
    };
    use windows_collections::{IIterable, IMapView};

    use super::Sighting;

    const DNS_SD: &str = "{4526e8c1-8aac-4153-9b16-55e86ada0e54}";
    const ADDRESSES: &str = "System.Devices.IpAddress";
    const PORT: &str = "System.Devices.Dnssd.PortNumber";
    const TEXT: &str = "System.Devices.Dnssd.TextAttributes";

    struct Search(DeviceWatcher);

    impl Drop for Search {
        fn drop(&mut self) {
            let _ = self.0.Stop();
        }
    }

    type Properties = IMapView<HSTRING, IInspectable>;

    pub fn sightings() -> Result<BoxStream<'static, Sighting>> {
        let filter = format!(
            "System.Devices.AepService.ProtocolId:={DNS_SD} AND System.Devices.Dnssd.Domain:=\"local\" \
             AND System.Devices.Dnssd.ServiceName:=\"{NEARBY}\""
        );
        let wanted: IIterable<HSTRING> = [ADDRESSES, PORT, TEXT].map(HSTRING::from).to_vec().into();
        let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &filter.into(),
            &wanted,
            DeviceInformationKind::AssociationEndpointService,
        )?;
        let (sender, sightings) = unbounded();
        let tell = |sender: &UnboundedSender<Sighting>, properties: Result<Properties>| {
            if let Ok(sighting) = properties.and_then(|properties| read(&properties))
                && let Some(sighting) = sighting
            {
                let _ = sender.unbounded_send(sighting);
            }
        };
        let added = sender.clone();
        watcher.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, service| {
            tell(&added, service.ok()?.Properties());
            Ok(())
        }))?;
        watcher.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, service| {
            tell(&sender, service.ok()?.Properties());
            Ok(())
        }))?;
        watcher.Start()?;
        let search = Search(watcher);
        // The search ends together with whoever reads this.
        Ok(sightings.inspect(move |_| _ = &search).boxed())
    }

    fn read(properties: &Properties) -> Result<Option<Sighting>> {
        let list = |name: &str| -> Result<Vec<String>> {
            let list: IReferenceArray<HSTRING> = properties.Lookup(&name.into())?.cast()?;
            Ok(list.Value()?.iter().map(HSTRING::to_string_lossy).collect())
        };
        let port: IReference<u16> = properties.Lookup(&PORT.into())?.cast()?;
        let addresses = list(ADDRESSES)?.into_iter().filter(|address| !address.contains(':'));
        let text = list(TEXT)?;
        let key = text.iter().find_map(|text| text.strip_prefix(NEARBY_KEY)?.strip_prefix('='));
        Ok(Sighting::new(key.unwrap_or_default(), addresses, port.Value()?))
    }
}

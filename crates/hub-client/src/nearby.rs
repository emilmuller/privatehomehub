//! Finds hubs on the same network. They say that they are there with DNS-SD over multicast DNS, the way printers do.
//!
//! Anybody on the network can claim to be a hub. That does no harm: a hub proves with every connection that it holds
//! its key, and signing in proves that it is the right one.

use std::{collections::HashSet, sync::Mutex, time::Duration};

use futures::{Stream, StreamExt};
use hub_protocol::HubKey;

use crate::{Hub, phone::Phone};

/// Somebody who says that they are a hub.
pub struct Sighting {
    pub key: HubKey,
    pub addresses: Vec<String>,
}

impl Sighting {
    /// `key` is what they publish next to their addresses, under the name [`NEARBY_KEY`](hub_protocol::NEARBY_KEY).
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
#[cfg_attr(target_family = "wasm", expect(dead_code, reason = "a page never gets to it that way"))]
pub(crate) async fn whereabouts(key: HubKey, patience: Duration) -> Option<Vec<String>> {
    let mut sightings = std::pin::pin!(sightings().filter(|sighting| std::future::ready(sighting.key == key)));
    let sighting = hub_tasks::timeout(patience, sightings.next()).await.ok()??;
    Some(sighting.addresses)
}

fn sightings() -> impl Stream<Item = Sighting> + Send {
    let found = Phone::this().map_or_else(system::sightings, |phone| Ok((phone.looks_around)()));
    found.unwrap_or_else(|error| {
        tracing::warn!(%error, "hubs on this network cannot be found");
        futures::stream::empty().boxed()
    })
}

/// Phones and browsers do not let a program look around on its own, so the app says what its system has found, see
/// [`Phone`].
#[cfg(any(target_os = "android", target_os = "ios", target_family = "wasm"))]
mod system {
    use futures::stream::BoxStream;

    pub fn sightings() -> Result<BoxStream<'static, super::Sighting>, &'static str> {
        Err("the app has not said how to look around")
    }
}

#[cfg(not(any(windows, target_os = "android", target_os = "ios", target_family = "wasm")))]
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

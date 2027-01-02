//! A new device that waits to be added, for tests and for trying that out.
//!
//! What a device does while it is added comes from rs-matter here, so it has the rules of Matter and not only those that
//! the controller believes in.

use std::time::Duration;

use rs_matter::{
    Matter,
    dm::{
        Node,
        clusters::{
            basic_info::BasicInfoConfig,
            net_comm::{
                NetCtl, NetCtlError, NetCtlStatus, NetworkCommissioningStatusEnum, NetworkScanInfo, NetworkType,
                WirelessCreds,
            },
            thread_diag::ThreadDiag,
            wifi_diag::WirelessDiag,
        },
        devices::test::{TEST_DEV_ATT, TEST_DEV_COMM, TEST_DEV_DET},
        endpoints::ThreadSysHandlerBuilder,
        networks::{NetChangeNotif, wireless::ThreadNetworks},
    },
    error::Error,
    persist::DummyKvBlobStore,
    root_endpoint,
    sc::pase::MAX_COMM_WINDOW_TIMEOUT_SECS,
};
use tokio::{
    sync::{mpsc, watch},
    time::sleep,
};

use super::{Device, Model, Network, Pretend};
use crate::{
    KeysError, Packets,
    radio::Radio,
    table::{clusters, endpoints, parts, serve},
    wire::In,
};

/// The code of every new device here.
pub const CODE: &str = "MT:Y.K9042C00KA0648G00";
/// How much fits into one packet over Bluetooth.
const MOST: u16 = 247;

/// A new device. If it needs a Thread network, it has only Bluetooth until it is told how to get into it.
#[must_use]
pub struct Unboxed {
    /// Its place is only true when it is in the network.
    pub device: Pretend,
    /// Its number in the last home that has added it, as soon as it can be reached there.
    pub node: watch::Receiver<Option<u64>>,
    calls: mpsc::UnboundedSender<Packets>,
}

impl Unboxed {
    /// Connects over Bluetooth. A connection from before is lost.
    pub fn connect(&self) -> Packets {
        let (one, other) = Packets::pair(Some(MOST));
        let _ = self.calls.send(other);
        one
    }

    /// `thread` is the dataset of the only network that it can find. Without one it has a cable.
    pub fn new(network: &Network, number: u32, model: Model, thread: Option<Vec<u8>>) -> Result<Self, KeysError> {
        let (joins, is_in) = watch::channel(thread.is_none());
        let thread = thread.unwrap_or_default();
        let (registers, node) = watch::channel(None);
        let (calls, mut called) = mpsc::unbounded_channel::<Packets>();
        let live = move |model: Model, mut out: super::Out, from, changes| async move {
            let text = |attribute: u32| model.values.get(0, 0x28, attribute).as_text().unwrap_or_default().to_owned();
            let (maker, name) = (text(1), text(3));
            let serial = format!("PRETEND{number:04}");
            let about =
                BasicInfoConfig { vendor_name: &maker, product_name: &name, serial_no: &serial, ..TEST_DEV_DET };
            let matter = Box::new(Matter::new(&about, TEST_DEV_COMM, &TEST_DEV_ATT, 0));
            matter.open_basic_comm_window(MAX_COMM_WINDOW_TIMEOUT_SECS, crate::crypto(), &())?;

            let parts = parts(&model.values, &model.commands, |_| true);
            let clusters = clusters(&parts);
            let mut endpoints = endpoints(&clusters);
            endpoints.retain(|endpoint| endpoint.id != 0);
            let root = root_endpoint!(thread);
            endpoints.insert(0, root);
            let device = Device::new(&matter, &endpoints, model, changes);
            let air = Air { thread, joins };
            let handler = ThreadSysHandlerBuilder::new(ThreadNetworks::<1>::new(), &air, &air);
            let all = handler.build(&matter, crate::Random).chain(|endpoint, _| endpoint != 0, &device);

            let store = matter.kv(DummyKvBlobStore);
            let (radio, to_radio) = Radio::new();
            out.to_radio = to_radio;
            let from = In::new(from, radio.pieces.clone());
            let carry = async {
                let mut next = called.recv().await;
                while let Some(packets) = next.take() {
                    let mut connection = radio.begin(false).await;
                    tokio::select! {
                        _ = connection.carry(packets) => next = called.recv().await,
                        call = called.recv() => next = call,
                    }
                }
                // It has a cable or a battery, so it goes on.
                std::future::pending::<Result<(), Error>>().await
            };
            let register = async {
                loop {
                    let homes = matter.with_state(|state| state.fabrics.iter().map(|home| home.node_id()).last());
                    let now = homes.filter(|_| *is_in.borrow());
                    registers.send_if_modified(|node| std::mem::replace(node, now) != now);
                    sleep(Duration::from_millis(50)).await;
                }
            };
            tokio::select! {
                ended = serve(&matter, (Node::new(&endpoints), all), &store, out, from) => ended,
                ended = carry => ended,
                () = register => Ok(()),
            }
        };
        let device = Pretend::begin(network, 0, number, model, live)?;
        Ok(Self { device, node, calls })
    }
}

/// The Thread network, as a new device sees it.
struct Air {
    thread: Vec<u8>,
    joins: watch::Sender<bool>,
}

impl NetCtl for Air {
    fn net_type(&self) -> NetworkType {
        NetworkType::Thread
    }

    async fn scan<F>(&self, _: Option<&[u8]>, _: F) -> Result<(), NetCtlError>
    where
        F: FnMut(&NetworkScanInfo<'_>) -> Result<(), Error>,
    {
        Ok(())
    }

    async fn connect(&self, to: &WirelessCreds<'_>) -> Result<(), NetCtlError> {
        match to {
            WirelessCreds::Thread { dataset_tlv } if *dataset_tlv == self.thread => {
                self.joins.send_replace(true);
                Ok(())
            }
            _ => Err(NetCtlError::NetworkNotFound),
        }
    }
}

impl NetChangeNotif for Air {
    async fn wait_changed(&self) {
        std::future::pending().await
    }
}

impl NetCtlStatus for Air {
    fn last_networking_status(&self) -> Result<Option<NetworkCommissioningStatusEnum>, Error> {
        Ok(None)
    }

    fn last_network_id<F, R>(&self, look: F) -> Result<R, Error>
    where
        F: FnOnce(Option<&[u8]>) -> Result<R, Error>,
    {
        look(None)
    }

    fn last_connect_error_value(&self) -> Result<Option<i32>, Error> {
        Ok(None)
    }
}

impl WirelessDiag for Air {
    fn connected(&self) -> Result<bool, Error> {
        Ok(*self.joins.borrow())
    }
}

impl ThreadDiag for Air {}

//! Gives devices new software.
//!
//! A device fetches it by itself. The home only tells it that there is something new, answers when it asks, and passes on
//! the pieces that it wants. The device checks that its maker has signed the software, and keeps the old one if anything
//! is wrong with the new one. Software that nobody has offered is never given out.

use std::{cell::RefCell, collections::HashMap, sync::Arc, time::Duration};

use rs_matter::{
    bdx::{BdxDownloadResponder, BdxStatus},
    crypto::Crypto,
    error::{Error, ErrorCode},
    im::{
        CmdData, CmdPath, CmdResp, IMStatusCode, InvReq, InvRespTag, OpCode,
        encoding::{IM_REVISION, IM_REVISION_TAG},
    },
    ota::OtaImageHeader,
    tlv::{FromTLV, TLVElement, TLVTag, TLVWrite, ToTLV},
    transport::exchange::Exchange,
    utils::storage::WriteBuf,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha384, Sha512};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    time::{Instant, sleep, timeout, timeout_at},
};

use crate::{
    Attribute, MatterError, Value, Where,
    controller::{Device, Home},
    keys::VENDOR,
    talk::Command,
    value,
};

const INFORMATION: u32 = 0x28;
const GIVES: u32 = 0x29;
const TAKES: u32 = 0x2A;
const MADE_BY: u32 = 2;
const PRODUCT: u32 = 4;
const VERSION: u32 = 9;
const IS_POSSIBLE: u32 = 1;
const STATE: u32 = 2;

/// A device asks within a minute after it has heard that there is something new, but one that sleeps hears it late.
const ASKS: Duration = Duration::from_secs(100);
/// It is told so many times.
const TELLS: u32 = 3;
/// Between two pieces that a device takes. The radio may be busy, and it may have to begin again.
const PAUSES: Duration = Duration::from_secs(5 * 60);
/// For one piece.
const PIECE: Duration = Duration::from_secs(60);
/// It checks what it has got, writes it down, starts again and comes back into the network.
const INSTALLS: Duration = Duration::from_secs(15 * 60);
/// Between two looks whether it is back.
const LOOKS: Duration = Duration::from_secs(5);
/// A device that still has the old version after so long has put it back.
const PUT_BACK: Duration = Duration::from_secs(3 * 60);
/// How often whoever watches hears how far it is.
const NEWS: Duration = Duration::from_millis(500);
/// What an answer of the home can have at most.
const LONGEST: usize = 1024;

/// New software for a kind of device, in the file of its maker.
#[derive(Clone, PartialEq, Eq)]
pub struct Firmware {
    /// A higher one is newer.
    pub version: u32,
    /// What the maker calls this version, such as `3.2.1`.
    pub name: String,
    maker: u16,
    product: u16,
    /// The versions that it can replace.
    replaces: (u32, u32),
    file: Arc<[u8]>,
}

impl std::fmt::Debug for Firmware {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { version, name, maker, product, .. } = self;
        let mut all = f.debug_struct("Firmware");
        all.field("version", version).field("name", name).field("maker", maker).field("product", product);
        all.field("size", &self.size()).finish_non_exhaustive()
    }
}

impl Firmware {
    /// Reads the file of a maker, and checks that all of it is there.
    pub fn read(file: impl Into<Arc<[u8]>>) -> Result<Self, UpdateError> {
        let file = file.into();
        let (header, begins) = OtaImageHeader::decode(&file).map_err(|_| UpdateError::Broken)?;
        let inside = &file[begins..];
        let sum = |sum: &[u8]| sum == header.image_digest.0;
        // By the numbers that everybody uses for these ways to make a checksum.
        let is_whole = match header.image_digest_type {
            1 => sum(&Sha256::digest(inside)),
            7 => sum(&Sha384::digest(inside)),
            8 => sum(&Sha512::digest(inside)),
            _ => return Err(UpdateError::Broken),
        };
        if !is_whole || inside.len() as u64 != header.payload_size {
            return Err(UpdateError::Broken);
        }
        let (first, last) = (header.min_applicable_software_version, header.max_applicable_software_version);
        Ok(Self {
            version: header.software_version,
            name: header.software_version_str.to_owned(),
            maker: header.vendor_id,
            product: header.product_id,
            replaces: (first.unwrap_or(0), last.unwrap_or(u32::MAX)),
            file,
        })
    }

    /// In bytes.
    pub fn size(&self) -> u64 {
        self.file.len() as u64
    }

    /// Whether it is newer software for a device with these numbers of its maker and of the product, and with this version.
    pub fn is_for(&self, (maker, product): (u16, u16), version: u32) -> bool {
        let fits = |is: u16, wanted: u16| is == 0 || is == wanted;
        let (first, last) = self.replaces;
        fits(self.maker, maker)
            && fits(self.product, product)
            && version < self.version
            && (first..=last).contains(&version)
    }
}

/// How far an update is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStep {
    /// The device has heard that there is something new.
    Asks,
    /// It has got so many bytes.
    Fetches { done: u64, of: u64 },
    /// It has all of it, and starts again with it.
    Installs,
}

/// Why a device has no new software.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("The file is damaged")]
    Broken,
    #[error("This version isn't for this device")]
    NotForIt,
    #[error("The device doesn't take updates over Matter")]
    Never,
    #[error("The device can't be updated right now, for example because its battery is low")]
    NotNow,
    #[error("The device didn't ask for the update")]
    DidNotAsk,
    #[error("The device stopped downloading")]
    Stopped,
    #[error("The device didn't come back after the update")]
    Gone,
    #[error("The device kept its old version")]
    KeptOld,
    #[error(transparent)]
    Matter(#[from] MatterError),
}

/// What a device does about new software that is there for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    Asks,
    Got(u64),
    Applies,
    HasIt,
}

/// New software that is there for one device.
struct Offer {
    firmware: Firmware,
    /// Whoever knows it may fetch the software. It is also the name of the file.
    token: String,
    says: UnboundedSender<Does>,
}

/// The new software that is there right now, by device.
#[derive(Default)]
pub(crate) struct Offers(RefCell<HashMap<u64, Offer>>);

/// Ends an offer when nobody waits for it any more.
struct Offered<'a>(&'a Offers, u64);

impl Drop for Offered<'_> {
    fn drop(&mut self) {
        self.0.0.borrow_mut().remove(&self.1);
    }
}

impl Offers {
    fn make(&self, node: u64, firmware: Firmware) -> (Offered<'_>, UnboundedReceiver<Does>) {
        let mut token = [0; 8];
        hub_primitives::random(&mut token);
        let (says, does) = unbounded_channel();
        let token = format!("{:016x}", u64::from_le_bytes(token));
        self.0.borrow_mut().insert(node, Offer { firmware, token, says });
        (Offered(self, node), does)
    }

    /// Answers a device. `own` is the number of the home itself.
    fn answer(&self, node: u64, own: u64, command: u32, asked: &Value) -> Result<Option<(u32, Value)>, IMStatusCode> {
        let number = |field| asked.field(field).and_then(Value::as_int).and_then(|number| u32::try_from(number).ok());
        let offers = self.0.borrow();
        let offer = offers.get(&node);
        // It shows that it means this offer and no earlier one.
        let same = |offer: &&Offer| asked.field(0).and_then(Value::as_bytes) == Some(offer.token.as_bytes());
        match command {
            0 => {
                let (Some(maker), Some(product), Some(version)) = (number(0), number(1), number(2)) else {
                    return Err(IMStatusCode::InvalidCommand);
                };
                let made = (maker as u16, product as u16);
                let fits = offer.filter(|offer| offer.firmware.is_for(made, version));
                let Some(Offer { firmware, token, says }) = fits else {
                    const NOTHING_NEW: u64 = 2;
                    return Ok(Some((1, Value::Struct(vec![(0, Value::Uint(NOTHING_NEW))]))));
                };
                let _ = says.send(Does::Asks);
                let answer = vec![
                    (0, Value::Uint(0)),
                    (2, Value::Text(format!("bdx://{own:016X}/{token}"))),
                    (3, Value::Uint(firmware.version.into())),
                    (4, Value::Text(firmware.name.clone())),
                    (5, Value::Bytes(token.clone().into_bytes())),
                    // Somebody has said here already that they want it.
                    (6, Value::Bool(false)),
                ];
                Ok(Some((1, Value::Struct(answer))))
            }
            2 => {
                let goes_on = offer.filter(same).filter(|offer| number(1) == Some(offer.firmware.version));
                if let Some(offer) = goes_on {
                    let _ = offer.says.send(Does::Applies);
                }
                let (now, never) = (0, 2);
                let action = if goes_on.is_some() { now } else { never };
                Ok(Some((3, Value::Struct(vec![(0, Value::Uint(action)), (1, Value::Uint(0))]))))
            }
            4 => {
                if let Some(offer) = offer.filter(same).filter(|offer| number(1) == Some(offer.firmware.version)) {
                    let _ = offer.says.send(Does::HasIt);
                }
                Ok(None)
            }
            _ => Err(IMStatusCode::UnsupportedCommand),
        }
    }

    fn file(&self, node: u64, name: &[u8]) -> Option<(Arc<[u8]>, UnboundedSender<Does>)> {
        let offers = self.0.borrow();
        let offer = offers.get(&node).filter(|offer| offer.token.as_bytes() == name)?;
        Some((offer.firmware.file.clone(), offer.says.clone()))
    }
}

impl<C: Crypto> Home<'_, C> {
    /// Gives a device new software, and returns when it runs with it.
    pub(crate) async fn update(
        &self,
        device: &Device,
        firmware: Firmware,
        steps: UnboundedSender<UpdateStep>,
    ) -> Result<(), UpdateError> {
        let version = firmware.version;
        let (made, now) = self.runs(device).await?;
        if now == version {
            return Ok(());
        }
        if !firmware.is_for(made, now) {
            return Err(UpdateError::NotForIt);
        }
        let takes = Where { endpoint: None, cluster: Some(TAKES), attribute: Some(IS_POSSIBLE) };
        let takes = self.read(device, &[takes]).await?.into_iter().next().ok_or(UpdateError::Never)?;
        if takes.value == Value::Bool(false) {
            return Err(UpdateError::NotNow);
        }
        let of = firmware.size();
        let (_offered, mut does) = self.offers.make(device.node(), firmware);
        let say = |step| {
            let _ = steps.send(step);
        };
        say(UpdateStep::Asks);
        self.until_it_asks(device, takes.attribute.endpoint, &mut does).await?;
        say(UpdateStep::Fetches { done: 0, of });
        let mut said = Instant::now();
        loop {
            match timeout(PAUSES, does.recv()).await {
                Ok(Some(Does::Got(done))) if done == of || said.elapsed() > NEWS => {
                    said = Instant::now();
                    say(UpdateStep::Fetches { done, of });
                }
                Ok(Some(Does::Got(_) | Does::Asks)) => {}
                Ok(Some(Does::Applies | Does::HasIt)) => break,
                Ok(None) | Err(_) => return Err(UpdateError::Stopped),
            }
        }
        say(UpdateStep::Installs);
        self.until_it_runs(device, version, takes.attribute.endpoint, &mut does).await
    }

    /// Who made a device and which product it is, and the version that it has now.
    async fn runs(&self, device: &Device) -> Result<((u16, u16), u32), MatterError> {
        let one = |attribute| Attribute { endpoint: 0, cluster: INFORMATION, attribute };
        let said = self.read(device, &[MADE_BY, PRODUCT, VERSION].map(|which| one(which).into())).await?;
        let number = |which| {
            let said = said.iter().find(|said| said.attribute == one(which));
            said.and_then(|said| said.value.as_int()).and_then(|number| u32::try_from(number).ok())
        };
        match (number(MADE_BY), number(PRODUCT), number(VERSION)) {
            (Some(maker), Some(product), Some(version)) => Ok(((maker as u16, product as u16), version)),
            _ => Err(MatterError::Strange("it doesn't say which software it has".into())),
        }
    }

    /// Tells a device that there is something new until it asks what it is.
    async fn until_it_asks(
        &self,
        device: &Device,
        endpoint: u16,
        does: &mut UnboundedReceiver<Does>,
    ) -> Result<(), UpdateError> {
        // Without this, it would wait for up to ten minutes, so that not all devices ask at once.
        const URGENT: u64 = 2;
        let tell = Command {
            endpoint,
            cluster: TAKES,
            command: 0,
            fields: Value::Struct(vec![
                (0, Value::Uint(self.keys.node())),
                (1, Value::Uint(VENDOR.into())),
                (2, Value::Uint(URGENT)),
                (4, Value::Uint(0)),
            ]),
            is_timed: false,
        };
        for _ in 0..TELLS {
            self.command(device, &tell).await?;
            if let Ok(Some(_)) = timeout(ASKS, does.recv()).await {
                return Ok(());
            }
        }
        Err(UpdateError::DidNotAsk)
    }

    /// Waits until a device is back with the new version. Not every device says so by itself.
    async fn until_it_runs(
        &self,
        device: &Device,
        version: u32,
        endpoint: u16,
        does: &mut UnboundedReceiver<Does>,
    ) -> Result<(), UpdateError> {
        const IDLE: Value = Value::Uint(1);
        let state = Attribute { endpoint, cluster: TAKES, attribute: STATE };
        let (since, mut was_there, mut is_new) = (Instant::now(), false, true);
        let mut was_idle = false;
        while since.elapsed() < INSTALLS {
            let says_so = async { while !matches!(does.recv().await, Some(Does::HasIt) | None) {} };
            let _ = timeout_at(Instant::now() + LOOKS, says_so).await;
            if std::mem::take(&mut is_new) {
                // It starts again and forgets what they have agreed on, so waiting for an answer there would take long.
                self.begin_anew(device);
            }
            match self.runs(device).await {
                Ok((_, now)) if now == version => return Ok(()),
                Ok(_) if since.elapsed() > PUT_BACK => return Err(UpdateError::KeptOld),
                Ok(_) => {
                    was_there = true;
                    let said = self.read(device, &[state.into()]).await.unwrap_or_default();
                    let is_idle = said.first().is_some_and(|said| said.value == IDLE);
                    // It has nothing to do any more, and nothing is new.
                    if was_idle && is_idle {
                        return Err(UpdateError::KeptOld);
                    }
                    was_idle = is_idle;
                }
                Err(_) => sleep(LOOKS).await,
            }
        }
        Err(if was_there { UpdateError::KeptOld } else { UpdateError::Gone })
    }

    /// Answers a device that wants something from the home. All there is are updates.
    pub(crate) async fn asked(&self, mut exchange: Exchange<'_>) -> Result<(), Error> {
        let from = self.from(&exchange);
        let (path, answer) = {
            let message = exchange.rx()?;
            let request = InvReq::from_tlv(&TLVElement::new(message.payload()))?;
            let mut asked = request.inv_requests()?.ok_or(ErrorCode::InvalidData)?.iter();
            let one = asked.next().ok_or(ErrorCode::InvalidData)??;
            let answer = match (from, one.path.cluster, one.path.cmd) {
                (Some(node), Some(GIVES), Some(command)) => {
                    self.offers.answer(node, self.keys.node(), command, &value::read(&one.data)?)
                }
                (None, ..) => Err(IMStatusCode::UnsupportedAccess),
                _ => Err(IMStatusCode::UnsupportedCluster),
            };
            (one.path, answer)
        };
        let mut space = [0; LONGEST];
        let answer = match &answer {
            Ok(Some((command, fields))) => {
                let mut to = WriteBuf::new(&mut space);
                value::write(fields, &TLVTag::Anonymous, &mut to)?;
                let length = to.as_slice().len();
                let path = CmdPath { cmd: Some(*command), ..path };
                CmdResp::Cmd(CmdData::new(path, TLVElement::new(&space[..length]), None))
            }
            Ok(None) => CmdResp::status_new(path, IMStatusCode::Success, None, None),
            Err(code) => CmdResp::status_new(path, *code, None, None),
        };
        exchange
            .send_with(|_, to| {
                to.start_struct(&TLVTag::Anonymous)?;
                to.bool(&TLVTag::Context(InvRespTag::SupressResponse as u8), false)?;
                to.start_array(&TLVTag::Context(InvRespTag::InvokeResponses as u8))?;
                answer.to_tlv(&TLVTag::Anonymous, &mut *to)?;
                to.end_container()?;
                to.u8(&TLVTag::Context(IM_REVISION_TAG), IM_REVISION)?;
                to.end_container()?;
                Ok(Some(OpCode::InvokeResponse.into()))
            })
            .await?;
        exchange.acknowledge().await
    }

    /// Passes the pieces of the new software on to a device.
    pub(crate) async fn fetches(&self, exchange: Exchange<'_>) -> Result<(), Error> {
        let from = self.from(&exchange);
        let asked = BdxDownloadResponder::accept(exchange).await?;
        let file = from.and_then(|node| self.offers.file(node, asked.fd()));
        let Some((file, says)) = file else { return asked.reject(BdxStatus::FileDesignatorUnknown).await };
        // It may have a part of it already.
        let begins = asked.start_offset();
        let rest = usize::try_from(begins).ok().and_then(|begins| file.get(begins..));
        let Some(rest) = rest else { return asked.reject(BdxStatus::StartOffsetNotSupported).await };
        let mut space = vec![0; asked.max_block_size()?];
        let mut to = asked.reply(&mut space, Some(rest.len() as u64)).await?;
        let late = |_| Error::from(ErrorCode::RxTimeout);
        let mut done = begins;
        for piece in rest.chunks(to.max_block_size()) {
            // The offer may be over, and then the device keeps what it has.
            if says.is_closed() {
                return Err(ErrorCode::Invalid.into());
            }
            // The last one is only sent below, unless it is as long as the others.
            let sent = timeout(PIECE, to.write(piece)).await.map_err(late)??;
            debug_assert_eq!(sent, piece.len(), "a piece fits into one message");
            done += piece.len() as u64;
            let _ = says.send(Does::Got(done));
        }
        timeout(PIECE, to.finish()).await.map_err(late)?
    }
}

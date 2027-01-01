//! What the Rust crate of OpenThread has no functions for, straight from its C interface.
//!
//! Everything here runs on the thread of the network, inside of [`OpenThread::with_instance`], so nothing else touches
//! OpenThread meanwhile.
#![allow(unsafe_code)]

use std::{
    cell::RefCell,
    collections::BTreeSet,
    ffi::{CStr, c_char, c_void},
    net::{Ipv6Addr, SocketAddrV6},
    ptr::{null, null_mut},
};

use openthread::{OpenThread, OtError, sys::*};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::{Address, Datagram, Host, Service};

fn check(code: otError) -> Result<(), OtError> {
    if code == otError_OT_ERROR_NONE { Ok(()) } else { Err(OtError::new(code)) }
}

fn address(ip: &otIp6Address) -> Ipv6Addr {
    // SAFETY: all fields of the union are the same 16 bytes.
    Ipv6Addr::from(unsafe { ip.mFields.m8 })
}

fn raw(ip: &Ipv6Addr) -> otIp6Address {
    otIp6Address { mFields: otIp6Address__bindgen_ty_1 { m8: ip.octets() } }
}

/// # Safety
/// It has to be null or a text that ends with a zero.
unsafe fn text(from: *const c_char) -> String {
    if from.is_null() { String::new() } else { unsafe { CStr::from_ptr(from) }.to_string_lossy().into_owned() }
}

/// For how many seconds a device is registered. That is what devices ask for, and then they do it again.
const REGISTERED: u32 = 2 * 60 * 60;

/// Devices ask this node for the names of others and register here, as they do with a border router.
pub fn serve_names(ot: &OpenThread) -> Result<(), OtError> {
    // The first who takes a name keeps it, which the key shows that comes along. Some devices don't keep that key and come
    // with another one the next time. OpenThread would refuse them for eight days. Nobody can do anything in the name of
    // a device without the keys that Matter has, so the name is free as soon as the registration is over.
    let lease =
        otSrpServerLeaseConfig { mMinLease: 30, mMaxLease: REGISTERED, mMinKeyLease: 30, mMaxKeyLease: REGISTERED };
    ot.with_instance(|instance| unsafe {
        check(otSrpServerSetLeaseConfig(instance, &lease))?;
        check(otSrpServerSetAddressMode(instance, otSrpServerAddressMode_OT_SRP_SERVER_ADDRESS_MODE_UNICAST))?;
        otSrpServerSetEnabled(instance, true);
        Ok(())
    })
}

/// Who has registered here.
pub fn hosts(ot: &OpenThread) -> Vec<Host> {
    ot.with_instance(|instance| unsafe {
        let mut hosts = Vec::new();
        let mut host = otSrpServerGetNextHost(instance, null());
        while !host.is_null() {
            let mut count = 0;
            let addresses = otSrpServerHostGetAddresses(host, &mut count);
            let mut lease = otSrpServerLeaseInfo::default();
            otSrpServerHostGetLeaseInfo(host, &mut lease);
            let mut services = Vec::new();
            let mut service = otSrpServerHostGetNextService(host, null());
            while !service.is_null() {
                if !otSrpServerServiceIsDeleted(service) {
                    let mut length = 0;
                    let details = otSrpServerServiceGetTxtData(service, &mut length);
                    services.push(Service {
                        name: text(otSrpServerServiceGetInstanceLabel(service)),
                        kind: text(otSrpServerServiceGetServiceName(service)),
                        port: otSrpServerServiceGetPort(service),
                        details: if details.is_null() {
                            Vec::new()
                        } else {
                            std::slice::from_raw_parts(details, length.into()).to_vec()
                        },
                    });
                }
                service = otSrpServerHostGetNextService(host, service);
            }
            hosts.push(Host {
                name: text(otSrpServerHostGetFullName(host)),
                addresses: (0..usize::from(count)).map(|at| address(&*addresses.add(at))).collect(),
                services,
                is_gone: otSrpServerHostIsDeleted(host),
                expires_in: lease.mRemainingLease / 1000,
            });
            host = otSrpServerGetNextHost(instance, host);
        }
        hosts
    })
}

pub fn addresses(ot: &OpenThread) -> Vec<Address> {
    ot.with_instance(|instance| unsafe {
        let mut addresses = Vec::new();
        let mut one = otIp6GetUnicastAddresses(instance);
        while let Some(known) = one.as_ref() {
            addresses.push(Address {
                ip: address(&known.mAddress),
                is_mesh_local: known.mMeshLocal(),
                is_place: known.mRloc(),
            });
            one = known.mNext;
        }
        addresses
    })
}

/// The short addresses of all that connect the network with another one.
pub fn ways_out(ot: &OpenThread) -> BTreeSet<u16> {
    ot.with_instance(|instance| unsafe {
        let mut out = BTreeSet::new();
        let (mut at, mut route) = (0, otExternalRouteConfig::default());
        while otNetDataGetNextRoute(instance, &mut at, &mut route) == otError_OT_ERROR_NONE {
            out.insert(route.mRloc16);
        }
        let (mut at, mut prefix) = (0, otBorderRouterConfig::default());
        while otNetDataGetNextOnMeshPrefix(instance, &mut at, &mut prefix) == otError_OT_ERROR_NONE {
            if prefix.mDefaultRoute() {
                out.insert(prefix.mRloc16);
            }
        }
        out
    })
}

/// What somebody in the network answers.
#[derive(Debug)]
pub enum Answer {
    /// What a member says about itself, all at once.
    Profile(Profile),
    /// One after the other, what a router knows about each that depends on it, or about each router that it hears.
    Hears(Hears),
    /// That was all.
    End,
    /// There is no answer to one of the questions about others.
    Nothing,
}

#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub short_address: Option<u16>,
    pub radio_address: Option<u64>,
    /// The version of Thread. Those without one are older than 1.4 and only know the questions of that time.
    pub version: Option<u16>,
    pub maker: Option<String>,
    pub product: Option<String>,
    /// The routers that a router hears: the number of each, and how well in each direction.
    pub routes: Vec<(u8, [u8; 2])>,
    /// Those that depend on it.
    pub children: Vec<Child>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Child {
    /// Which one of its router it is. That is the lower part of its short address.
    pub number: u16,
    pub quality: u8,
    pub is_awake: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hears {
    pub short_address: u16,
    pub radio_address: u64,
    pub signal: Option<i8>,
    pub lost_frames: Option<u8>,
    pub lost_messages: Option<u8>,
}

thread_local! {
    /// Where answers go. OpenThread stays on one thread, and there is only one of it.
    static ANSWERS: RefCell<Option<UnboundedSender<Answer>>> = const { RefCell::new(None) };
}

/// Everything that is answered from now on.
pub fn answers() -> UnboundedReceiver<Answer> {
    let (says, answers) = unbounded_channel();
    ANSWERS.set(Some(says));
    answers
}

fn answered(answer: Answer) {
    let _ = ANSWERS.try_with(|says| says.borrow().as_ref().map(|says| says.send(answer)));
}

/// The questions that every member answers, and those that only newer ones know.
pub const WHO: [u8; 2] = [OT_NETWORK_DIAGNOSTIC_TLV_EXT_ADDRESS as u8, OT_NETWORK_DIAGNOSTIC_TLV_SHORT_ADDRESS as u8];
pub const WHOM_IT_HEARS: [u8; 2] = [OT_NETWORK_DIAGNOSTIC_TLV_ROUTE as u8, OT_NETWORK_DIAGNOSTIC_TLV_CHILD_TABLE as u8];
pub const WHAT: [u8; 3] = [
    OT_NETWORK_DIAGNOSTIC_TLV_VERSION as u8,
    OT_NETWORK_DIAGNOSTIC_TLV_VENDOR_NAME as u8,
    OT_NETWORK_DIAGNOSTIC_TLV_VENDOR_MODEL as u8,
];

/// Asks the one at this address to say these things about itself. The answer is a [`Profile`].
pub fn ask(ot: &OpenThread, to: &Ipv6Addr, about: &[u8]) -> Result<(), OtError> {
    let count = u8::try_from(about.len()).unwrap_or(0);
    ot.with_instance(|instance| unsafe {
        check(otThreadSendDiagnosticGet(instance, &raw(to), about.as_ptr(), count, Some(profile), null_mut()))
    })
}

/// Asks a router about those that depend on it. The answers are [`Hears`].
pub fn ask_about_children(ot: &OpenThread, router: u16) -> Result<(), OtError> {
    ot.with_instance(|instance| unsafe {
        check(otMeshDiagQueryChildTable(instance, router, Some(hears_child), null_mut()))
    })
}

/// Asks a router about the other routers that it hears. The answers are [`Hears`].
pub fn ask_about_routers(ot: &OpenThread, router: u16) -> Result<(), OtError> {
    ot.with_instance(|instance| unsafe {
        check(otMeshDiagQueryRouterNeighborTable(instance, router, Some(hears_router), null_mut()))
    })
}

/// Nobody waits for the answers to one of these two any more.
pub fn stop_asking(ot: &OpenThread) {
    ot.with_instance(|instance| unsafe { otMeshDiagCancel(instance) });
}

unsafe extern "C" fn profile(error: otError, message: *mut otMessage, _: *const otMessageInfo, _: *mut c_void) {
    // Nothing says whose answer is missing, and it can be one that nobody waits for any more.
    if error != otError_OT_ERROR_NONE || message.is_null() {
        return;
    }
    let mut profile = Profile::default();
    let (mut at, mut one) = (0, otNetworkDiagTlv::default());
    // SAFETY: OpenThread owns the message for as long as this runs. Each field of the union is the one for its type.
    while unsafe { otThreadGetNextDiagnosticTlv(message, &mut at, &mut one) } == otError_OT_ERROR_NONE {
        unsafe { take(&mut profile, &one) };
    }
    answered(Answer::Profile(profile));
}

/// # Safety
/// OpenThread has to have written it, so that the field that fits its type is there.
unsafe fn take(profile: &mut Profile, one: &otNetworkDiagTlv) {
    let (data, said) = (&one.mData, |text: String| Some(text.trim().to_owned()).filter(|text| !text.is_empty()));
    unsafe {
        match u32::from(one.mType) {
            OT_NETWORK_DIAGNOSTIC_TLV_EXT_ADDRESS => {
                profile.radio_address = Some(u64::from_be_bytes(data.mExtAddress.m8));
            }
            OT_NETWORK_DIAGNOSTIC_TLV_SHORT_ADDRESS => profile.short_address = Some(data.mAddr16),
            OT_NETWORK_DIAGNOSTIC_TLV_VERSION => profile.version = Some(data.mVersion),
            OT_NETWORK_DIAGNOSTIC_TLV_VENDOR_NAME => profile.maker = said(text(data.mVendorName.as_ptr())),
            OT_NETWORK_DIAGNOSTIC_TLV_VENDOR_MODEL => profile.product = said(text(data.mVendorModel.as_ptr())),
            OT_NETWORK_DIAGNOSTIC_TLV_ROUTE => {
                let routes = data.mRoute.mRouteData.iter().take(data.mRoute.mRouteCount.into());
                let routes = routes.map(|one| (one.mRouterId, [one.mLinkQualityIn(), one.mLinkQualityOut()]));
                profile.routes = routes.filter(|(_, quality)| quality.iter().all(|quality| *quality > 0)).collect();
            }
            OT_NETWORK_DIAGNOSTIC_TLV_CHILD_TABLE => {
                let children = data.mChildTable.mTable.iter().take(data.mChildTable.mCount.into());
                let child = |one: &otNetworkDiagChildEntry| Child {
                    number: one.mChildId(),
                    quality: one.mLinkQuality(),
                    is_awake: one.mMode.mRxOnWhenIdle(),
                };
                profile.children = children.map(child).collect();
            }
            _ => {}
        }
    }
}

/// From a share of 65535 to one of a hundred.
fn percent(share: u16) -> u8 {
    (f32::from(share) / f32::from(u16::MAX) * 100.).round() as u8
}

/// OpenThread says this when it has never heard anything.
fn signal(rssi: i8) -> Option<i8> {
    (rssi < i8::MAX).then_some(rssi)
}

fn ended(error: otError) {
    answered(if error == otError_OT_ERROR_NONE { Answer::End } else { Answer::Nothing });
}

unsafe extern "C" fn hears_child(error: otError, child: *const otMeshDiagChildEntry, _: *mut c_void) {
    // SAFETY: it is null, or OpenThread owns it for as long as this runs.
    let Some(one) = (unsafe { child.as_ref() }) else { return ended(error) };
    let lost = |share| one.mSupportsErrRate().then(|| percent(share));
    let lost = [lost(one.mFrameErrorRate), lost(one.mMessageErrorRate)];
    hears(one.mRloc16, one.mExtAddress, one.mAverageRssi, lost);
}

unsafe extern "C" fn hears_router(error: otError, router: *const otMeshDiagRouterNeighborEntry, _: *mut c_void) {
    // SAFETY: as above.
    let Some(one) = (unsafe { router.as_ref() }) else { return ended(error) };
    let lost = |share| one.mSupportsErrRate().then(|| percent(share));
    let lost = [lost(one.mFrameErrorRate), lost(one.mMessageErrorRate)];
    hears(one.mRloc16, one.mExtAddress, one.mAverageRssi, lost);
}

fn hears(short_address: u16, address: otExtAddress, rssi: i8, [lost_frames, lost_messages]: [Option<u8>; 2]) {
    let radio_address = u64::from_be_bytes(address.m8);
    answered(Answer::Hears(Hears { short_address, radio_address, signal: signal(rssi), lost_frames, lost_messages }));
}

/// A UDP port in the Thread network. Unlike the one of the crate, it keeps everything that comes in at once.
pub struct Socket<'a, 'b> {
    ot: &'a OpenThread<'b>,
    // OpenThread keeps the addresses of both, so they must not move.
    socket: Box<otUdpSocket>,
    _hears: Box<UnboundedSender<Datagram>>,
}

impl<'a, 'b> Socket<'a, 'b> {
    pub fn open(ot: &'a OpenThread<'b>, port: u16, hears: UnboundedSender<Datagram>) -> Result<Self, OtError> {
        let mut socket = Box::<otUdpSocket>::default();
        let hears = Box::new(hears);
        let context = (&raw const *hears).cast_mut().cast::<c_void>();
        let name = otSockAddr { mPort: port, ..Default::default() };
        ot.with_instance(|instance| unsafe {
            check(otUdpOpen(instance, &mut *socket, Some(heard), context))?;
            let bound = otUdpBind(instance, &mut *socket, &name, otNetifIdentifier_OT_NETIF_THREAD_INTERNAL);
            check(bound).inspect_err(|_| {
                otUdpClose(instance, &mut *socket);
            })
        })?;
        Ok(Self { ot, socket, _hears: hears })
    }

    pub fn port(&self) -> u16 {
        self.socket.mSockName.mPort
    }

    pub fn send(&mut self, to: SocketAddrV6, bytes: &[u8]) -> Result<(), OtError> {
        let Ok(length) = u16::try_from(bytes.len()) else { return Err(OtError::new(otError_OT_ERROR_INVALID_ARGS)) };
        self.ot.with_instance(|instance| unsafe {
            let message = otUdpNewMessage(instance, null());
            if message.is_null() {
                return Err(OtError::new(otError_OT_ERROR_NO_BUFS));
            }
            let info = otMessageInfo { mPeerAddr: raw(to.ip()), mPeerPort: to.port(), ..Default::default() };
            let sent = check(otMessageAppend(message, bytes.as_ptr().cast(), length))
                .and_then(|()| check(otUdpSend(instance, &mut *self.socket, message, &info)));
            // OpenThread only takes the message when it could send it.
            sent.inspect_err(|_| otMessageFree(message))
        })
    }
}

impl Drop for Socket<'_, '_> {
    fn drop(&mut self) {
        self.ot.with_instance(|instance| unsafe {
            otUdpClose(instance, &mut *self.socket);
        });
    }
}

unsafe extern "C" fn heard(context: *mut c_void, message: *mut otMessage, info: *const otMessageInfo) {
    // SAFETY: `context` is the sender in the socket, which is closed before the sender goes. OpenThread owns the others
    // for as long as this runs.
    let (hears, info) = unsafe { (&*context.cast::<UnboundedSender<Datagram>>(), &*info) };
    let offset = unsafe { otMessageGetOffset(message) };
    let length = unsafe { otMessageGetLength(message) }.saturating_sub(offset);
    let mut bytes = vec![0; length.into()];
    unsafe { otMessageRead(message, offset, bytes.as_mut_ptr().cast(), length) };
    let from = SocketAddrV6::new(address(&info.mPeerAddr), info.mPeerPort, 0, 0);
    let _ = hears.send(Datagram { address: from, bytes });
}

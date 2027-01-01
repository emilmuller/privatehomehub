//! What the Rust crate of OpenThread has no functions for, straight from its C interface.
//!
//! Everything here runs on the thread of the network, inside of [`OpenThread::with_instance`], so nothing else touches
//! OpenThread meanwhile.
#![allow(unsafe_code)]

use std::{
    ffi::{CStr, c_char, c_void},
    net::{Ipv6Addr, SocketAddrV6},
    ptr::null,
};

use openthread::{OpenThread, OtError, sys::*};
use tokio::sync::mpsc::UnboundedSender;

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

/// Devices ask this node for the names of others and register here, as they do with a border router.
pub fn serve_names(ot: &OpenThread) -> Result<(), OtError> {
    ot.with_instance(|instance| unsafe {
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

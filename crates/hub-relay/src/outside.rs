//! How this hub looks from the internet.
//!
//! A router gives every socket at home another address outside. A guest somewhere else can only reach that one, and the
//! router only knows after something went out through it. So the socket asks a server on the internet from where its
//! question came (STUN, RFC 8489). Such a server gets to know an address and nothing else.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::{Duration, Instant},
};

use hub_sockets::Sockets;

const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
const QUESTION: [u8; 2] = [0, 1];
const ANSWER: [u8; 2] = [1, 1];
const SEEN: [u8; 2] = [0, 0x20];
/// How long an answer stays true while nothing else uses the socket. Most routers forget after half a minute.
const KEPT: Duration = Duration::from_secs(20);

type Number = [u8; 12];

#[derive(Default)]
pub(crate) struct Outside {
    asked: HashMap<Number, SocketAddr>,
    /// By own address: what others see, and when that was.
    seen: HashMap<SocketAddr, (SocketAddr, Instant)>,
}

fn question(number: Number) -> Vec<u8> {
    [&QUESTION[..], &[0, 0], &COOKIE, &number].concat()
}

/// The number of the question and the address in the answer.
fn read(answer: &[u8]) -> Option<(Number, SocketAddr)> {
    let (head, mut rest) = answer.split_first_chunk::<20>()?;
    if head[..2] != ANSWER || head[4..8] != COOKIE {
        return None;
    }
    let number: Number = head[8..].try_into().ok()?;
    // What hides the address from routers that change every address they find.
    let mask = [&COOKIE[..], &number].concat();
    let unmask = |bytes: &[u8]| -> Vec<u8> { bytes.iter().zip(&mask).map(|(byte, mask)| byte ^ mask).collect() };
    while let Some((&[k1, k2, l1, l2], after)) = rest.split_first_chunk::<4>() {
        let length = usize::from(u16::from_be_bytes([l1, l2]));
        let value = after.get(..length)?;
        if [k1, k2] == SEEN {
            let (&[_, family, p1, p2], address) = value.split_first_chunk::<4>()?;
            let address: IpAddr = match family {
                1 => <[u8; 4]>::try_from(unmask(address.get(..4)?)).ok().map(Ipv4Addr::from)?.into(),
                _ => <[u8; 16]>::try_from(unmask(address.get(..16)?)).ok().map(Ipv6Addr::from)?.into(),
            };
            let port = u16::from_be_bytes([p1 ^ COOKIE[0], p2 ^ COOKIE[1]]);
            return Some((number, SocketAddr::new(address, port)));
        }
        rest = after.get(length.next_multiple_of(4)..)?;
    }
    None
}

impl Outside {
    /// Asks for every socket that has no fresh answer.
    pub fn ask(&mut self, now: Instant, sockets: &Sockets, servers: &[SocketAddr]) {
        for own in sockets.places() {
            if self.seen.get(&own).is_some_and(|(_, at)| now < *at + KEPT) {
                continue;
            }
            for server in servers.iter().filter(|server| server.is_ipv4() == own.is_ipv4()) {
                let number: Number = uuid::Uuid::new_v4().into_bytes()[..12].try_into().expect("16 is more than 12");
                self.asked.insert(number, own);
                sockets.send(own, *server, &question(number));
            }
        }
    }

    /// Returns whether this was an answer.
    pub fn arrived(&mut self, now: Instant, data: &[u8]) -> bool {
        let Some((number, seen)) = read(data) else { return false };
        let Some(own) = self.asked.remove(&number) else { return false };
        self.seen.insert(own, (seen, now));
        true
    }

    /// Whether every socket that asked has an answer.
    pub fn is_done(&self) -> bool {
        self.asked.values().all(|own| self.seen.contains_key(own))
    }

    /// What others see, and which own address that is.
    pub fn places(&self) -> Vec<(SocketAddr, SocketAddr)> {
        self.seen.iter().map(|(own, (seen, _))| (*seen, *own)).filter(|(seen, own)| seen != own).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answers_of_the_standard() {
        // From RFC 5769, sections 2.2 and 2.3.
        let head = |length| [&[1, 1, 0, length][..], &COOKIE, &NUMBER].concat();
        const NUMBER: Number = [0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae];
        let software = [&[0x80, 0x22, 0, 0x0b][..], b"test vector "].concat();
        let four = [0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43];
        let answer = [head(28), software.clone(), four.to_vec()].concat();
        assert_eq!(read(&answer), Some((NUMBER, "192.0.2.1:32853".parse().unwrap())));
        let six = [
            0, 0x20, 0, 0x14, 0, 2, 0xa1, 0x47, 0x01, 0x13, 0xa9, 0xfa, 0xa5, 0xd3, 0xf1, 0x79, 0xbc, 0x25, 0xf4, 0xb5,
            0xbe, 0xd2, 0xb9, 0xd9,
        ];
        let answer = [head(40), software, six.to_vec()].concat();
        assert_eq!(read(&answer), Some((NUMBER, "[2001:db8:1234:5678:11:2233:4455:6677]:32853".parse().unwrap())));
        assert_eq!(read(&question(NUMBER)), None);
        assert_eq!(read(b"something else that is long enough"), None);
    }
}

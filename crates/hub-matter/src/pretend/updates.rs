//! Takes new software the way real devices do: hears that there is something, asks what it is, fetches it piece by piece,
//! and starts again with it.

use std::num::NonZeroU8;

use rs_matter::{
    Matter,
    bdx::BdxDownloadInitiator,
    clusters::ota_req::parse_bdx_url,
    crypto::Crypto,
    error::{Error, ErrorCode},
    ota::OtaImageHeader,
    sc::ExchangeInitiator,
    tlv::Octets,
    transport::exchange::Exchange,
};
use sha2::{Digest, Sha256};

use super::Values;
use crate::{
    Value,
    talk::{self, Command},
};

/// The part of a device that takes new software.
pub(super) const TAKES: u32 = 0x2A;
const GIVES: u32 = 0x29;
/// Small, so that there are many of them.
const PIECE: u16 = 256;

/// What a device does with new software.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Updates {
    Installs,
    /// It doesn't like it, and goes on with what it had.
    PutsBack,
    /// It hears that there is something, and does nothing.
    Ignores,
}

/// Somebody has told the device that they have new software.
#[derive(Debug, Clone, Copy)]
pub(super) struct Told {
    pub home: NonZeroU8,
    pub node: u64,
    pub endpoint: u16,
}

/// The file of a maker with new software for the pretend devices, which has so many bytes inside.
pub fn firmware(version: u32, name: &str, size: usize) -> Result<Vec<u8>, crate::MatterError> {
    let inside: Vec<u8> = (0..size).map(|at| (at % 251) as u8).collect();
    let header = OtaImageHeader {
        vendor_id: 0xFFF1,
        product_id: 0x8000,
        software_version: version,
        software_version_str: name,
        payload_size: size as u64,
        min_applicable_software_version: None,
        max_applicable_software_version: None,
        release_notes_url: None,
        image_digest_type: 1,
        image_digest: Octets(&Sha256::digest(&inside)),
    };
    let mut file = vec![0; 512];
    let length = header.encode(&mut file)?;
    file.truncate(length);
    file.extend(inside);
    Ok(file)
}

fn strange(_: crate::MatterError) -> Error {
    ErrorCode::InvalidData.into()
}

/// Fetches what is there. Returns the number and the name of the new version.
pub(super) async fn fetch(
    matter: &Matter<'_>,
    crypto: &impl Crypto,
    Told { home, node, endpoint }: Told,
    now: &Values,
) -> Result<Option<(u32, String)>, Error> {
    let ask = async |command, fields| {
        let exchange = Exchange::initiate(matter, crypto, home, node).await?;
        let command = Command { endpoint, cluster: GIVES, command, fields, is_timed: false };
        talk::command(exchange, &command).await.map_err(strange)
    };
    let about = |attribute| now.get(0, 0x28, attribute).clone();
    let protocols = Value::List(vec![Value::Uint(0)]);
    let query = Value::Struct(vec![(0, about(2)), (1, about(4)), (2, about(9)), (3, protocols)]);
    let there = ask(0, query).await?;
    if there.field(0).and_then(Value::as_int) != Some(0) {
        return Ok(None);
    }
    let text = |field| there.field(field).and_then(Value::as_text).ok_or(ErrorCode::InvalidData);
    let (_, name) = parse_bdx_url(text(2)?)?;
    let exchange = Exchange::initiate(matter, crypto, home, node).await?;
    let mut reader = exchange.download(name.as_bytes(), None, PIECE).await?;
    let (mut file, mut piece) = (Vec::new(), [0; PIECE as usize]);
    loop {
        match reader.read(&mut piece).await? {
            0 => break,
            length => file.extend_from_slice(&piece[..length]),
        }
    }
    let (header, begins) = OtaImageHeader::decode(&file)?;
    if Sha256::digest(&file[begins..]).as_slice() != header.image_digest.0 {
        return Err(ErrorCode::InvalidData.into());
    }
    let token = there.field(5).cloned().ok_or(ErrorCode::InvalidData)?;
    let version = header.software_version;
    let goes_on = ask(2, Value::Struct(vec![(0, token), (1, Value::Uint(version.into()))])).await?;
    let is_now = goes_on.field(0).and_then(Value::as_int) == Some(0);
    Ok(is_now.then(|| (version, header.software_version_str.to_owned())))
}

//! What can be said in one conversation with a device: ask for values, change settings, and have it do something.

use std::num::NonZeroU8;

use rs_matter::{
    im::{AttrDataTag, AttrPath, CmdDataTag, CmdResp, IMStatusCode, ImClient},
    tlv::TLVTag,
    transport::exchange::Exchange,
};

use crate::{Attribute, MatterError, Status, Value, Where, report::Report, value};

/// Something for a device to do.
pub(crate) struct Command {
    pub endpoint: u16,
    pub cluster: u32,
    pub command: u32,
    pub fields: Value,
    /// Nobody can keep the message and send it later.
    pub is_timed: bool,
}

fn refused(code: IMStatusCode, detail: Option<NonZeroU8>) -> MatterError {
    MatterError::Refused(Status { code: code as u8, detail: detail.map(NonZeroU8::get) })
}

/// Everything that fits, with what the device doesn't give.
pub(crate) async fn read(exchange: Exchange<'_>, what: &[Where]) -> Result<Report, MatterError> {
    let paths: Vec<AttrPath> = what.iter().map(AttrPath::from).collect();
    let mut report = Report::default();
    let request = exchange.read_with(|request| request.attr_requests_from(&paths)?.fabric_filtered(false)?.end());
    let mut piece = Some(request.await?);
    while let Some(now) = piece {
        report.add(&now.response()?)?;
        piece = now.complete().await?;
    }
    Ok(report)
}

/// Changes settings in this order.
pub(crate) async fn write(exchange: Exchange<'_>, what: &[(Attribute, Value)]) -> Result<(), MatterError> {
    let request = exchange.write_with(None, |request| {
        let mut writes = request.write_requests()?;
        for (Attribute { endpoint, cluster, attribute }, value) in what {
            let write = writes.push()?.path(*endpoint, *cluster, *attribute)?;
            writes = write.data(|to| value::write(value, &TLVTag::Context(AttrDataTag::Data as u8), to))?.end()?;
        }
        writes.end()?.end()
    });
    let answer = request.await?;
    for written in answer.response()?.write_responses.iter() {
        let status = written?.status;
        if status.status != IMStatusCode::Success {
            return Err(refused(status.status, status.cluster_status));
        }
    }
    Ok(())
}

/// Returns what the device says about it.
pub(crate) async fn command(exchange: Exchange<'_>, command: &Command) -> Result<Value, MatterError> {
    let Command { endpoint, cluster, command, fields, is_timed } = command;
    // Time enough for the second message, and short enough that keeping the first one is of no use.
    let limit = is_timed.then_some(10_000);
    let request = exchange.invoke_with(limit, |request| {
        let commands = request.suppress_response(false)?.timed_request(*is_timed)?.invoke_requests()?;
        let one = commands.push()?.path(*endpoint, *cluster, *command)?;
        one.data(|to| value::write(fields, &TLVTag::Context(CmdDataTag::Data as u8), to))?.end()?.end()?.end()
    });
    let mut said = Value::NOTHING;
    let mut piece = Some(request.await?);
    while let Some(now) = piece {
        if let Some(answer) = now.response()? {
            for one in answer.invoke_responses.iter().flat_map(|answers| answers.iter()) {
                match one? {
                    CmdResp::Cmd(answer) => said = value::read(&answer.data)?,
                    CmdResp::Status(answer) if answer.status.status != IMStatusCode::Success => {
                        return Err(refused(answer.status.status, answer.status.cluster_status));
                    }
                    CmdResp::Status(_) => {}
                }
            }
        }
        piece = now.complete().await?;
    }
    Ok(said)
}

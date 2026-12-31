//! In place of the node where OpenThread can't be built: its code needs GCC or Clang, and not the compiler of Microsoft.
//! The smart home for Windows is made with GCC (`web.yml`), so this is only in what people build there themselves.

use tokio::sync::{mpsc::UnboundedReceiver, oneshot, watch};

use crate::{Join, Port, State, ThreadError, network::Ask};

pub async fn run(
    _: Port,
    _: Join,
    _: UnboundedReceiver<Ask>,
    _: &watch::Sender<State>,
    starts: oneshot::Sender<Result<(), ThreadError>>,
) -> Result<(), ThreadError> {
    let _ = starts.send(Err(ThreadError::NotBuilt));
    Err(ThreadError::NotBuilt)
}

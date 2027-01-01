//! In place of the node where OpenThread can't be built: its code needs GCC or Clang, and not the compiler of Microsoft.
//! The smart home for Windows is made with GCC (`web.yml`), so this is only in what people build there themselves.

use tokio::sync::{mpsc::UnboundedReceiver, oneshot};

use crate::{
    Join, Port, ThreadError,
    network::{Ask, Says},
};

pub async fn run(
    _: Port,
    _: Join,
    _: UnboundedReceiver<Ask>,
    _: &Says,
    starts: oneshot::Sender<Result<(), ThreadError>>,
) -> Result<(), ThreadError> {
    let _ = starts.send(Err(ThreadError::NotBuilt));
    Err(ThreadError::NotBuilt)
}

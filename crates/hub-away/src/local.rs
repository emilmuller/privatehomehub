use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
};

use tokio::{
    io::copy_bidirectional_with_sizes,
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

use crate::{
    AwayError, Result,
    line::{Line, hang_up},
};

const PIECE: usize = 64 * 1024;

/// An address on this device that leads to the hub.
///
/// Other programs on the device can use the address as well. All they find there is the hub's own door, as they would
/// at home, and it asks them who they are.
pub struct Local {
    pub address: SocketAddr,
    work: JoinHandle<()>,
}

impl Local {
    pub async fn open(line: Arc<Line>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.map_err(AwayError::setup)?;
        let address = listener.local_addr().map_err(AwayError::setup)?;
        Ok(Self { address, work: tokio::spawn(pass_on(listener, line)) })
    }
}

impl Drop for Local {
    /// What is on its way still arrives.
    fn drop(&mut self) {
        self.work.abort();
    }
}

async fn pass_on(listener: TcpListener, line: Arc<Line>) {
    while let Ok((caller, _)) = listener.accept().await {
        let line = line.clone();
        tokio::spawn(async move {
            if let Err(error) = carry(&line, caller).await {
                tracing::debug!(%error, "something did not get to the hub");
            }
        });
    }
}

async fn carry(line: &Line, mut caller: TcpStream) -> Result<()> {
    _ = caller.set_nodelay(true);
    let (connection, mut stream) = line.stream().await?;
    let carried = copy_bidirectional_with_sizes(&mut caller, &mut stream, PIECE, PIECE).await;
    // Somebody gave up without having heard a word. Then the hub is not at the other end any more, such as after this
    // device slept, and the next one should not have to find that out as well.
    if matches!(carried, Ok((1.., 0))) {
        hang_up(&connection);
    }
    Ok(())
}

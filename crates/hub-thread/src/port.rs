//! The USB port with the antenna on it.
//!
//! Two threads read and write, because reading must never pause: the antenna has little room to keep what nobody has
//! taken yet. The same code works on every system.

use std::{future::pending, io, path::Path, sync::Arc, time::Duration};

use embedded_io_async::{ErrorType, Read, Write};
use serial2::{FlowControl, SerialPort, Settings};
use tokio::sync::{
    mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    watch,
};

/// How fast both antennas of Home Assistant (ZBT-1 and ZBT-2) talk with their firmware for Thread.
pub const SPEED: u32 = 460_800;

pub struct Port {
    heard: UnboundedReceiver<Vec<u8>>,
    /// Read from the port, but not yet asked for.
    left: Vec<u8>,
    says: UnboundedSender<Vec<u8>>,
    is_over: watch::Receiver<bool>,
}

impl Port {
    pub fn open(path: impl AsRef<Path>, speed: u32) -> io::Result<Self> {
        let port = SerialPort::open(path, |mut settings: Settings| {
            settings.set_raw();
            settings.set_baud_rate(speed)?;
            // On Windows, serial2 would turn RTS on and off with every message, which is meant for another kind of port.
            settings.set_flow_control(if cfg!(windows) { FlowControl::None } else { FlowControl::RtsCts });
            Ok(settings)
        })?;
        // Both signals say that somebody is there. On a ZBT-2, RTS without DTR restarts the radio, so DTR comes first.
        // Not every port has them.
        for (name, result) in [("DTR", port.set_dtr(true)), ("RTS", port.set_rts(true))] {
            if let Err(error) = result {
                tracing::debug!("The port has no {name}: {error}");
            }
        }
        Self::on(port)
    }

    /// Talks over a port that is open already.
    pub fn on(mut port: SerialPort) -> io::Result<Self> {
        port.set_read_timeout(Duration::from_millis(200))?;
        port.set_write_timeout(Duration::from_secs(2))?;
        let port = Arc::new(port);
        let (hears, heard) = unbounded_channel();
        let (says, mut said) = unbounded_channel::<Vec<u8>>();
        let (over, is_over) = watch::channel(false);
        let (ear, over) = (port.clone(), Arc::new(over));
        let end = over.clone();
        std::thread::Builder::new().name("antenna, reading".into()).spawn(move || {
            let mut buffer = [0; 4096];
            while !hears.is_closed() {
                match ear.read(&mut buffer) {
                    Ok(length @ 1..) => {
                        let _ = hears.send(buffer[..length].to_vec());
                    }
                    Err(error) if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
                    Ok(_) => break,
                    Err(error) => {
                        tracing::warn!("The antenna can't be heard anymore: {error}");
                        break;
                    }
                }
            }
            end.send_replace(true);
        })?;
        std::thread::Builder::new().name("antenna, writing".into()).spawn(move || {
            while let Some(bytes) = said.blocking_recv() {
                if let Err(error) = port.write_all(&bytes) {
                    tracing::warn!("The antenna takes nothing anymore: {error}");
                    over.send_replace(true);
                    return;
                }
            }
        })?;
        Ok(Self { heard, left: Vec::new(), says, is_over })
    }

    /// Whether the antenna was pulled out, or is gone for another reason.
    pub(crate) fn is_over(&self) -> watch::Receiver<bool> {
        self.is_over.clone()
    }
}

impl ErrorType for Port {
    type Error = io::Error;
}

// OpenThread has no answer to a radio that is gone. So these wait forever then, and whoever runs OpenThread looks at
// `is_over` and ends all of it.

impl Read for Port {
    async fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.left.is_empty() {
            match self.heard.recv().await {
                Some(bytes) => self.left = bytes,
                None => pending().await,
            }
        }
        let length = self.left.len().min(buffer.len());
        buffer[..length].copy_from_slice(&self.left[..length]);
        self.left.drain(..length);
        Ok(length)
    }
}

impl Write for Port {
    async fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.says.send(bytes.to_vec()).is_err() {
            pending().await
        }
        Ok(bytes.len())
    }

    async fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

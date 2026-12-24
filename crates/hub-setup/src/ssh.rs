use std::{io, path::Path, sync::Arc, time::Duration};

use flate2::{Compression, read::GzEncoder};
use hub_keeper::{KEEPER, SERVER};
use russh::{
    ChannelMsg, Disconnect,
    client::{self, AuthResult, Handle},
    keys::{PublicKeyOrCertificate, check_known_hosts},
};
use tokio::{io::BufReader, net::TcpStream, time::timeout};

use crate::{Done, Error, Result, Stage, hub::listen};

const PORT: u16 = 22;
const PATIENCE: Duration = Duration::from_secs(10);
/// What a Raspberry Pi is called unless somebody gave it another name.
const RASPBERRY_PI: &str = "raspberrypi.local";
/// Where the programs wait until they put themselves in place.
const WAITING: &str = ".cache/private-home-hub-setup";

/// Another computer in the same network, and somebody who may use it.
pub struct Computer {
    /// Such as `raspberrypi.local` or `192.168.1.20`, with or without a port.
    pub address: String,
    pub user: String,
    pub password: String,
}

/// A Raspberry Pi in this network that lets people in, if there is one with its usual name.
pub async fn likely_computer() -> Option<String> {
    let connected = timeout(PATIENCE, TcpStream::connect((RASPBERRY_PI, PORT))).await;
    matches!(connected, Ok(Ok(_))).then(|| RASPBERRY_PI.into())
}

pub(crate) struct Remote(Handle<Greeter>);

struct Greeter {
    host: String,
    port: u16,
}

impl client::Handler for Greeter {
    type Error = russh::Error;

    /// Most people set this computer up for the first time, right next to it, and there is nothing yet to compare it
    /// with. Whoever has been on it before, with the usual programs, does not give their password to another one.
    async fn check_server_key(&mut self, shown: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = shown else { return Ok(true) };
        let compared = check_known_hosts(&self.host, self.port, key);
        Ok(!matches!(compared, Err(russh::keys::Error::KeyChanged { .. })))
    }
}

impl Remote {
    pub async fn reach(computer: &Computer) -> Result<Self> {
        let (host, port) = parts(&computer.address);
        let greeter = Greeter { host: host.clone(), port };
        let mut config = client::Config::default();
        config.keepalive_interval = Some(Duration::from_secs(15));
        // While the hub makes its database, for example, there is nothing to hear for a while.
        config.keepalive_max = 20;
        let mut session = timeout(PATIENCE, client::connect(Arc::new(config), (host.clone(), port), greeter))
            .await
            .map_err(|_| Error::Unreachable)?
            .map_err(|error| match error {
                russh::Error::IO(_) => Error::Unreachable,
                russh::Error::UnknownKey => Error::NotSuited(format!(
                    "this is not the computer that was there the last time. If you have set it up anew, \
                     \"ssh-keygen -R {host}\" makes this one forget the old one"
                )),
                other => other.into(),
            })?;
        match session.authenticate_password(computer.user.trim(), &*computer.password).await? {
            AuthResult::Success => Ok(Self(session)),
            AuthResult::Failure { .. } => Err(Error::WrongPassword),
        }
    }

    /// Which programs that computer needs.
    pub async fn target(&self) -> Result<&'static str> {
        // A Raspberry Pi can have a processor with 64 bits and a system with 32.
        let about = self.ask("uname -s; uname -m; getconf LONG_BIT; id -u").await?;
        target(&about).map_err(|why| Error::NotSuited(why.into()))
    }

    /// Brings the programs over and lets the hub put itself in its place.
    pub async fn install(self, programs: &Path, arguments: &[&str], heard: &impl Fn(Stage)) -> Result<Done> {
        self.ask(&format!("rm -rf {WAITING} && mkdir -p {WAITING} && chmod 700 {WAITING}")).await?;
        let sizes = [SERVER, KEEPER].map(|program| std::fs::metadata(programs.join(program)).map(|file| file.len()));
        let all = sizes.into_iter().sum::<io::Result<u64>>()?.max(1) as f32;
        let mut sent = 0;
        for program in [SERVER, KEEPER] {
            self.send(&programs.join(program), &format!("{WAITING}/{program}"), |bytes| {
                heard(Stage::Sending((sent + bytes) as f32 / all));
            })
            .await?;
            sent += std::fs::metadata(programs.join(program))?.len();
        }
        let mut channel = self.0.channel_open_session().await?;
        channel.exec(true, format!("{WAITING}/{SERVER} {} 2>/dev/null", arguments.join(" "))).await?;
        let done = listen(BufReader::new(channel.make_reader()), heard).await;
        drop(channel);
        let _ = self.ask(&format!("rm -rf {WAITING}")).await;
        let _ = self.0.disconnect(Disconnect::ByApplication, "", "en").await;
        done
    }

    /// Runs something there and returns what it says.
    async fn ask(&self, command: &str) -> Result<String> {
        let mut channel = self.0.channel_open_session().await?;
        channel.exec(true, command).await?;
        finish(&mut channel).await
    }

    /// Writes a program to that computer. `heard` hears how much of it is through.
    async fn send(&self, program: &Path, to: &str, heard: impl Fn(u64)) -> Result<()> {
        let mut channel = self.0.channel_open_session().await?;
        channel.exec(true, format!("gunzip > {to} && chmod 700 {to}")).await?;
        // Wireless networks are slower than this computer can make it smaller.
        let mut packed = GzEncoder::new(Counted { file: std::fs::File::open(program)?, read: 0 }, Compression::fast());
        let mut piece = vec![0; 1 << 17];
        loop {
            let read = tokio::task::block_in_place(|| io::Read::read(&mut packed, &mut piece))?;
            if read == 0 {
                break;
            }
            channel.data(&piece[..read]).await?;
            heard(packed.get_ref().read);
        }
        channel.eof().await?;
        finish(&mut channel).await.map(drop)
    }
}

/// Waits for the end of a command, and returns what it said.
async fn finish(channel: &mut russh::Channel<client::Msg>) -> Result<String> {
    let (mut said, mut complaint, mut status) = (Vec::new(), Vec::new(), None);
    while let Some(message) = channel.wait().await {
        match message {
            ChannelMsg::Data { data } => said.extend_from_slice(&data),
            ChannelMsg::ExtendedData { data, .. } => complaint.extend_from_slice(&data),
            ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
            _ => {}
        }
    }
    match status {
        Some(0) => Ok(String::from_utf8_lossy(&said).into_owned()),
        _ => Err(Error::NotSuited(match String::from_utf8_lossy(&complaint).trim() {
            "" => "that computer did not do what it was asked".into(),
            words => format!("that computer says: {words}"),
        })),
    }
}

/// Knows how much was read from it.
struct Counted {
    file: std::fs::File,
    read: u64,
}

impl io::Read for Counted {
    fn read(&mut self, piece: &mut [u8]) -> io::Result<usize> {
        let read = self.file.read(piece)?;
        self.read += read as u64;
        Ok(read)
    }
}

/// Reads what that computer says about itself: its system, its processor, how many bits it uses, and the number of the
/// user.
fn target(about: &str) -> Result<&'static str, &'static str> {
    // Whatever it says to everybody who comes in stands before that.
    let lines: Vec<&str> = about.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let [.., system, processor, bits, user] = lines[..] else {
        return Err("nobody knows what kind of computer that is");
    };
    match (system, processor, bits, user) {
        ("Linux", _, _, "0") => {
            Err("the hub cannot belong to the user root. Use the name of an ordinary user of that computer")
        }
        ("Linux", "aarch64", "64", _) => Ok("aarch64-unknown-linux-gnu"),
        ("Linux", "x86_64", "64", _) => Ok("x86_64-unknown-linux-gnu"),
        ("Linux", ..) => Err("the hub needs a computer with a 64-bit system, such as Raspberry Pi OS (64-bit)"),
        _ => Err("the hub can only be put onto computers with Linux from here"),
    }
}

/// The name or the address of a computer alone, without the port that something on it is reached at.
pub fn host(address: &str) -> String {
    parts(address).0
}

/// What people type: a name or an address, perhaps with a port.
fn parts(address: &str) -> (String, u16) {
    let address = address.trim();
    let (host, port) = match address.rsplit_once(':') {
        // An address with many colons has no port, unless it is in brackets.
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => (host, port.parse().ok()),
        _ => (address, None),
    };
    (host.trim_start_matches('[').trim_end_matches(']').into(), port.unwrap_or(PORT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_gets_the_right_programs() {
        assert_eq!(target("Linux\naarch64\n64\n1000\n"), Ok("aarch64-unknown-linux-gnu"));
        assert_eq!(target("Welcome!\n\nLinux\nx86_64\n64\n1000\n"), Ok("x86_64-unknown-linux-gnu"));
        // A 64-bit kernel with a 32-bit system on top.
        assert!(target("Linux\naarch64\n32\n1000\n").unwrap_err().contains("64-bit"));
        assert!(target("Linux\narmv7l\n32\n1000\n").unwrap_err().contains("64-bit"));
        assert!(target("Linux\nx86_64\n64\n0\n").unwrap_err().contains("root"));
        assert!(target("Darwin\narm64\n64\n501\n").is_err());
        assert!(target("").is_err());
    }

    #[test]
    fn addresses_get_their_port() {
        assert_eq!(parts(" raspberrypi.local "), ("raspberrypi.local".into(), 22));
        assert_eq!(parts("192.168.1.20:2222"), ("192.168.1.20".into(), 2222));
        assert_eq!(parts("fd00::1"), ("fd00::1".into(), 22));
        assert_eq!(parts("[fd00::1]:2222"), ("fd00::1".into(), 2222));
    }
}

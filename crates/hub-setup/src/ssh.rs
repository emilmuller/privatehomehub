use std::{io, path::Path, sync::Arc, time::Duration};

use flate2::{Compression, read::GzEncoder};
use hub_keeper::{KEEPER, SERVER};
use russh::{
    ChannelMsg, Disconnect,
    client::{self, AuthResult, Handle},
    keys::{PublicKeyOrCertificate, check_known_hosts},
};
use tokio::{io::BufReader, net::TcpStream, time::timeout};
use zeroize::Zeroizing;

use crate::{Done, Error, Result, Stage, hub::listen};

const PORT: u16 = 22;
const PATIENCE: Duration = Duration::from_secs(10);
/// What a Raspberry Pi is called unless somebody gave it another name.
const RASPBERRY_PI: &str = "raspberrypi.local";
/// Where the programs wait until they put themselves in place.
const WAITING: &str = ".cache/private-home-hub-setup";
/// What that computer says when it can't even start them, such as that its system is too old.
const TROUBLE: &str = "trouble.txt";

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

pub(crate) struct Remote {
    session: Handle<Greeter>,
    /// That computer asks for it once more before somebody may install something for everybody.
    password: Zeroizing<String>,
}

pub(crate) struct Greeter {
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

/// The hub gets an account of its own there, which only an administrator can make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Administrator {
    Already,
    WithoutPassword,
    /// As it is on a Raspberry Pi since 2026.
    WithPassword,
}

impl Administrator {
    fn words(self) -> &'static str {
        match self {
            Self::Already => "",
            Self::WithoutPassword => "sudo -n ",
            Self::WithPassword => "sudo -S -p '' ",
        }
    }
}

/// Says hello to another computer. Who is there has to show who they are after that.
pub(crate) async fn connect(host: &str, port: u16) -> Result<Handle<Greeter>> {
    let greeter = Greeter { host: host.to_owned(), port };
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(15));
    // While the hub makes its database, for example, there is nothing to hear for a while.
    config.keepalive_max = 20;
    timeout(PATIENCE, client::connect(Arc::new(config), (host, port), greeter))
        .await
        .map_err(|_| Error::Unreachable)?
        .map_err(|error| match error {
            russh::Error::IO(_) => Error::Unreachable,
            russh::Error::UnknownKey => Error::NotSuited(format!(
                "the identity of this computer has changed. If you reinstalled it, run \"ssh-keygen -R {host}\" \
                 on this one and try again"
            )),
            other => other.into(),
        })
}

impl Remote {
    pub async fn reach(computer: &Computer) -> Result<Self> {
        let (host, port) = parts(&computer.address);
        let mut session = connect(&host, port).await?;
        match session.authenticate_password(computer.user.trim(), &*computer.password).await? {
            AuthResult::Success => Ok(Self { session, password: computer.password.clone().into() }),
            AuthResult::Failure { .. } => Err(Error::WrongPassword),
        }
    }

    /// Which programs that computer needs.
    pub async fn target(&self) -> Result<&'static str> {
        // A Raspberry Pi can have a processor with 64 bits and a system with 32.
        let about = self.ask("uname -s; uname -m; getconf LONG_BIT").await?;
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
        let administrator = self.administrator().await?;
        let mut channel = self.session.channel_open_session().await?;
        let command = format!(
            "{}\"$HOME/{WAITING}/{SERVER}\" {} 2>{WAITING}/{TROUBLE}",
            administrator.words(),
            arguments.join(" ")
        );
        channel.exec(true, command).await?;
        if administrator == Administrator::WithPassword {
            // Only there, because everybody on that computer can see the words that a program starts with.
            channel.data(format!("{}\n", *self.password).as_bytes()).await?;
        }
        channel.eof().await?;
        let done = listen(BufReader::new(channel.make_reader()), heard).await;
        drop(channel);
        let trouble = self.ask(&format!("tail -n 3 {WAITING}/{TROUBLE}; rm -rf {WAITING}")).await;
        let _ = self.session.disconnect(Disconnect::ByApplication, "", "en").await;
        match (done, trouble.as_deref().map(str::trim)) {
            (Err(Error::Silent), Ok(why)) if !why.is_empty() => Err(Error::Hub(why.into())),
            (done, _) => done,
        }
    }

    /// How whoever signed in there becomes an administrator.
    async fn administrator(&self) -> Result<Administrator> {
        let already = self
            .ask("if [ \"$(id -u)\" = 0 ]; then echo root; elif sudo -n true 2>/dev/null; then echo free; fi")
            .await?;
        match already.lines().last().map(str::trim) {
            Some("root") => return Ok(Administrator::Already),
            Some("free") => return Ok(Administrator::WithoutPassword),
            _ => {}
        }
        let mut channel = self.session.channel_open_session().await?;
        channel.exec(true, "sudo -S -p '' true").await?;
        channel.data(format!("{}\n", *self.password).as_bytes()).await?;
        channel.eof().await?;
        finish(&mut channel).await.map(|_| Administrator::WithPassword).map_err(|error| {
            tracing::warn!(%error, "sudo refused");
            Error::NotSuited("this user isn't allowed to install programs. Sign in as a user who can use sudo".into())
        })
    }

    /// Runs something there and returns what it says.
    async fn ask(&self, command: &str) -> Result<String> {
        let mut channel = self.session.channel_open_session().await?;
        channel.exec(true, command).await?;
        finish(&mut channel).await
    }

    /// Writes a program to that computer. `heard` hears how much of it is through.
    async fn send(&self, program: &Path, to: &str, heard: impl Fn(u64)) -> Result<()> {
        let mut channel = self.session.channel_open_session().await?;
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

/// What a command on another computer has said until it ended.
#[derive(Default)]
pub(crate) struct Heard {
    pub said: String,
    complaint: String,
    status: Option<u32>,
}

impl Heard {
    pub fn result(self) -> Result<String> {
        match self.status {
            Some(0) => Ok(self.said),
            _ => Err(Error::NotSuited(match self.complaint.trim() {
                "" => "a command failed on that computer".into(),
                words => format!("a command failed on that computer: {words}"),
            })),
        }
    }
}

pub(crate) async fn hear(channel: &mut russh::Channel<client::Msg>) -> Heard {
    let (mut said, mut complaint, mut status) = (Vec::new(), Vec::new(), None);
    while let Some(message) = channel.wait().await {
        match message {
            ChannelMsg::Data { data } => said.extend_from_slice(&data),
            ChannelMsg::ExtendedData { data, .. } => complaint.extend_from_slice(&data),
            ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
            _ => {}
        }
    }
    let words = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
    Heard { said: words(said), complaint: words(complaint), status }
}

/// Waits for the end of a command, and returns what it said.
async fn finish(channel: &mut russh::Channel<client::Msg>) -> Result<String> {
    hear(channel).await.result()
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

/// Reads what that computer says about itself: its system, its processor, and how many bits it uses.
fn target(about: &str) -> Result<&'static str, &'static str> {
    // Whatever it says to everybody who comes in stands before that.
    let lines: Vec<&str> = about.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let [.., system, processor, bits] = lines[..] else {
        return Err("the operating system of that computer is unknown");
    };
    match (system, processor, bits) {
        ("Linux", "aarch64", "64") => Ok("aarch64-unknown-linux-gnu"),
        ("Linux", "x86_64", "64") => Ok("x86_64-unknown-linux-gnu"),
        ("Linux", ..) => Err("the hub needs a 64-bit system, such as Raspberry Pi OS (64-bit)"),
        _ => Err("from here, the hub can only be installed on computers with Linux"),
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
        assert_eq!(target("Linux\naarch64\n64\n"), Ok("aarch64-unknown-linux-gnu"));
        assert_eq!(target("Welcome!\n\nLinux\nx86_64\n64\n"), Ok("x86_64-unknown-linux-gnu"));
        // A 64-bit kernel with a 32-bit system on top.
        assert!(target("Linux\naarch64\n32\n").unwrap_err().contains("64-bit"));
        assert!(target("Linux\narmv7l\n32\n").unwrap_err().contains("64-bit"));
        assert!(target("Darwin\narm64\n64\n").is_err());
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

//! Has another program draw diagrams, see `hub-diagrams`. Both write lines of JSON: the app an [`Order`], and the program
//! questions about how wide words are, until the diagram is [`Said::Drawn`].

use std::{
    borrow::Cow,
    io::{self, BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Mutex, PoisonError,
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{Figure, Look, Words};

/// The name of the program.
pub const DRAWER: &str = "homehub-diagrams";

/// Everything that was ever drawn in a chat takes a small part of this.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Debug, Serialize, Deserialize)]
pub struct Order<'a> {
    pub source: Cow<'a, str>,
    pub look: Cow<'a, Look>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Said<'a> {
    /// The app answers with a number, or with nothing if it has no such letters.
    HowWide(Words<'a>),
    Drawn(Result<Figure, String>),
}

/// The program, which goes on for a while after each diagram, because a text often has several.
struct Drawer {
    child: Child,
    to: ChildStdin,
    said: Receiver<String>,
}

static RUNNING: Mutex<Option<Drawer>> = Mutex::new(None);

/// Has the `program` draw a diagram. `width` measures words the way the app will draw them.
pub fn drawn_by(
    program: &Path,
    source: &str,
    look: &Look,
    width: impl Fn(Words<'_>) -> Option<f32>,
) -> Result<Figure, String> {
    let order = Order { source: source.into(), look: Cow::Borrowed(look) };
    let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    // One that has had nothing to do for a while ends by itself.
    if let Some(mut drawer) = running.take()
        && let Ok(drawn) = drawer.draw(&order, &width)
    {
        *running = Some(drawer);
        return drawn;
    }
    let mut drawer = Drawer::start(program).map_err(|error| format!("the program can't be started: {error}"))?;
    let drawn = drawer.draw(&order, &width).map_err(|error| error.to_string())?;
    *running = Some(drawer);
    drawn
}

impl Drawer {
    fn start(program: &Path) -> io::Result<Self> {
        let mut command = Command::new(program);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // Otherwise a black window flashes up.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        let mut child = command.spawn()?;
        let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("nobody can talk to it"));
        };
        let (say, said) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(from).lines().map_while(Result::ok) {
                if say.send(line).is_err() {
                    return;
                }
            }
        });
        Ok(Self { child, to, said })
    }

    /// An error is about the program. That a diagram can't be drawn is an answer like any other.
    fn draw(
        &mut self,
        order: &Order<'_>,
        width: &impl Fn(Words<'_>) -> Option<f32>,
    ) -> io::Result<Result<Figure, String>> {
        self.say(order)?;
        loop {
            let line = self.said.recv_timeout(PATIENCE).map_err(|error| match error {
                RecvTimeoutError::Timeout => io::Error::new(io::ErrorKind::TimedOut, "the program takes too long"),
                RecvTimeoutError::Disconnected => io::Error::new(io::ErrorKind::BrokenPipe, "the program has ended"),
            })?;
            match serde_json::from_str(&line)? {
                Said::HowWide(words) => self.say(&width(words))?,
                Said::Drawn(drawn) => return Ok(drawn),
            }
        }
    }

    fn say(&mut self, what: &impl Serialize) -> io::Result<()> {
        let mut line = serde_json::to_vec(what)?;
        line.push(b'\n');
        self.to.write_all(&line)
    }
}

impl Drop for Drawer {
    fn drop(&mut self) {
        // It has no files open and nothing to put away.
        _ = self.child.kill();
        _ = self.child.wait();
    }
}

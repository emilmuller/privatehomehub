use std::{
    io,
    path::{Path, PathBuf},
    process::{Child, ChildStdin},
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use parking_lot::Mutex;

use crate::{
    file_name,
    keep::{Breaks, start},
};

/// How often to look whether it still runs, and whether somebody wants something.
const LOOK: Duration = Duration::from_millis(200);
/// It says goodbye to the devices first.
const TO_END: Duration = Duration::from_secs(10);

/// A program that runs next to the hub for as long as this is there.
///
/// It is on its own: it goes on while the hub starts, updates or falls over, and the hub doesn't notice when it ends. Like
/// the hub, it is started with [`KEPT`](crate::KEPT), and ends when its input does.
#[derive(Debug)]
pub struct Beside {
    wanted: Arc<Mutex<Wanted>>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Debug, Default)]
struct Wanted {
    is_over: bool,
    /// The program hears that it should end when this closes.
    input: Option<ChildStdin>,
    /// Another version is there, and the one that runs should make room for it.
    is_renewed: bool,
}

impl Beside {
    /// Starts it, and again whenever it ends. If it isn't there, this waits for [`Self::renew`].
    pub fn keep(program: PathBuf, arguments: Vec<String>) -> Self {
        Self::keep_with(program, arguments, Breaks::default())
    }

    pub(crate) fn keep_with(program: PathBuf, arguments: Vec<String>, breaks: Breaks) -> Self {
        let wanted = Arc::new(Mutex::new(Wanted::default()));
        let thread = thread::spawn({
            let wanted = wanted.clone();
            move || run(&program, &arguments, &wanted, breaks)
        });
        Self { wanted, thread: Some(thread) }
    }

    /// The version that is there now takes the place of the one that runs.
    pub fn renew(&self) {
        let mut wanted = self.wanted.lock();
        wanted.is_renewed = true;
        wanted.input = None;
    }
}

impl Drop for Beside {
    /// Waits until it has ended.
    fn drop(&mut self) {
        {
            let mut wanted = self.wanted.lock();
            wanted.is_over = true;
            wanted.input = None;
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(program: &Path, arguments: &[String], wanted: &Mutex<Wanted>, mut breaks: Breaks) {
    let name = program.file_name().unwrap_or_default().display();
    while !wanted.lock().is_over {
        wanted.lock().is_renewed = false;
        let since = Instant::now();
        let ended = match program.exists().then(|| start(program, arguments)) {
            Some(Ok((mut child, input))) => {
                let mut now = wanted.lock();
                now.input = input.filter(|_| !now.is_over && !now.is_renewed);
                drop(now);
                Some(wait(&mut child, wanted).map_or_else(|error| error.to_string(), |status| status.to_string()))
            }
            Some(Err(error)) => Some(error.to_string()),
            None => None,
        };
        let pause = match ended {
            Some(_) if wanted.lock().is_renewed => continue,
            Some(ended) => {
                if !wanted.lock().is_over {
                    tracing::error!("{name} ended: {ended}");
                }
                breaks.next(since.elapsed())
            }
            None => Duration::MAX,
        };
        let since = Instant::now();
        while since.elapsed() < pause {
            thread::sleep(LOOK.min(pause));
            let now = wanted.lock();
            if now.is_over || now.is_renewed {
                break;
            }
        }
    }
}

/// Until it has ended. Whoever is asked to end and doesn't is stopped.
fn wait(child: &mut Child, wanted: &Mutex<Wanted>) -> io::Result<std::process::ExitStatus> {
    let mut asked = None;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if wanted.lock().input.is_none() && asked.get_or_insert_with(Instant::now).elapsed() > TO_END {
            child.kill()?;
            return child.wait();
        }
        thread::sleep(LOOK);
    }
}

/// The smart home of the programs in this folder, with the data of the hub that is started with these arguments.
pub(crate) fn smart_home(programs: &Path, arguments: &[String], breaks: Breaks) -> Beside {
    let data = arguments.iter().filter(|argument| argument.starts_with("--data=")).cloned().collect();
    Beside::keep_with(programs.join(file_name(crate::SMART_HOME)), data, breaks)
}

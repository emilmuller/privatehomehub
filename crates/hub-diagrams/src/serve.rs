use std::{
    io::{self, BufRead, Write},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver},
    },
    thread,
    time::Duration,
};

use hub_figures::{Order, Said, Words};
use serde::{Serialize, de::DeserializeOwned};

use crate::diagram;

/// The app starts another one if there is something to draw after this.
const IDLE: Duration = Duration::from_secs(120);

/// Draws diagrams for the app at the other end, see `hub_figures::drawn_by`. Ends when nobody wants another one.
pub fn serve(from: impl BufRead + Send + 'static, to: impl Write + Send + 'static) -> io::Result<()> {
    let (say, said) = mpsc::channel();
    thread::spawn(move || {
        for line in from.lines().map_while(Result::ok) {
            if say.send(line).is_err() {
                return;
            }
        }
    });
    let app = Arc::new(Mutex::new(App { said, to }));
    loop {
        let order: Option<Order<'static>> = lock(&app).hear(IDLE)?;
        let Some(Order { source, look }) = order else { return Ok(()) };
        let asks = app.clone();
        let width = move |words: Words<'_>| lock(&asks).ask(words);
        let drawn = diagram(&source, &look, width);
        lock(&app).say(&Said::Drawn(drawn))?;
    }
}

struct App<W> {
    said: Receiver<String>,
    to: W,
}

fn lock<W>(app: &Mutex<App<W>>) -> std::sync::MutexGuard<'_, App<W>> {
    app.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<W: Write> App<W> {
    /// Nothing if the app is gone or says nothing.
    fn hear<T: DeserializeOwned>(&mut self, patience: Duration) -> io::Result<Option<T>> {
        let Ok(line) = self.said.recv_timeout(patience) else { return Ok(None) };
        Ok(Some(serde_json::from_str(&line)?))
    }

    fn say(&mut self, what: &impl Serialize) -> io::Result<()> {
        let mut line = serde_json::to_vec(what)?;
        line.push(b'\n');
        self.to.write_all(&line)?;
        self.to.flush()
    }

    fn ask(&mut self, words: Words<'_>) -> Option<f32> {
        self.say(&Said::HowWide(words)).ok()?;
        self.hear::<Option<f32>>(IDLE).ok()??
    }
}

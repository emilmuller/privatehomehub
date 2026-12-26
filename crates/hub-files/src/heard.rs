//! What is said in recordings and videos: written down in the background, and found like what is written in documents.

use std::{
    collections::HashSet,
    io::Cursor,
    path::PathBuf,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use bytes::Bytes;
use hub_hearing::{Heard, Hearing, HearingError, Kind, Sound, Whole};
use hub_protocol::File;
use hub_reader::{Page, Reading};

use crate::{
    Files, FilesError, Result,
    items::blob_id,
    previews::BlobReader,
    texts::{Job, TRIES, jobs},
};

/// Seconds that become one page.
const PAGE: f32 = 5. * 60.;
/// Nobody listens to more of a file than this.
const LONGEST: f32 = 6. * 60. * 60.;
/// And of something that is not stored among the files, for which somebody waits.
const LONGEST_LOOSE: f32 = 10. * 60.;
/// Somebody who asks for a file waits this long. The hub goes on afterwards.
const PATIENCE: Duration = Duration::from_secs(40);

/// What listens. The models are only downloaded once there is something to listen to.
pub(crate) struct Ears {
    /// `None` if the hub should not listen.
    pub folder: Option<PathBuf>,
    hearing: Mutex<Option<Hearing>>,
    /// The files that are being listened to.
    busy: Mutex<HashSet<Vec<u8>>>,
}

/// Marks a file as being listened to until dropped.
struct Busy<'a>(&'a Ears, &'a [u8]);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.lock().unwrap_or_else(PoisonError::into_inner).remove(self.1);
    }
}

impl Ears {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self { folder, hearing: Mutex::default(), busy: Mutex::default() }
    }

    pub fn rest(&self) {
        if let Some(hearing) = &*self.hearing.lock().unwrap_or_else(PoisonError::into_inner) {
            hearing.release(Duration::from_secs(5 * 60));
        }
    }

    fn reserve<'a>(&'a self, source: &'a [u8]) -> Option<Busy<'a>> {
        let is_free = self.busy.lock().unwrap_or_else(PoisonError::into_inner).insert(source.to_vec());
        is_free.then_some(Busy(self, source))
    }
}

/// Whether people may say something in it.
pub fn is_sound(file: &File) -> bool {
    file.is_video() || is_sound_type(&file.mime)
}

fn is_sound_type(mime: &str) -> bool {
    mime.starts_with("audio/") || mime.starts_with("video/") || mime == "application/ogg"
}

impl Files {
    /// The model for what people speak where the home is. `None` if the hub should not listen.
    async fn hearing(&self) -> Result<Option<Hearing>> {
        let Some(folder) = &self.0.ears.folder else { return Ok(None) };
        let country = self.0.home.location().await?.and_then(|location| location.country);
        let kind = Kind::spoken_in(country.as_deref());
        let mut hearing = self.0.ears.hearing.lock().unwrap_or_else(PoisonError::into_inner);
        if hearing.as_ref().is_none_or(|hearing| hearing.name() != kind.name) {
            *hearing = Some(Hearing::new(folder, kind));
        }
        Ok(hearing.clone())
    }

    /// Writes down what is said in everything that nobody has listened to yet: recordings first, then videos, the newest
    /// of each first.
    pub(crate) async fn listen_to_sounds(&self) -> Result<()> {
        self.0.ears.rest();
        if self.0.ears.folder.is_none() {
            return Ok(());
        }
        loop {
            let job: Option<Job> = sqlx::query_as(jobs!(
                "where i.is_sound and (t.source is null or t.tries < $1 and t.version = 0)
                 order by i.kind = 'video', coalesce(t.tries, 0), b.added_at desc limit 1"
            ))
            .bind(TRIES)
            .fetch_optional(&self.0.pool)
            .await?;
            let Some(job) = job else { return Ok(()) };
            let start = Instant::now();
            let is_done = self.listen_to(&job).await?;
            // The computer has more to do than this, and stays cool. Whoever asked for this file may listen to it already.
            let pause = if is_done { start.elapsed().min(Duration::from_secs(5 * 60)) } else { PATIENCE };
            tokio::time::sleep(pause).await;
        }
    }

    /// Writes down what is said in a file. `false` if somebody else is doing that already.
    async fn listen_to(&self, job: &Job) -> Result<bool> {
        let Some(_busy) = self.0.ears.reserve(&job.source) else { return Ok(false) };
        self.read_text_of(job, &Default::default()).await?;
        Ok(true)
    }

    /// Listens to a file while somebody waits for it.
    pub(crate) async fn listen_now(&self, job: Job) -> Result<()> {
        if self.0.ears.folder.is_none() {
            return Err(FilesError::BadRequest("The hub can't listen to recordings".into()));
        }
        let still = || FilesError::BadRequest("The hub is still listening to it. Open it again in a few minutes".into());
        let files = self.clone();
        // It goes on when nobody waits any more.
        let listens = tokio::spawn(async move { files.listen_to(&job).await });
        match tokio::time::timeout(PATIENCE, listens).await.map_err(|_| still())??? {
            true => Ok(()),
            false => Err(still()),
        }
    }

    pub(crate) async fn listen_to_job(&self, job: &Job) -> Result<Reading> {
        let Some(hearing) = self.hearing().await? else { return Ok(Reading::default()) };
        let reader = BlobReader::new(self.clone(), blob_id(&job.source)?, self.key(job.audience).await?, job.len as u64);
        let (whole, name) = (Whole(reader, job.len as u64), job.name.clone());
        let sound = tokio::task::spawn_blocking(move || Sound::open(whole, &name)).await?;
        let Some(sound) = sound else { return Ok(Reading::default()) };
        Ok(written(&hearing.listen(sound, LONGEST).await?))
    }

    /// What is said in something short that is not stored among the files, such as a voice message. `None` if the hub does
    /// not listen, or if it is no sound.
    pub async fn words_in(&self, name: &str, mime: &str, content: Bytes) -> Result<Option<String>> {
        let Some(reading) = self.listen_to_loose(name, mime, content).await? else { return Ok(None) };
        let pages: Vec<_> = reading.pages.into_iter().map(|page| page.text).filter(|text| !text.is_empty()).collect();
        Ok(Some(pages.join("\n")))
    }

    /// The same as pages.
    pub(crate) async fn listen_to_loose(&self, name: &str, mime: &str, content: Bytes) -> Result<Option<Reading>> {
        if !is_sound_type(mime) {
            return Ok(None);
        }
        let Some(hearing) = self.hearing().await? else { return Ok(None) };
        let (len, name) = (content.len() as u64, name.to_owned());
        let sound = tokio::task::spawn_blocking(move || Sound::open(Whole(Cursor::new(content), len), &name)).await?;
        let Some(sound) = sound else { return Ok(None) };
        Ok(Some(written(&hearing.listen(sound, LONGEST_LOOSE).await?)))
    }
}

impl FilesError {
    /// The model cannot be downloaded at the moment. That says nothing about the file.
    pub(crate) fn is_without_model(&self) -> bool {
        use hub_vision::VisionError;
        matches!(self, Self::Hearing(HearingError::Missing(_)) | Self::Vision(VisionError::Missing(_)))
    }
}

/// What was said, in pages of five minutes. In something longer than a minute, every paragraph begins with its time.
fn written(heard: &Heard) -> Reading {
    let paragraphs = heard.paragraphs();
    let has_times = paragraphs.last().is_some_and(|(at, _)| *at >= 60.);
    let mut pages: Vec<Page> = Vec::new();
    for (at, text) in paragraphs {
        let page = (at / PAGE) as usize;
        while pages.len() <= page {
            let name = format!("From {}", time(pages.len() as f32 * PAGE));
            pages.push(Page { name: Some(name), text: String::new(), seen: false });
        }
        let page = &mut pages[page].text;
        if !page.is_empty() {
            page.push('\n');
        }
        if has_times {
            *page += &format!("{} ", time(at));
        }
        *page += &text;
    }
    if let [page] = &mut pages[..] {
        page.name = None;
    }
    Reading { pages, is_cut: heard.is_cut, unseen: false }
}

fn time(seconds: f32) -> String {
    let seconds = seconds as u32;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

#[cfg(test)]
mod tests {
    use hub_hearing::Word;

    use super::*;

    fn said(words: &[(&str, f32)]) -> Heard {
        let word = |(text, begins): &(&str, f32)| Word {
            text: (*text).into(),
            begins: *begins,
            ends: begins + 0.4,
            sure: 1.,
        };
        Heard { words: words.iter().map(word).collect(), is_cut: false }
    }

    #[test]
    fn long_recordings_have_pages_and_times() {
        let short = written(&said(&[("Hei", 0.), ("du.", 0.5), ("Ha", 5.), ("det.", 5.5)]));
        let [page] = &short.pages[..] else { panic!("{short:?}") };
        assert_eq!((page.name.as_deref(), page.text.as_str()), (None, "Hei du.\nHa det."));
        let long = written(&said(&[("Hei.", 3.), ("Midt", 65.), ("inni.", 65.5), ("Slutt.", 725.)]));
        let pages: Vec<_> = long.pages.iter().map(|page| (page.name.as_deref().unwrap(), page.text.as_str())).collect();
        assert_eq!(pages, [
            ("From 0:00", "0:03 Hei.\n1:05 Midt inni."),
            ("From 5:00", ""),
            ("From 10:00", "12:05 Slutt.")
        ]);
        assert!(written(&said(&[])).pages.is_empty());
    }
}

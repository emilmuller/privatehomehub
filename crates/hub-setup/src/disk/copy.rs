use std::{
    cell::Cell,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::Path,
};

use aws_lc_rs::digest::{Digest, SHA256, digest};
use lzma_rust2::XzReader;

use super::{Says, table::fit};

/// How much goes at once.
const PIECE: usize = 4 << 20;
/// A disk only takes whole sectors, from memory that begins where a page does.
const PAGE: usize = 4096;

/// Writes a packed image over a whole disk and reads it back. The beginning comes last: nothing starts from a disk without
/// it, and no system shows what is on it. So a disk is either right or as good as empty.
///
/// The partition table of the image becomes one for this disk.
///
/// It stops as soon as nobody hears any more how it goes.
pub fn copy(
    image: &Path,
    disk: &mut (impl Read + Write + Seek),
    size: u64,
    mut heard: impl FnMut(Says) -> io::Result<()>,
) -> io::Result<()> {
    let file = File::open(image)?;
    let packed = file.metadata()?.len().max(1) as f32;
    let read = Cell::new(0);
    let counted = Counted { from: BufReader::with_capacity(1 << 20, file), read: &read };
    let mut image = XzReader::new(counted, true);
    let (mut piece, mut first) = (Piece::new(), Piece::new());
    let mut pieces: Vec<(Range<u64>, Digest)> = Vec::new();
    let (mut at, mut end) = (0, None);
    disk.seek(SeekFrom::Start(0))?;
    loop {
        let filled = fill(&mut image, piece.bytes())?;
        if filled == 0 {
            break;
        }
        let whole = filled.next_multiple_of(PAGE);
        let bytes = &mut piece.bytes()[..whole];
        bytes[filled..].fill(0);
        let next = at + whole as u64;
        if next > size {
            return Err(io::Error::other("there isn't enough space on it"));
        }
        if at == 0 {
            end = fit(bytes, size);
        }
        pieces.push((at..next, digest(&SHA256, bytes)));
        if at == 0 {
            first.bytes()[..whole].copy_from_slice(bytes);
            bytes.fill(0);
        }
        disk.write_all(bytes)?;
        at = next;
        heard(Says::Writing(read.get() as f32 / packed))?;
    }
    if let Some(end) = end {
        let from = size - end.len() as u64;
        if from < at {
            return Err(io::Error::other("there isn't enough space on it"));
        }
        let bytes = &mut piece.bytes()[..end.len()];
        bytes.copy_from_slice(&end);
        pieces.push((from..size, digest(&SHA256, bytes)));
        disk.seek(SeekFrom::Start(from))?;
        disk.write_all(bytes)?;
    }
    disk.flush()?;
    let Some(((beginning, print), rest)) = pieces.split_first() else {
        return Err(io::Error::other("the file is empty"));
    };
    let mut check = |disk: &mut dyn ReadSeek, range: &Range<u64>, print: &Digest| -> io::Result<()> {
        disk.seek(SeekFrom::Start(range.start))?;
        let bytes = &mut piece.bytes()[..(range.end - range.start) as usize];
        disk.read_exact(bytes)?;
        if digest(&SHA256, bytes).as_ref() != print.as_ref() {
            return Err(io::Error::other("it stores something else than what was written to it. It may be broken"));
        }
        heard(Says::Checking((range.end as f32 / at as f32).min(1.)))
    };
    for (range, print) in rest {
        check(disk, range, print)?;
    }
    disk.seek(SeekFrom::Start(0))?;
    disk.write_all(&first.bytes()[..beginning.end as usize])?;
    disk.flush()?;
    check(disk, beginning, print)
}

trait ReadSeek: Read + Seek {}
impl<D: Read + Seek> ReadSeek for D {}

/// Memory for [`PIECE`] bytes that begins where a page does.
struct Piece {
    memory: Vec<u8>,
    from: usize,
}

impl Piece {
    fn new() -> Self {
        let memory = vec![0; PIECE + PAGE];
        let from = memory.as_ptr().align_offset(PAGE);
        Self { memory, from }
    }

    fn bytes(&mut self) -> &mut [u8] {
        &mut self.memory[self.from..][..PIECE]
    }
}

/// Reads until there is no space left or nothing more comes.
fn fill(from: &mut impl Read, bytes: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < bytes.len() {
        match from.read(&mut bytes[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

struct Counted<'a, R> {
    from: R,
    read: &'a Cell<u64>,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let read = self.from.read(bytes)?;
        self.read.set(self.read.get() + read as u64);
        Ok(read)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::{io::Cursor, path::PathBuf};

    use lzma_rust2::{XzOptions, XzWriter};

    use super::*;

    /// Packs something that is a bit longer than two pieces.
    pub fn packed(folder: &Path) -> (PathBuf, Vec<u8>) {
        let bytes: Vec<u8> = (0..2 * PIECE as u32 / 4 + 1000).flat_map(|number| number.to_be_bytes()).collect();
        let file = folder.join("image.img.xz");
        let mut to = XzWriter::new(File::create(&file).unwrap(), XzOptions::with_preset(1)).unwrap();
        to.write_all(&bytes).unwrap();
        to.finish().unwrap();
        (file, bytes)
    }

    /// A disk that forgets what comes to one place.
    struct Broken(Cursor<Vec<u8>>, u64);

    impl Read for Broken {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            self.0.read(bytes)
        }
    }

    impl Write for Broken {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let written = self.0.write(bytes)?;
            if let Some(byte) = self.0.get_mut().get_mut(self.1 as usize) {
                *byte = 0;
            }
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for Broken {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    #[test]
    fn a_disk_gets_all_of_it_or_nothing_that_starts() {
        let folder = tempfile::tempdir().unwrap();
        let (image, bytes) = packed(folder.path());
        let size = 3 * PIECE as u64;
        let old = || Cursor::new(vec![7; size as usize]);
        let mut disk = old();
        let mut heard = Vec::new();
        copy(&image, &mut disk, size, |says| {
            heard.push(says);
            Ok(())
        })
        .unwrap();
        let disk = disk.into_inner();
        assert!(disk[..bytes.len()] == bytes[..] && disk.len() as u64 == size);
        assert_eq!(heard.iter().filter(|says| matches!(says, Says::Writing(_))).count(), 3);
        assert_eq!(heard.iter().filter(|says| matches!(says, Says::Checking(_))).count(), 3);

        let has_beginning = |disk: &[u8]| disk[..PIECE].iter().any(|byte| *byte != 0);
        // The app was closed in the middle.
        let mut disk = old();
        assert!(copy(&image, &mut disk, size, |_| Err(io::ErrorKind::BrokenPipe.into())).is_err());
        assert!(!has_beginning(disk.get_ref()));
        let mut disk = Broken(old(), PIECE as u64 + 10_001);
        assert!(copy(&image, &mut disk, size, |_| Ok(())).unwrap_err().to_string().contains("broken"));
        assert!(!has_beginning(disk.0.get_ref()));
        assert!(copy(&image, &mut old(), size - PIECE as u64, |_| Ok(())).is_err());
        // A partition table is right for the disk, also at its end.
        let mut bytes = super::super::table::tests::beginning(2 * PIECE as u64);
        bytes.resize(2 * PIECE, 1);
        let mut to = XzWriter::new(File::create(&image).unwrap(), XzOptions::with_preset(1)).unwrap();
        to.write_all(&bytes).unwrap();
        to.finish().unwrap();
        let mut disk = old();
        copy(&image, &mut disk, size, |_| Ok(())).unwrap();
        let end = fit(&mut bytes[..PIECE], size).unwrap();
        let disk = disk.into_inner();
        assert!(disk.starts_with(&bytes) && disk.ends_with(&end) && disk[bytes.len()] == 7);
        assert!(copy(&image, &mut old(), 2 * PIECE as u64 + 512, |_| Ok(())).is_err());

        // Something else with the same ending.
        std::fs::write(&image, "no").unwrap();
        assert!(copy(&image, &mut old(), size, |_| Ok(())).is_err());
    }
}

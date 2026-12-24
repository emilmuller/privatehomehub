//! Things of other programs that somebody put into a document. New ones are files as they are, and older ones are
//! wrapped once more.

use std::io::{Cursor, Read};

use super::Archive;

/// The file in a part of a document, and its name.
pub fn open(archive: &mut Archive<'_>, at: &str) -> Option<(String, Vec<u8>)> {
    let name = at.rsplit('/').next().unwrap_or(at);
    let content = archive.bytes(at)?;
    if !content.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) || !name.ends_with(".bin") {
        return Some((name.into(), content));
    }
    let mut wrapped = cfb::CompoundFile::open(Cursor::new(&content)).ok()?;
    let mut part = |name: &str| {
        let mut content = Vec::new();
        wrapped.open_stream(name).ok()?.read_to_end(&mut content).ok()?;
        Some(content)
    };
    if let Some(file) = part("\u{1}Ole10Native").and_then(|native| native_file(&native)) {
        return Some(file);
    }
    if let Some(file) = part("Package") {
        return Some((named(name, &file)?, file));
    }
    // How Acrobat keeps a PDF.
    let file = part("CONTENTS")?;
    Some((named(name, &file)?, file))
}

/// The name for something that has none, by what it begins with.
fn named(name: &str, content: &[u8]) -> Option<String> {
    let stem = name.trim_end_matches(".bin");
    if content.starts_with(b"%PDF") {
        return Some(format!("{stem}.pdf"));
    }
    let names = Archive::open(content)?;
    let ending = [("word/", "docx"), ("xl/", "xlsx"), ("ppt/", "pptx")];
    let (_, ending) = ending.into_iter().find(|(start, _)| !names.names(start).is_empty())?;
    Some(format!("{stem}.{ending}"))
}

/// Any file at all, as Windows wraps it: lengths and names before it.
fn native_file(native: &[u8]) -> Option<(String, Vec<u8>)> {
    fn text<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
        let end = rest.iter().position(|&byte| byte == 0)?;
        let (text, after) = rest.split_at(end);
        *rest = &after[1..];
        Some(text)
    }
    fn number(rest: &mut &[u8]) -> Option<usize> {
        let (number, after) = rest.split_first_chunk::<4>()?;
        *rest = after;
        Some(u32::from_le_bytes(*number) as usize)
    }
    let mut rest = native.get(6..)?;
    let label = text(&mut rest)?;
    let _path = text(&mut rest)?;
    number(&mut rest)?;
    let path = number(&mut rest)?;
    rest = rest.get(path..)?;
    let len = number(&mut rest)?;
    let name: String = match str::from_utf8(label) {
        Ok(label) => label.into(),
        Err(_) => label.iter().map(|&byte| char::from(byte)).collect(),
    };
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
    Some((name, rest.get(..len)?.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_windows_wrapped() {
        let mut native = vec![0, 0, 0, 0, 2, 0];
        native.extend(b"plan.pdf\0C:\\Users\\kari\\plan.pdf\0\0\0\x03\0");
        native.extend(5_u32.to_le_bytes());
        native.extend(b"C:\\t\0");
        native.extend(4_u32.to_le_bytes());
        native.extend(b"%PDFand more");
        assert_eq!(native_file(&native), Some(("plan.pdf".into(), b"%PDF".to_vec())));
        assert_eq!(native_file(&native[..40]), None);
    }
}

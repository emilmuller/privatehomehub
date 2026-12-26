//! Data of SPSS (.sav and .zsav). Everything about the columns is at the beginning.

use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Read, SeekFrom},
};

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};

use super::{Column, Count, Glance, Source, Table, table::FIRST};

/// More than any survey has.
const MOST_COLUMNS: usize = 100_000;
/// A text can be longer than that, but then it is no description.
const LONGEST: usize = 64 << 20;

/// A column as the file has it: eight bytes of each row, so a long text takes several.
struct Variable {
    name: String,
    /// Bytes of a text, or 0 for a number. The rest of a text has -1.
    width: i32,
    /// How numbers are shown.
    format: u8,
    about: Vec<u8>,
}

/// A value as it is in the file, and what it stands for.
type Meaning = ([u8; 8], Vec<u8>);

struct File<R> {
    reader: R,
    is_big: bool,
}

pub fn open(source: &mut dyn Source) -> Option<Glance> {
    source.seek(SeekFrom::Start(0)).ok()?;
    let mut file = File { reader: BufReader::with_capacity(64 << 10, source), is_big: false };
    file.read().ok()?
}

impl<R: BufRead> File<R> {
    fn read(&mut self) -> io::Result<Option<Glance>> {
        self.bytes(64)?;
        let layout: [u8; 4] = self.array()?;
        self.is_big = matches!(i32::from_be_bytes(layout), 2 | 3);
        self.number()?;
        let compression = self.number()?;
        self.number()?;
        let count = self.number()?;
        let bias = self.real()?;
        let day = self.bytes(9)?;
        self.bytes(8)?;
        let title = self.bytes(64)?;
        self.bytes(3)?;

        let mut variables: Vec<Variable> = Vec::new();
        // For which columns a list says what the numbers stand for.
        let (mut lists, mut list): (HashMap<usize, Vec<Meaning>>, _) = (HashMap::new(), Vec::new());
        let mut names: HashMap<String, String> = HashMap::new();
        let mut letters: &Encoding = WINDOWS_1252;
        let mut long_names = Vec::new();
        loop {
            match self.number()? {
                2 => {
                    let width = self.number()?;
                    let has_label = self.number()? != 0;
                    let missing = self.number()?.unsigned_abs() as usize;
                    let format = (self.number()? >> 16) as u8;
                    self.number()?;
                    let name = String::from_utf8_lossy(&self.bytes(8)?).trim().to_owned();
                    let about = if has_label {
                        let len = self.number()? as usize;
                        let mut about = self.bytes(len.next_multiple_of(4))?;
                        about.truncate(len);
                        about
                    } else {
                        Vec::new()
                    };
                    self.bytes(missing.min(3) * 8)?;
                    if variables.len() >= MOST_COLUMNS {
                        return Ok(None);
                    }
                    variables.push(Variable { name, width, format, about });
                }
                3 => {
                    list.clear();
                    for _ in 0..self.number()? {
                        let value = self.array()?;
                        let [len] = self.array()?;
                        // The length and the text together fill up eight bytes, or more of them.
                        let mut text = self.bytes((usize::from(len) + 1).next_multiple_of(8) - 1)?;
                        text.truncate(len.into());
                        list.push((value, text));
                    }
                }
                4 => {
                    for _ in 0..self.number()? {
                        lists.insert((self.number()? as usize).wrapping_sub(1), list.clone());
                    }
                }
                6 => {
                    let lines = self.number()? as usize;
                    self.bytes(lines.saturating_mul(80))?;
                }
                7 => {
                    let (kind, size) = (self.number()?, self.number()? as usize);
                    let count = self.number()? as usize;
                    let content = self.bytes(size.saturating_mul(count))?;
                    match kind {
                        3 if content.len() >= 32 => {
                            let code: [u8; 4] = content[28..32].try_into().expect("they are four");
                            if self.int(code) == 65_001 {
                                letters = UTF_8;
                            }
                        }
                        13 => long_names = content,
                        20 => letters = Encoding::for_label(content.trim_ascii()).unwrap_or(letters),
                        _ => {}
                    }
                }
                999 => {
                    self.number()?;
                    break;
                }
                _ => return Ok(None),
            }
        }
        let read = |bytes: &[u8]| letters.decode_without_bom_handling(bytes).0.trim().to_owned();
        for pair in read(&long_names).split('\t') {
            if let Some((short, long)) = pair.split_once('=') {
                names.insert(short.to_uppercase(), long.to_owned());
            }
        }
        let mut columns = Vec::new();
        for (at, variable) in variables.iter().enumerate().filter(|(_, variable)| variable.width >= 0) {
            let kind = match variable.format {
                _ if variable.width > 0 => "text",
                20..=24 | 28..=30 | 38 | 39 | 41 => "date",
                _ => "number",
            };
            let list = lists.get(&at).map(|list| {
                meaning(list.iter().map(|(value, text)| {
                    let value = if variable.width > 0 { read(value) } else { self.double(*value).to_string() };
                    (value, read(text))
                }))
            });
            let holds = list.filter(|list| !list.is_empty()).map_or(kind.into(), |list| format!("{kind}, {list}"));
            let name = names.get(&variable.name.to_uppercase()).unwrap_or(&variable.name).clone();
            columns.push(Column { name, holds, about: read(&variable.about) });
        }
        let first = self.rows(&variables, compression, bias, &read).unwrap_or_default();
        let count = u64::try_from(count).map_or(Count::Unknown, Count::Exactly);
        let table = Table { count, columns, first, ..Table::default() };
        let mut facts = vec![("Created", read(&day))];
        let title = read(&title);
        if !title.is_empty() {
            facts.insert(0, ("Title", title));
        }
        Ok(Some(Glance { kind: "SPSS data".into(), facts, tables: vec![table], ..Glance::default() }))
    }

    /// The first rows. What was read until something is wrong is lost, as columns would be mixed up.
    fn rows(
        &mut self,
        variables: &[Variable],
        compression: i32,
        bias: f64,
        read: &impl Fn(&[u8]) -> String,
    ) -> io::Result<Vec<Vec<String>>> {
        let mut unpacked;
        let source: &mut dyn BufRead = match compression {
            2 => {
                // Three numbers of eight bytes, then what zlib made of it.
                io::copy(&mut (&mut self.reader).take(24), &mut io::sink())?;
                unpacked = BufReader::new(flate2::bufread::ZlibDecoder::new(&mut self.reader));
                &mut unpacked
            }
            _ => &mut self.reader,
        };
        let is_big = self.is_big;
        let mut values = Values { source, bias, is_big, is_packed: compression > 0, codes: Vec::new() };
        let mut rows = Vec::new();
        'rows: while rows.len() < FIRST {
            let mut row: Vec<String> = Vec::new();
            let mut text: Option<Vec<u8>> = None;
            for variable in variables {
                let Some(value) = values.next()? else { break 'rows };
                if variable.width < 0 {
                    text.get_or_insert_default().extend(value);
                    continue;
                }
                row.extend(text.take().map(|text| read(&text)));
                if variable.width > 0 {
                    text = Some(value.to_vec());
                    continue;
                }
                let number = if is_big { f64::from_be_bytes(value) } else { f64::from_le_bytes(value) };
                // Seconds since the calendar of today began, on October 14, 1582.
                let is_day = matches!(variable.format, 20 | 22..=24 | 28..=30 | 38 | 39 | 41);
                row.push(match number {
                    number if number == -f64::MAX => String::new(),
                    number if is_day => super::date_after(1582, (number / 86_400.) as i64 + 286).unwrap_or_default(),
                    number => number.to_string(),
                });
            }
            row.extend(text.take().map(|text| read(&text)));
            rows.push(row);
        }
        Ok(rows)
    }

    fn bytes(&mut self, len: usize) -> io::Result<Vec<u8>> {
        if len > LONGEST {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        (&mut self.reader).take(len as u64).read_to_end(&mut bytes)?;
        if bytes.len() == len { Ok(bytes) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
    }

    fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.reader.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn number(&mut self) -> io::Result<i32> {
        let bytes = self.array()?;
        Ok(self.int(bytes))
    }

    fn real(&mut self) -> io::Result<f64> {
        let bytes = self.array()?;
        Ok(self.double(bytes))
    }

    fn int(&self, bytes: [u8; 4]) -> i32 {
        if self.is_big { i32::from_be_bytes(bytes) } else { i32::from_le_bytes(bytes) }
    }

    fn double(&self, bytes: [u8; 8]) -> f64 {
        if self.is_big { f64::from_be_bytes(bytes) } else { f64::from_le_bytes(bytes) }
    }
}

/// The cells one after the other, eight bytes each. Small numbers usually take one.
struct Values<'a> {
    source: &'a mut dyn BufRead,
    bias: f64,
    is_big: bool,
    is_packed: bool,
    /// What the next cells are, the last first.
    codes: Vec<u8>,
}

impl Values<'_> {
    fn next(&mut self) -> io::Result<Option<[u8; 8]>> {
        loop {
            if !self.is_packed {
                return self.eight().map(Some);
            }
            let Some(code) = self.codes.pop() else {
                self.codes = self.eight()?.to_vec();
                self.codes.reverse();
                continue;
            };
            let number = |number: f64| if self.is_big { number.to_be_bytes() } else { number.to_le_bytes() };
            return Ok(Some(match code {
                0 => continue,
                252 => return Ok(None),
                253 => self.eight()?,
                254 => [b' '; 8],
                255 => number(-f64::MAX),
                code => number(f64::from(code) - self.bias),
            }));
        }
    }

    fn eight(&mut self) -> io::Result<[u8; 8]> {
        let mut bytes = [0; 8];
        self.source.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

/// What a few of the numbers in a column stand for.
pub fn meaning(entries: impl Iterator<Item = (String, String)>) -> String {
    const MOST: usize = 8;
    let mut entries: Vec<String> = entries.map(|(value, text)| format!("{value} = {}", text.trim())).collect();
    let more = entries.len().saturating_sub(MOST);
    if more > 0 {
        entries.truncate(MOST);
        entries.push(format!("and {more} more"));
    }
    entries.join(", ")
}

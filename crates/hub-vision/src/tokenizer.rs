use std::{cmp::Reverse, collections::BinaryHeap, collections::HashMap};

use crate::{Result, VisionError};

const PAD: usize = 0;
const END: usize = 1;

/// Divides text into the pieces a model knows, exactly like SentencePiece does with a BPE vocabulary.
pub struct Tokenizer {
    /// Position in the vocabulary and how early two pieces are joined into this one.
    pieces: HashMap<String, (usize, f32)>,
    /// Pieces that are always kept whole, longest first.
    fixed: Vec<(String, usize)>,
    /// What is left for characters that are not in the vocabulary.
    bytes: Vec<usize>,
}

const UNEXPECTED: VisionError = VisionError::Damaged("the vocabulary");

impl Tokenizer {
    /// Reads a SentencePiece model, a protobuf message whose first field holds the pieces.
    pub fn new(model: &[u8]) -> Result<Self> {
        let (mut pieces, mut fixed, mut bytes) = (HashMap::new(), Vec::<(String, usize)>::new(), vec![0; 256]);
        let mut id = 0;
        for (field, value) in Fields(model) {
            let (1, Value::Bytes(message)) = (field, value?) else { continue };
            let (mut piece, mut score, mut kind) = ("", 0.0, 1);
            for (field, value) in Fields(message) {
                match (field, value?) {
                    (1, Value::Bytes(text)) => piece = std::str::from_utf8(text).map_err(|_| UNEXPECTED)?,
                    (2, Value::Fixed(bits)) => score = f32::from_bits(bits),
                    (3, Value::Number(number)) => kind = number,
                    _ => {}
                }
            }
            match kind {
                1 => drop(pieces.insert(piece.into(), (id, score))),
                4 => fixed.push((piece.into(), id)),
                6 => {
                    let byte = piece.strip_prefix("<0x").and_then(|hex| hex.strip_suffix('>')).ok_or(UNEXPECTED)?;
                    bytes[usize::from(u8::from_str_radix(byte, 16).map_err(|_| UNEXPECTED)?)] = id;
                }
                _ => {}
            }
            id += 1;
        }
        fixed.sort_by_key(|(piece, _)| Reverse(piece.len()));
        Ok(Self { pieces, fixed, bytes })
    }

    /// Always `len` tokens. The last one is the end, unless the text is short and padded.
    pub fn tokens(&self, text: &str, len: usize) -> Vec<usize> {
        let mut tokens = self.split(text);
        tokens.truncate(len - 1);
        tokens.push(END);
        tokens.resize(len, PAD);
        tokens
    }

    fn split(&self, text: &str) -> Vec<usize> {
        let text = text.replace(' ', "▁");
        // Each symbol is a piece of the text, and joining two empties the right one.
        let mut symbols: Vec<Symbol> = Vec::new();
        let mut at = 0;
        while let Some(character) = text[at..].chars().next() {
            let fixed = self.fixed.iter().find(|(piece, _)| text[at..].starts_with(piece.as_str()));
            let len = fixed.map_or(character.len_utf8(), |(piece, _)| piece.len());
            let next = symbols.len() + 1;
            symbols.push(Symbol {
                start: at,
                len,
                fixed: fixed.map(|(_, id)| *id),
                previous: next.wrapping_sub(2),
                next,
            });
            at += len;
        }

        let mut joins = BinaryHeap::new();
        let propose = |symbols: &[Symbol], left: usize, joins: &mut BinaryHeap<Join>| {
            let Some(first) = symbols.get(left) else { return };
            let Some(second) = symbols.get(first.next) else { return };
            if first.fixed.is_some() || second.fixed.is_some() {
                return;
            }
            let len = first.len + second.len;
            if let Some((_, score)) = self.pieces.get(&text[first.start..first.start + len]) {
                joins.push(Join { score: *score, left: Reverse(left), right: first.next, len });
            }
        };
        for left in 0..symbols.len() {
            propose(&symbols, left, &mut joins);
        }
        while let Some(Join { left: Reverse(left), right, len, .. }) = joins.pop() {
            // One of the two may have been joined with something else since.
            if symbols[left].len == 0 || symbols[right].len == 0 || symbols[left].len + symbols[right].len != len {
                continue;
            }
            let next = symbols[right].next;
            symbols[right].len = 0;
            (symbols[left].len, symbols[left].next) = (len, next);
            if let Some(after) = symbols.get_mut(next) {
                after.previous = left;
            }
            propose(&symbols, symbols[left].previous, &mut joins);
            propose(&symbols, left, &mut joins);
        }

        let mut tokens = Vec::new();
        for symbol in symbols.iter().filter(|symbol| symbol.len > 0) {
            let piece = &text[symbol.start..symbol.start + symbol.len];
            match symbol.fixed.or_else(|| self.pieces.get(piece).map(|(id, _)| *id)) {
                Some(id) => tokens.push(id),
                None => tokens.extend(piece.bytes().map(|byte| self.bytes[usize::from(byte)])),
            }
        }
        tokens
    }
}

struct Symbol {
    start: usize,
    len: usize,
    fixed: Option<usize>,
    /// Beyond the end if there is none.
    previous: usize,
    next: usize,
}

/// The highest score comes first, and further left if there are several.
struct Join {
    score: f32,
    left: Reverse<usize>,
    right: usize,
    len: usize,
}

impl Ord for Join {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.score.total_cmp(&other.score).then(self.left.cmp(&other.left))
    }
}
impl PartialOrd for Join {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Join {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Join {}

enum Value<'a> {
    Number(u64),
    Fixed(u32),
    Bytes(&'a [u8]),
}

/// The fields of a protobuf message, as far as SentencePiece uses them.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn number(&mut self) -> Option<u64> {
        let mut number = 0;
        for shift in (0..64).step_by(7) {
            let (byte, rest) = self.0.split_first()?;
            self.0 = rest;
            number |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(number);
            }
        }
        None
    }

    fn field(&mut self) -> Option<(u64, Value<'a>)> {
        let tag = self.number()?;
        let value = match tag & 7 {
            0 => Value::Number(self.number()?),
            2 => {
                let len = self.number()?.try_into().ok()?;
                let (bytes, rest) = self.0.split_at_checked(len)?;
                self.0 = rest;
                Value::Bytes(bytes)
            }
            5 => {
                let (bytes, rest) = self.0.split_first_chunk()?;
                self.0 = rest;
                Value::Fixed(u32::from_le_bytes(*bytes))
            }
            _ => return None,
        };
        Some((tag >> 3, value))
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = (u64, Result<Value<'a>>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.0.is_empty() {
            return None;
        }
        match self.field() {
            Some((field, value)) => Some((field, Ok(value))),
            None => {
                self.0 = &[];
                Some((0, Err(UNEXPECTED)))
            }
        }
    }
}

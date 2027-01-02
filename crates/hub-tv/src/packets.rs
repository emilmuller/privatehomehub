//! Messages made of numbered fields, in the format that Google calls protobuf. Only what TVs need of it: numbers, and bytes
//! that are text or a message of their own.

/// More than any message of a TV. Without that, somebody could fill the memory.
pub(crate) const LONGEST: usize = 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Packet(Vec<u8>);

impl Packet {
    pub fn number(mut self, field: u32, value: u64) -> Self {
        put(&mut self.0, u64::from(field) << 3);
        put(&mut self.0, value);
        self
    }

    pub fn bytes(mut self, field: u32, value: impl AsRef<[u8]>) -> Self {
        let value = value.as_ref();
        put(&mut self.0, u64::from(field) << 3 | 2);
        put(&mut self.0, value.len() as u64);
        self.0.extend(value);
        self
    }

    pub fn packet(self, field: u32, value: &Self) -> Self {
        self.bytes(field, &value.0)
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    /// With its length before it, for those who send one right after the other.
    pub fn with_length(self) -> Vec<u8> {
        let mut all = Vec::with_capacity(self.0.len() + 2);
        put(&mut all, self.0.len() as u64);
        all.extend(self.0);
        all
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// What is in a message. Each field is there as often as somebody wrote it, and the last one counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Fields<'a>(Vec<(u64, Value<'a>)>);

impl<'a> Fields<'a> {
    /// None if it isn't one.
    pub fn read(mut bytes: &'a [u8]) -> Option<Self> {
        let mut all = Vec::new();
        while !bytes.is_empty() {
            let tag = take(&mut bytes)?;
            let value = match tag & 7 {
                0 => Value::Number(take(&mut bytes)?),
                1 => Value::Bytes(bytes.split_off(..8)?),
                2 => {
                    let length = usize::try_from(take(&mut bytes)?).ok()?;
                    Value::Bytes(bytes.split_off(..length)?)
                }
                5 => Value::Bytes(bytes.split_off(..4)?),
                _ => return None,
            };
            all.push((tag >> 3, value));
        }
        Some(Self(all))
    }

    fn last(&self, field: u32) -> Option<Value<'a>> {
        self.0.iter().rfind(|(number, _)| *number == u64::from(field)).map(|(_, value)| *value)
    }

    pub fn has(&self, field: u32) -> bool {
        self.last(field).is_some()
    }

    /// Whoever writes one leaves out a zero.
    pub fn number(&self, field: u32) -> u64 {
        match self.last(field) {
            Some(Value::Number(number)) => number,
            _ => 0,
        }
    }

    pub fn bytes(&self, field: u32) -> Option<&'a [u8]> {
        match self.last(field)? {
            Value::Bytes(bytes) => Some(bytes),
            Value::Number(_) => None,
        }
    }

    pub fn text(&self, field: u32) -> String {
        self.bytes(field).map(|bytes| String::from_utf8_lossy(bytes).into_owned()).unwrap_or_default()
    }

    /// A message in this one.
    pub fn inside(&self, field: u32) -> Option<Fields<'a>> {
        Self::read(self.bytes(field)?)
    }
}

/// Seven bits in each byte, and the eighth says whether there are more.
fn put(all: &mut Vec<u8>, mut number: u64) {
    while number > 0x7F {
        all.push(number as u8 | 0x80);
        number >>= 7;
    }
    all.push(number as u8);
}

fn take(bytes: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for place in 0..10 {
        let byte = *bytes.split_off_first()?;
        number |= u64::from(byte & 0x7F) << (7 * place);
        if byte & 0x80 == 0 {
            return Some(number);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_the_same_on_the_other_side() {
        let inner = Packet::default().number(1, 300).bytes(2, "ø".repeat(200));
        let bytes = Packet::default().number(3, 0).packet(40, &inner).into_bytes();
        let fields = Fields::read(&bytes).unwrap();
        assert!(fields.has(3) && !fields.has(4));
        let inner = fields.inside(40).unwrap();
        assert_eq!((inner.number(1), inner.text(2)), (300, "ø".repeat(200)));
        assert_eq!((inner.number(7), inner.text(7)), (0, String::new()));
        // Others, which nobody here needs, don't get in the way.
        assert_eq!(Fields::read(&[0x0D, 1, 2, 3, 4, 0x10, 5]).unwrap().number(2), 5);
    }

    #[test]
    fn half_a_message_is_none() {
        assert!(Fields::read(&[0x12, 200, 1]).is_none(), "it's longer than what came");
        assert!(Fields::read(&[0x80; 11]).is_none(), "no number is that long");
        assert!(Fields::read(&[0x0B]).is_none(), "nobody sends this kind");
    }

    #[test]
    fn the_length_comes_first() {
        assert_eq!(Packet::default().bytes(1, "abc").with_length(), [5, 0x0A, 3, b'a', b'b', b'c']);
    }
}

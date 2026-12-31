//! What a device says or is told. Matter has a format of its own for that (TLV), in which everything has a type.

use rs_matter::{
    error::{Error, ErrorCode},
    tlv::{TLVElement, TLVTag, TLVValue, TLVWrite},
};
use serde::{Deserialize, Serialize};

/// Any value of Matter.
///
/// Devices are strict: a number that can be negative has to be an [`Int`](Self::Int), even if it isn't, and all others
/// a [`Uint`](Self::Uint).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Single(f32),
    Double(f64),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    /// Its fields by their numbers.
    Struct(Vec<(u8, Value)>),
}

/// Nothing real is nested deeper. A device that sends more is broken or means harm.
const DEEPEST: usize = 16;

impl Value {
    /// A command without anything to say.
    pub const NOTHING: Self = Self::Struct(Vec::new());

    /// The field of a struct with this number.
    pub fn field(&self, number: u8) -> Option<&Self> {
        match self {
            Self::Struct(fields) => fields.iter().find(|(field, _)| *field == number).map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        if let Self::Bool(value) = self { Some(*value) } else { None }
    }

    /// Any whole number.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Uint(value) => i64::try_from(*value).ok(),
            _ => None,
        }
    }

    /// Any number.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Int(value) => Some(*value as f64),
            Self::Uint(value) => Some(*value as f64),
            Self::Single(value) => Some(f64::from(*value)),
            Self::Double(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        if let Self::Text(value) = self { Some(value) } else { None }
    }

    pub fn as_list(&self) -> Option<&[Self]> {
        if let Self::List(value) = self { Some(value) } else { None }
    }

    pub(crate) fn read(element: &TLVElement<'_>) -> Result<Self, Error> {
        Self::read_within(element, DEEPEST)
    }

    fn read_within(element: &TLVElement<'_>, depth: usize) -> Result<Self, Error> {
        if depth == 0 {
            return Err(ErrorCode::InvalidData.into());
        }
        let bytes = |bytes: &[u8]| Self::Bytes(bytes.to_vec());
        Ok(match element.value()? {
            TLVValue::Null => Self::Null,
            TLVValue::False => Self::Bool(false),
            TLVValue::True => Self::Bool(true),
            TLVValue::S8(value) => Self::Int(value.into()),
            TLVValue::S16(value) => Self::Int(value.into()),
            TLVValue::S32(value) => Self::Int(value.into()),
            TLVValue::S64(value) => Self::Int(value),
            TLVValue::U8(value) => Self::Uint(value.into()),
            TLVValue::U16(value) => Self::Uint(value.into()),
            TLVValue::U32(value) => Self::Uint(value.into()),
            TLVValue::U64(value) => Self::Uint(value),
            TLVValue::F32(value) => Self::Single(value),
            TLVValue::F64(value) => Self::Double(value),
            TLVValue::Utf8l(text) | TLVValue::Utf16l(text) | TLVValue::Utf32l(text) | TLVValue::Utf64l(text) => {
                Self::Text(text.to_owned())
            }
            TLVValue::Str8l(value) | TLVValue::Str16l(value) | TLVValue::Str32l(value) | TLVValue::Str64l(value) => {
                bytes(value)
            }
            TLVValue::Array | TLVValue::List => {
                let items = element.container()?.iter();
                Self::List(items.map(|item| Self::read_within(&item?, depth - 1)).collect::<Result<_, _>>()?)
            }
            TLVValue::Struct => {
                let mut fields = Vec::new();
                for field in element.container()?.iter() {
                    let field = field?;
                    // Makers may add fields of their own, which nobody else understands.
                    if let Some(number) = field.try_ctx()? {
                        fields.push((number, Self::read_within(&field, depth - 1)?));
                    }
                }
                Self::Struct(fields)
            }
            TLVValue::EndCnt => return Err(ErrorCode::InvalidData.into()),
        })
    }

    pub(crate) fn write(&self, tag: &TLVTag, to: &mut impl TLVWrite) -> Result<(), Error> {
        match self {
            Self::Null => to.null(tag)?,
            Self::Bool(value) => to.bool(tag, *value)?,
            Self::Int(value) => to.i64(tag, *value)?,
            Self::Uint(value) => to.u64(tag, *value)?,
            Self::Single(value) => to.f32(tag, *value)?,
            Self::Double(value) => to.f64(tag, *value)?,
            Self::Text(value) => to.utf8(tag, value)?,
            Self::Bytes(value) => to.str(tag, value)?,
            Self::List(items) => {
                to.start_array(tag)?;
                for item in items {
                    item.write(&TLVTag::Anonymous, to)?;
                }
                to.end_container()?;
            }
            Self::Struct(fields) => {
                to.start_struct(tag)?;
                for (number, value) in fields {
                    value.write(&TLVTag::Context(*number), to)?;
                }
                to.end_container()?;
            }
        }
        Ok(())
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Text(value.into())
    }
}

//! Matter has a format of its own for values (TLV), in which everything has a type.

use hub_matter_standard::Value;
use rs_matter::{
    error::{Error, ErrorCode},
    tlv::{TLVElement, TLVTag, TLVValue, TLVWrite},
};

/// Nothing real is nested deeper. A device that sends more is broken or means harm.
const DEEPEST: usize = 16;

pub fn read(element: &TLVElement<'_>) -> Result<Value, Error> {
    read_within(element, DEEPEST)
}

fn read_within(element: &TLVElement<'_>, depth: usize) -> Result<Value, Error> {
    if depth == 0 {
        return Err(ErrorCode::InvalidData.into());
    }
    let bytes = |bytes: &[u8]| Value::Bytes(bytes.to_vec());
    Ok(match element.value()? {
        TLVValue::Null => Value::Null,
        TLVValue::False => Value::Bool(false),
        TLVValue::True => Value::Bool(true),
        TLVValue::S8(value) => Value::Int(value.into()),
        TLVValue::S16(value) => Value::Int(value.into()),
        TLVValue::S32(value) => Value::Int(value.into()),
        TLVValue::S64(value) => Value::Int(value),
        TLVValue::U8(value) => Value::Uint(value.into()),
        TLVValue::U16(value) => Value::Uint(value.into()),
        TLVValue::U32(value) => Value::Uint(value.into()),
        TLVValue::U64(value) => Value::Uint(value),
        TLVValue::F32(value) => Value::Single(value),
        TLVValue::F64(value) => Value::Double(value),
        TLVValue::Utf8l(text) | TLVValue::Utf16l(text) | TLVValue::Utf32l(text) | TLVValue::Utf64l(text) => {
            Value::Text(text.to_owned())
        }
        TLVValue::Str8l(value) | TLVValue::Str16l(value) | TLVValue::Str32l(value) | TLVValue::Str64l(value) => {
            bytes(value)
        }
        TLVValue::Array | TLVValue::List => {
            let items = element.container()?.iter();
            Value::List(items.map(|item| read_within(&item?, depth - 1)).collect::<Result<_, _>>()?)
        }
        TLVValue::Struct => {
            let mut fields = Vec::new();
            for field in element.container()?.iter() {
                let field = field?;
                // Makers may add fields of their own, which nobody else understands.
                if let Some(number) = field.try_ctx()? {
                    fields.push((number, read_within(&field, depth - 1)?));
                }
            }
            Value::Struct(fields)
        }
        TLVValue::EndCnt => return Err(ErrorCode::InvalidData.into()),
    })
}

pub fn write(value: &Value, tag: &TLVTag, to: &mut impl TLVWrite) -> Result<(), Error> {
    match value {
        Value::Null => to.null(tag)?,
        Value::Bool(value) => to.bool(tag, *value)?,
        Value::Int(value) => to.i64(tag, *value)?,
        Value::Uint(value) => to.u64(tag, *value)?,
        Value::Single(value) => to.f32(tag, *value)?,
        Value::Double(value) => to.f64(tag, *value)?,
        Value::Text(value) => to.utf8(tag, value)?,
        Value::Bytes(value) => to.str(tag, value)?,
        Value::List(items) => {
            to.start_array(tag)?;
            for item in items {
                write(item, &TLVTag::Anonymous, to)?;
            }
            to.end_container()?;
        }
        Value::Struct(fields) => {
            to.start_struct(tag)?;
            for (number, value) in fields {
                write(value, &TLVTag::Context(*number), to)?;
            }
            to.end_container()?;
        }
    }
    Ok(())
}

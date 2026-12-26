//! Parquet, in which programs keep large tables. What is in the columns is described at the end of the file.

use std::{
    io::{self, Cursor, Read},
    sync::Arc,
};

use bytes::Bytes;
use parquet::{
    basic::{ConvertedType, LogicalType, Type as Physical},
    errors::{ParquetError, Result},
    file::{
        metadata::ParquetMetaDataReader,
        reader::{ChunkReader, FileReader, Length},
        serialized_reader::SerializedFileReader,
    },
    schema::types::Type,
};

use super::{Column, Count, Glance, Source, Table, piece, table::FIRST};

/// The description of a table with thousands of columns takes a few megabytes.
const MOST_DESCRIPTION: u64 = 32 << 20;
/// Columns of which the first cells are shown, and how much is read for each.
const SHOWN: usize = 30;
const PAGE: u64 = 1 << 20;

pub fn open(source: &mut dyn Source) -> Option<Glance> {
    let len = source.seek(io::SeekFrom::End(0)).ok()?;
    let end = piece(source, len.checked_sub(8)?, 8).ok()?;
    let size = u64::from(u32::from_le_bytes(end[..4].try_into().ok()?));
    if size > MOST_DESCRIPTION || end[4..] != *b"PAR1" {
        return None;
    }
    let description = piece(source, len.checked_sub(size + 8)?, size).ok()?;
    let about = ParquetMetaDataReader::decode_metadata(&description).ok()?;
    let file = about.file_metadata();
    let root = file.schema();
    let columns = root.get_fields().iter();
    let columns =
        columns.map(|field| Column { name: field.name().into(), holds: holds(field).into(), ..Column::default() });

    // The beginning of each column has its first cells.
    let mut pieces = vec![(len - 8 - size, Bytes::from([description, end].concat()))];
    if let Some(group) = about.row_groups().first() {
        for column in group.columns().iter().take(SHOWN * 4) {
            let (from, size) = column.byte_range();
            pieces.push((from, piece(source, from, size.min(PAGE)).ok()?.into()));
        }
    }
    let first = first(Pieces { len, pieces: pieces.into() }, root).unwrap_or_default();
    let table = Table {
        count: Count::Exactly(file.num_rows().max(0) as u64),
        columns: columns.collect(),
        first,
        ..Table::default()
    };
    let facts = file.created_by().map(|by| ("Made with", by.to_owned())).into_iter().collect();
    Some(Glance { kind: "Parquet table".into(), facts, tables: vec![table], ..Glance::default() })
}

fn first(pieces: Pieces, root: &Type) -> Result<Vec<Vec<String>>> {
    let shown = root.get_fields().iter().take(SHOWN).cloned().collect();
    let shown = Type::group_type_builder(root.name()).with_fields(shown).build()?;
    let file = SerializedFileReader::new(pieces)?;
    let mut rows = Vec::new();
    for row in file.get_row_iter(Some(shown))?.take(FIRST) {
        // What lies outside of the pieces is not worth reading.
        let Ok(row) = row else { break };
        let cell = |(_, field): (&String, &parquet::record::Field)| match field {
            parquet::record::Field::Null => String::new(),
            field => field.to_string().trim_matches('"').to_owned(),
        };
        rows.push(row.get_column_iter().map(cell).collect());
    }
    Ok(rows)
}

fn holds(field: &Type) -> &'static str {
    if field.is_group() {
        return "several values";
    }
    let about = field.get_basic_info();
    match (about.logical_type_ref(), about.converted_type(), field.get_physical_type()) {
        (Some(LogicalType::Date | LogicalType::Timestamp { .. }), ..)
        | (_, ConvertedType::DATE | ConvertedType::TIMESTAMP_MILLIS | ConvertedType::TIMESTAMP_MICROS, _)
        | (_, _, Physical::INT96) => "date",
        (Some(LogicalType::Time { .. }), ..) => "time",
        (Some(LogicalType::Decimal { .. }), ..) | (_, ConvertedType::DECIMAL, _) => "number",
        (Some(LogicalType::String | LogicalType::Enum | LogicalType::Json), ..)
        | (_, ConvertedType::UTF8 | ConvertedType::ENUM | ConvertedType::JSON, _) => "text",
        (_, _, Physical::BOOLEAN) => "yes or no",
        (_, _, Physical::BYTE_ARRAY | Physical::FIXED_LEN_BYTE_ARRAY) => "data",
        _ => "number",
    }
}

/// The parts of a file that were read.
struct Pieces {
    len: u64,
    pieces: Arc<[(u64, Bytes)]>,
}

impl Pieces {
    fn from(&self, start: u64) -> Result<Bytes> {
        let found = self.pieces.iter().find(|(from, bytes)| (*from..from + bytes.len() as u64).contains(&start));
        let (from, bytes) = found.ok_or_else(|| ParquetError::EOF("This part was not read".into()))?;
        Ok(bytes.slice((start - from) as usize..))
    }
}

impl Length for Pieces {
    fn len(&self) -> u64 {
        self.len
    }
}

impl ChunkReader for Pieces {
    type T = io::Take<Cursor<Bytes>>;

    fn get_read(&self, start: u64) -> Result<Self::T> {
        Ok(Cursor::new(self.from(start)?).take(u64::MAX))
    }

    fn get_bytes(&self, start: u64, length: usize) -> Result<Bytes> {
        let bytes = self.from(start)?;
        if bytes.len() < length {
            return Err(ParquetError::EOF("This part was not read".into()));
        }
        Ok(bytes.slice(..length))
    }
}

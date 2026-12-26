//! Takes the parts that find people out of a model of Longpipe, and leaves out those for faces and motion:
//!
//!     cargo run -p hub-looks --example prepare -- \
//!         model_small.f16.bin crates/hub-extras/files/background-effects-small/small.bin
//!
//! And the same for `background-effects/medium.bin`. The models are at `https://cdn.longpipe.dev/models/v/0.0.5/`.

use anyhow::{Context, Result};
use serde_json::{Value, json};

/// The sizes of the numbers in the file, in bytes.
const EACH: usize = 2;

fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    let file = std::fs::read(words.next().context("which model?")?)?;
    let (length, rest) = file.split_first_chunk::<4>().context("the model is empty")?;
    let (table, numbers) = rest.split_at_checked(u32::from_le_bytes(*length) as usize).context("a short model")?;
    let mut table: Value = serde_json::from_slice(table)?;
    table.as_object_mut().context("no table")?.retain(|name, _| !["flow", "face"].contains(&name.as_str()));
    let mut kept = Vec::new();
    keep(&mut table, numbers, &mut kept)?;
    let table = serde_json::to_vec(&table)?;
    let whole = [&(table.len() as u32).to_le_bytes(), &*table, &*kept].concat();
    std::fs::write(words.next().context("where to?")?, whole)?;
    Ok(())
}

/// Moves the numbers of every layer together.
fn keep(value: &mut Value, numbers: &[u8], kept: &mut Vec<u8>) -> Result<()> {
    match value {
        Value::Object(things) => {
            if let (Some(from), Some(length)) = (place(things.get("offset")), place(things.get("length"))) {
                things.insert("offset".into(), json!(kept.len() / EACH));
                kept.extend(numbers.get(from..from + length).context("a short model")?);
                return Ok(());
            }
            things.values_mut().try_for_each(|value| keep(value, numbers, kept))
        }
        Value::Array(all) => all.iter_mut().try_for_each(|value| keep(value, numbers, kept)),
        _ => Ok(()),
    }
}

fn place(value: Option<&Value>) -> Option<usize> {
    Some(value?.as_u64()? as usize * EACH)
}

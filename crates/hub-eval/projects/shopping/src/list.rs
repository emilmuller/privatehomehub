//! The list, and the file it is kept in.

use std::{fs, path::PathBuf};

pub struct Thing {
    pub name: String,
    pub amount: u32,
    pub shop: Option<String>,
    pub is_bought: bool,
}

pub struct List {
    file: PathBuf,
    pub things: Vec<Thing>,
}

impl List {
    pub fn open() -> Result<Self, String> {
        let file = PathBuf::from(std::env::var_os("SHOPPING_LIST").unwrap_or_else(|| "shopping.txt".into()));
        let text = if file.exists() { fs::read_to_string(&file).map_err(|error| error.to_string())? } else { String::new() };
        let things = text.lines().map(read).collect::<Result<_, _>>()?;
        Ok(Self { file, things })
    }

    pub fn save(&self) -> Result<(), String> {
        fs::write(&self.file, self.things.iter().map(write).collect::<String>()).map_err(|error| error.to_string())
    }

    pub fn add(&mut self, name: &str, amount: u32, shop: Option<String>) {
        match self.things.iter_mut().find(|thing| thing.name == name && !thing.is_bought) {
            Some(thing) => {
                thing.amount += amount;
                thing.shop = shop.or(thing.shop.take());
            }
            None => self.things.push(Thing { name: name.into(), amount, shop, is_bought: false }),
        }
    }

    pub fn find(&mut self, name: &str) -> Result<&mut Thing, String> {
        self.things.iter_mut().find(|thing| thing.name == name).ok_or_else(|| format!("{name} is not on the list."))
    }
}

/// One line is `amount;bought;shop;name`.
fn read(line: &str) -> Result<Thing, String> {
    let parts: Vec<&str> = line.splitn(4, ';').collect();
    let [amount, bought, shop, name] = parts[..] else { return Err(format!("This line is broken: {line}")) };
    Ok(Thing {
        name: name.into(),
        amount: amount.parse().map_err(|_| format!("This line is broken: {line}"))?,
        shop: (!shop.is_empty()).then(|| shop.into()),
        is_bought: bought == "yes",
    })
}

fn write(thing: &Thing) -> String {
    let bought = if thing.is_bought { "yes" } else { "no" };
    format!("{};{bought};{};{}\n", thing.amount, thing.shop.as_deref().unwrap_or_default(), thing.name)
}

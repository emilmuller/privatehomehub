//! What somebody can type after `shopping`.

use crate::{list::List, words};

type Command = fn(&mut List, &[String]) -> Result<String, String>;

/// The name, what comes after it, what it does, and how.
const COMMANDS: &[(&str, &str, &str, Command)] = &[
    ("add", "<thing> [amount] [--shop <name>]", "Puts something on the list", add),
    ("bought", "<thing>", "Ticks it off", bought),
    ("remove", "<thing>", "Takes it off the list", remove),
    ("show", "", "Prints the list", show),
];

pub fn run(arguments: &[String]) -> Result<String, String> {
    let Some((name, rest)) = arguments.split_first() else { return Ok(help()) };
    let command = COMMANDS.iter().find(|(known, ..)| known == name);
    let (.., command) = command.ok_or_else(|| format!("There is no command {name}.\n\n{}", help()))?;
    let mut list = List::open()?;
    let text = command(&mut list, rest)?;
    list.save()?;
    Ok(text)
}

fn help() -> String {
    let lines = COMMANDS.iter().map(|(name, rest, about, _)| format!("  {:<42}{about}\n", format!("{name} {rest}")));
    format!("shopping <command>\n\n{}", lines.collect::<String>())
}

fn add(list: &mut List, rest: &[String]) -> Result<String, String> {
    let (rest, shop) = match rest.iter().position(|word| word == "--shop") {
        Some(at) => (&rest[..at], Some(rest.get(at + 1).ok_or("Which shop?")?.clone())),
        None => (rest, None),
    };
    let (amount, name) = match rest {
        [] => return Err("What should be on the list?".into()),
        [name @ .., amount] if !name.is_empty() && amount.parse::<u32>().is_ok() => {
            (amount.parse().unwrap_or(1), name.join(" "))
        }
        name => (1, name.join(" ")),
    };
    list.add(&name, amount, shop);
    Ok(format!("{} is on the list.\n", words::with_amount(&name, amount)))
}

fn bought(list: &mut List, rest: &[String]) -> Result<String, String> {
    let name = rest.join(" ");
    list.find(&name)?.is_bought = true;
    Ok(format!("{} is ticked off.\n", words::capital(&name)))
}

fn remove(list: &mut List, rest: &[String]) -> Result<String, String> {
    let name = rest.join(" ");
    list.find(&name)?;
    list.things.retain(|thing| thing.name != name);
    Ok(format!("{} is off the list.\n", words::capital(&name)))
}

fn show(list: &mut List, _: &[String]) -> Result<String, String> {
    if list.things.is_empty() {
        return Ok("There is nothing on the list.\n".into());
    }
    let lines = list.things.iter().map(|thing| {
        let mark = if thing.is_bought { "x" } else { " " };
        let shop = thing.shop.as_ref().map(|shop| format!(" ({shop})")).unwrap_or_default();
        format!("[{mark}] {}{shop}\n", words::with_amount(&thing.name, thing.amount))
    });
    Ok(lines.collect())
}

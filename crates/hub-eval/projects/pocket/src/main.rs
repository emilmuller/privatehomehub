//! The pocket money of our children. The parents are the bank.

mod bank;
mod money;
mod texts;

use std::process::ExitCode;

use bank::Bank;
use texts::Text;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match run(&arguments) {
        Ok(lines) => {
            lines.iter().for_each(|line| println!("{line}"));
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: &[&str]) -> Result<Vec<Text>, Text> {
    let mut bank = Bank::open()?;
    let lines = match *arguments {
        ["pay", child, amount] => {
            let amount = money::read(amount).ok_or(Text::NotMoney)?;
            let has = bank.change(child, amount);
            vec![Text::Paid { child: child.into(), amount, has }]
        }
        ["spend", child, amount] => {
            let amount = money::read(amount).ok_or(Text::NotMoney)?;
            if bank.of(child) < amount {
                return Err(Text::NotEnough { child: child.into(), has: bank.of(child) });
            }
            let has = bank.change(child, -amount);
            vec![Text::Spent { child: child.into(), amount, has }]
        }
        ["show"] => bank.all().map(|(child, has)| Text::Has { child: child.into(), has }).collect(),
        _ => return Err(Text::Help),
    };
    bank.save()?;
    Ok(lines)
}

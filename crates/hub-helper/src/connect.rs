use std::{
    io::{BufRead, BufReader, Write},
    time::Duration,
};

use anyhow::{Context, bail};
use futures::StreamExt;
use hub_client::{Arriving, Hub, Worker, nearby};

/// After the first hub was found, how long others can still say that they are there too.
const OTHERS: Duration = Duration::from_millis(1500);
const PATIENCE: Duration = Duration::from_secs(8);

/// Makes this computer somebody's: they choose it in the app and type the code that it shows here.
pub async fn connect(address: Option<&str>) -> anyhow::Result<Worker> {
    let hub = match address {
        Some(address) => Hub::find(address).await.with_context(|| format!("There is no hub at {address}"))?,
        None => find().await?,
    };
    println!("Connecting to “{}”.\n", hub.info().name);
    loop {
        let arriving = Arriving::at(&hub).await?;
        println!("In the app, open Settings > Computers. This computer is listed under “Add a computer”.");
        let Some(wanted) = arriving.wanted().await? else { continue };
        println!("\n{} is adding this computer. Enter this code in the app:\n\n    {}\n", wanted.by, wanted.code);
        match arriving.allowed().await? {
            Some(worker) => {
                println!("This computer is connected.");
                return Ok(worker);
            }
            None => println!("The code wasn't entered. Try again.\n"),
        }
    }
}

async fn find() -> anyhow::Result<Hub> {
    println!("Looking for your hub…");
    let mut hubs = std::pin::pin!(nearby());
    let mut found: Vec<Hub> = tokio::time::timeout(PATIENCE, hubs.next()).await.ok().flatten().into_iter().collect();
    if !found.is_empty() {
        let others = tokio::time::sleep(OTHERS);
        tokio::pin!(others);
        while let Some(hub) = tokio::select! { hub = hubs.next() => hub, () = &mut others => None } {
            found.push(hub);
        }
    }
    match found.len() {
        0 => {
            println!("There is no hub on this network. The app shows its address under Settings > Hub.");
            let address = ask("Address: ")?;
            Hub::find(&address).await.with_context(|| format!("There is no hub at {address}"))
        }
        1 => Ok(found.remove(0)),
        count => {
            for (number, hub) in found.iter().enumerate() {
                println!("  {}  {}", number + 1, hub.info().name);
            }
            loop {
                match ask(&format!("Which one is yours? (1-{count}) "))?.parse::<usize>() {
                    Ok(number) if (1..=count).contains(&number) => return Ok(found.remove(number - 1)),
                    _ => println!("Enter a number from 1 to {count}."),
                }
            }
        }
    }
}

/// Asks the person in the terminal, also when the program was started by a script that comes from a pipe.
fn ask(question: &str) -> anyhow::Result<String> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    let place = if cfg!(windows) { "CONIN$" } else { "/dev/tty" };
    let terminal = std::fs::File::open(place).context("Start this in a terminal, or name the hub with --hub")?;
    if BufReader::new(terminal).read_line(&mut answer)? == 0 {
        bail!("Start this in a terminal, or name the hub with --hub");
    }
    Ok(answer.trim().to_owned())
}

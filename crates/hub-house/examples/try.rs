//! Switches real devices to see whether they do what they are told, and puts each of them back to how it was.
//!
//!     cargo run -p hub-house --example try -- <port> <backup.tar> <folder> <plug>
//!
//! Lamps get switched, dimmed and warmer, and blinds move a little. Of the plugs, only the one with this number is
//! switched. It is told to go off again by itself after three seconds, so that it does even if this program or the
//! antenna fails. A plug that is on is left alone.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use hub_house::{Backup, House};
use hub_matter::{Attribute, Contact, Heard, MatterError, Memory, State, Value};
use hub_matter_standard::Standard;
use hub_thread::{Join, Port, SPEED, Saved};
use tokio::{sync::mpsc, time::timeout};

const ON_OFF: u32 = 0x06;
const LEVEL: u32 = 0x08;
const COLOR: u32 = 0x300;
const BLIND: u32 = 0x102;
const ON_WITH_TIMED_OFF: u32 = 0x42;

const IS_ON: Attribute = at(ON_OFF, 0);
const BRIGHTNESS: Attribute = at(LEVEL, 0);
const FADE: Attribute = at(LEVEL, 0x10);
const WARMTH: Attribute = at(COLOR, 7);
const POSITION: Attribute = at(BLIND, 0x0E);

/// All of these devices have what they are for in their first part.
const fn at(cluster: u32, attribute: u32) -> Attribute {
    Attribute { endpoint: 1, cluster, attribute }
}

type Failed = Box<dyn std::error::Error>;

struct Test {
    house: House,
    heard: mpsc::UnboundedReceiver<Heard>,
    names: BTreeMap<u64, String>,
    contacts: BTreeMap<u64, Contact>,
    values: BTreeMap<(u64, Attribute), Value>,
    start: Instant,
}

impl Test {
    fn say(&self, node: u64, text: &str) {
        let name = self.names.get(&node).map_or("", String::as_str);
        println!("{:>6.1} s  {node:>3} {name}  {text}", self.start.elapsed().as_secs_f32());
    }

    fn take(&mut self, heard: Heard) {
        match heard {
            Heard::Contact { node, contact } => {
                let before = self.contacts.insert(node, contact.clone());
                if before.is_none_or(|before| before.state != contact.state || before.failed != contact.failed) {
                    let problem = contact.problem.map(|problem| format!(": {problem}")).unwrap_or_default();
                    self.say(node, &format!("{:?}{problem}", contact.state));
                }
            }
            Heard::Said { node, said, .. } => {
                for one in said {
                    self.values.insert((node, one.attribute), one.value);
                }
            }
            Heard::Happened { .. } => {}
        }
    }

    /// Listens until this is so.
    async fn until(&mut self, longest: u64, is_so: impl Fn(&Self) -> bool) -> bool {
        let end = tokio::time::Instant::now() + Duration::from_secs(longest);
        while !is_so(self) {
            match tokio::time::timeout_at(end, self.heard.recv()).await {
                Ok(Some(heard)) => self.take(heard),
                _ => return false,
            }
        }
        true
    }

    fn is_connected(&self, node: u64) -> bool {
        self.contacts.get(&node).is_some_and(|contact| contact.state == State::Connected)
    }

    fn value(&self, node: u64, attribute: Attribute) -> Option<Value> {
        self.values.get(&(node, attribute)).cloned()
    }

    fn number(&self, node: u64, attribute: Attribute) -> Option<i64> {
        self.values.get(&(node, attribute))?.as_int()
    }

    /// Sends a command and waits until the device itself says that it is so.
    async fn tell(
        &mut self,
        node: u64,
        what: &str,
        (cluster, command): (u32, u32),
        fields: Vec<(u8, Value)>,
        is_so: impl Fn(&Self) -> bool,
    ) -> bool {
        let began = Instant::now();
        let answer = self.house.devices.command((node, 1, cluster, command), Value::Struct(fields), false);
        let answer = timeout(Duration::from_secs(60), answer).await.unwrap_or(Err(MatterError::Silent));
        let answered = began.elapsed().as_millis();
        let done = answer.is_ok() && self.until(60, is_so).await;
        let took = began.elapsed().as_millis();
        self.say(
            node,
            &match (answer, done) {
                (Err(problem), _) => format!("{what}: {problem} ({answered} ms)"),
                (Ok(_), true) => format!("{what}: answered after {answered} ms, and said so itself after {took} ms"),
                (Ok(_), false) => format!("{what}: answered after {answered} ms, but nothing came in 60 s"),
            },
        );
        done
    }

    async fn switch(&mut self, node: u64, is_on: bool) -> bool {
        let is_so = move |test: &Self| test.value(node, IS_ON) == Some(Value::Bool(is_on));
        self.tell(node, if is_on { "On" } else { "Off" }, (ON_OFF, is_on.into()), vec![], is_so).await
    }

    /// The last field of these two makes a lamp do it although it is off.
    async fn dim(&mut self, node: u64, level: i64) -> bool {
        let fields =
            vec![(0, Value::Uint(level as u64)), (1, Value::Uint(0)), (2, Value::Uint(1)), (3, Value::Uint(1))];
        let is_so = move |test: &Self| test.number(node, BRIGHTNESS) == Some(level);
        self.tell(node, &format!("Brightness {level} of 254"), (LEVEL, 0), fields, is_so).await
    }

    async fn warm(&mut self, node: u64, mireds: i64) -> bool {
        let fields =
            vec![(0, Value::Uint(mireds as u64)), (1, Value::Uint(0)), (2, Value::Uint(1)), (3, Value::Uint(1))];
        // Lamps round this.
        let is_so = move |test: &Self| test.number(node, WARMTH).is_some_and(|now| (now - mireds).abs() <= 2);
        self.tell(node, &format!("Color temperature {mireds} mired"), (COLOR, 0x0A), fields, is_so).await
    }

    async fn move_to(&mut self, node: u64, position: i64) -> bool {
        let is_so = move |test: &Self| test.number(node, POSITION).is_some_and(|now| (now - position).abs() <= 100);
        let fields = vec![(0, Value::Uint(position as u64))];
        self.tell(node, &format!("Position {} %", position / 100), (BLIND, 5), fields, is_so).await
    }

    async fn lamp(&mut self, node: u64) {
        let (Some(is_on), Some(level), Some(warmth)) =
            (self.value(node, IS_ON), self.number(node, BRIGHTNESS), self.number(node, WARMTH))
        else {
            return self.say(node, "doesn't say how it is, so it is left alone");
        };
        self.say(node, &format!("is on: {is_on:?}, brightness {level}, color temperature {warmth} mired"));
        self.switch(node, true).await;
        self.dim(node, 60).await;
        self.warm(node, 400).await;
        // A setting, and back.
        if let Some(fade) = self.value(node, FADE) {
            let changed = self.house.devices.write(node, vec![(FADE, Value::Uint(7))]).await;
            let now = self.house.devices.read(node, vec![FADE.into()]).await;
            self.say(node, &format!("Setting changed: {changed:?}, reads {now:?}"));
            let changed = self.house.devices.write(node, vec![(FADE, fade.clone())]).await;
            self.say(node, &format!("Setting back to {fade:?}: {changed:?}"));
        }
        for _ in 0..3 {
            let was = [
                self.warm(node, warmth).await,
                self.dim(node, level).await,
                self.switch(node, is_on == Value::Bool(true)).await,
            ];
            if was == [true; 3] {
                break;
            }
        }
    }

    async fn plug(&mut self, node: u64) {
        let commands = self.value(node, at(ON_OFF, 0xFFF9));
        let commands = commands.as_ref().and_then(Value::as_list).unwrap_or_default();
        let can = commands.iter().any(|command| command.as_int() == Some(ON_WITH_TIMED_OFF.into()));
        if self.value(node, IS_ON) != Some(Value::Bool(false)) || !can {
            return self.say(node, "is on or can't go off by itself, so it is left alone");
        }
        let fields = vec![(0, Value::Uint(0)), (1, Value::Uint(30)), (2, Value::Uint(0))];
        let is_on = move |test: &Self| test.value(node, IS_ON) == Some(Value::Bool(true));
        self.tell(node, "On for three seconds", (ON_OFF, ON_WITH_TIMED_OFF), fields, is_on).await;
        let is_off = self.until(15, |test| test.value(node, IS_ON) == Some(Value::Bool(false))).await;
        self.say(node, if is_off { "went off by itself" } else { "is still on, so it is switched off" });
        for _ in 0..5 {
            if self.switch(node, false).await {
                break;
            }
        }
    }

    async fn blind(&mut self, node: u64) {
        let Some(position) = self.number(node, POSITION) else {
            return self.say(node, "doesn't say where it is, so it is left alone");
        };
        let other = if position < 5000 { position + 1500 } else { position - 1500 };
        self.move_to(node, other).await;
        for _ in 0..3 {
            if self.move_to(node, position).await {
                break;
            }
        }
        // The last bit of the way.
        self.until(20, |test| test.number(node, POSITION) == Some(position)).await;
    }

    /// How the device is according to itself.
    async fn read(&self, node: u64, what: &[Attribute]) -> Vec<Value> {
        let said = self.house.devices.read(node, what.iter().map(|one| (*one).into()).collect()).await;
        said.unwrap_or_default().into_iter().map(|said| said.value).collect()
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failed> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let given: Vec<String> = env::args().skip(1).collect();
    let [port, backup, folder, plug] = given.as_slice() else {
        return Err("Usage: try <port> <backup.tar> <folder> <plug>".into());
    };
    let (folder, plug) = (PathBuf::from(folder), plug.parse::<u64>()?);
    let start = Instant::now();
    let backup = Backup::open(backup, &std::env::temp_dir())?;
    let keys = backup.keys.ok_or("The backup has no Matter devices")?;
    let dataset = backup.network.ok_or("The backup has no Thread network")?;
    let memory = folder.join("network.saved");
    let saved: Saved = fs::read(&memory).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    let keep = Box::new(move |saved: &Saved| {
        if let Err(error) = serde_json::to_vec(saved).map_err(Into::into).and_then(|text| fs::write(&memory, text)) {
            eprintln!("Nothing is remembered: {error}");
        }
    });
    let (say, heard) = mpsc::unbounded_channel();
    let house = House::open(&keys, &[], BTreeSet::new(), say, Memory::default()).await?;
    let thread = house.join(Port::open(port, SPEED)?, Join { dataset: dataset.to_vec(), saved, keep }).await?;
    let names = backup.devices.into_iter().map(|(node, moves)| (node, moves.name)).collect();
    let mut test = Test { house, heard, names, contacts: BTreeMap::new(), values: BTreeMap::new(), start };

    // Whoever is there after this is tried. The others are off.
    test.until(150, |test| test.contacts.len() >= 11 && test.contacts.keys().all(|node| test.is_connected(*node)))
        .await;
    let is = |test: &Test, node: u64, name: &str| {
        let types = test.value(node, Attribute { endpoint: 1, cluster: 0x1D, attribute: 0 });
        let types = types.as_ref().and_then(Value::as_list).unwrap_or_default().to_vec();
        types.iter().filter_map(|one| one.field(0)?.as_int()).any(|number| {
            let known = u32::try_from(number).ok().and_then(|number| Standard::get().device_type(number));
            known.is_some_and(|known| known.name.contains(name))
        })
    };
    let nodes: Vec<u64> = test.contacts.keys().copied().filter(|node| test.is_connected(*node)).collect();
    println!("{:>6.1} s  {} devices are connected\n", start.elapsed().as_secs_f32(), nodes.len());
    let what = [IS_ON, BRIGHTNESS, WARMTH, POSITION];
    for node in nodes {
        let before = test.read(node, &what).await;
        if is(&test, node, "Light") && !is(&test, node, "Sensor") {
            test.lamp(node).await;
        } else if is(&test, node, "WindowCovering") {
            test.blind(node).await;
        } else if node == plug {
            test.plug(node).await;
        } else {
            continue;
        }
        let after = test.read(node, &what).await;
        test.say(node, &format!("before {before:?}, after {after:?}\n"));
    }
    thread.stop().await;
    println!("{:>6.1} s  Left the network", start.elapsed().as_secs_f32());
    Ok(())
}

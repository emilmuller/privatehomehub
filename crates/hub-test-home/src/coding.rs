//! What the pretend AI makes in a folder on somebody's computer: a page for a birthday out of nothing, and a program with a mistake in it
//! that it first has to write itself.

use serde_json::{Value, json};

use crate::pretend_ai::Say;

const PAGE: &str = r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width">
    <title>Emma turns 8</title>
    <link rel="stylesheet" href="style.css">
  </head>
  <body>
    <main>
      <p class="when">Saturday 16 January, 14:00</p>
      <h1>Emma turns 8</h1>
      <p id="wait"></p>
      <div class="cake" id="cake"></div>
      <button id="blow">Blow out a candle</button>
    </main>
    <script src="party.js"></script>
  </body>
</html>
"#;

const STYLE: &str = r"body {
  margin: 0;
  min-height: 100vh;
  display: grid;
  place-items: center;
  background: radial-gradient(circle at 50% 80%, #5b2a86, #1b1035 70%);
  color: #fff4e6;
  font-family: ui-rounded, 'Nunito', system-ui, sans-serif;
  text-align: center;
}

h1 {
  margin: 0.1em 0;
  font-size: 2rem;
}

.when, #wait {
  margin: 0;
  opacity: 0.8;
  letter-spacing: 0.02em;
}

.cake {
  display: flex;
  justify-content: center;
  gap: 14px;
  width: 280px;
  margin: 72px auto 32px;
  border-bottom: 84px solid #ff8fab;
  border-radius: 0 0 26px 26px;
  box-shadow: inset 0 -6px #fff4e6, 0 30px 60px #0006;
}

.candle {
  position: relative;
  width: 10px;
  height: 46px;
  border-radius: 4px 4px 0 0;
  background: repeating-linear-gradient(-45deg, #ffd166 0 6px, #fff4e6 6px 12px);
}

.candle::before {
  content: '';
  position: absolute;
  left: -2px;
  bottom: 50px;
  width: 14px;
  height: 22px;
  border-radius: 50% 50% 50% 50% / 65% 65% 35% 35%;
  background: radial-gradient(circle at 50% 75%, #fff, #ffd166 45%, #ff7b00);
  box-shadow: 0 0 24px 6px #ffb02e99;
  transition: transform 0.35s, opacity 0.35s;
}

.candle.out::before {
  transform: translate(12px, -14px) scale(0.2);
  opacity: 0;
}

button {
  padding: 0.8em 1.6em;
  border: 0;
  border-radius: 99px;
  background: #ffd166;
  color: #3b1d5e;
  font: inherit;
  font-weight: 700;
  cursor: pointer;
}
";

const PARTY: &str = r##"const party = new Date("2027-01-16T14:00");
const wait = document.querySelector("#wait");
const cake = document.querySelector("#cake");
const blow = document.querySelector("#blow");

const candles = Array.from({ length: 8 }, () => {
  const candle = document.createElement("div");
  candle.className = "candle";
  cake.append(candle);
  return candle;
});

const midnight = (day) => new Date(day).setHours(0, 0, 0, 0);
const days = Math.round((midnight(party) - midnight(new Date())) / 86_400_000);
wait.textContent = days > 0 ? `${days} days to go` : "Today is the day!";

blow.addEventListener("click", () => {
  const lit = candles.filter((candle) => !candle.classList.contains("out"));
  if (lit.length === 0) {
    candles.forEach((candle) => candle.classList.remove("out"));
  } else {
    lit[0].classList.add("out");
  }
  blow.textContent = lit.length === 1 ? "Light them again" : "Blow out a candle";
});
"##;

const MONEY: &str = r"RATES = {8: 40, 10: 60, 13: 100}


def pocket_money(age, chores):
    base = 0
    for from_age, amount in RATES.items():
        if age > from_age:
            base = amount
    return base + 10 * chores
";

const MONEY_TEST: &str = r"import unittest

from money import pocket_money


class PocketMoney(unittest.TestCase):
    def test_grows_with_age(self):
        self.assertEqual(pocket_money(9, 0), 40)

    def test_begins_on_the_birthday(self):
        self.assertEqual(pocket_money(10, 0), 60)

    def test_pays_for_chores(self):
        self.assertEqual(pocket_money(9, 3), 70)


if __name__ == '__main__':
    unittest.main()
";

fn write(path: &str, text: &str) -> (&'static str, Value) {
    ("write_file", json!({ "path": path, "text": text }))
}

fn run(command: &str, purpose: &str) -> (&'static str, Value) {
    ("run_command", json!({ "command": command, "purpose": purpose }))
}

fn look(input: Value) -> (&'static str, Value) {
    ("use_page", input)
}

pub fn title(question: &str) -> &'static str {
    match question {
        words if words.contains("pocket money") => "Fix the pocket money",
        words if words.contains("birthday") => "A page for Emma's birthday",
        words if words.contains("build the app") => "Build the app",
        _ => "Notes from the folder",
    }
}

/// Nothing if it is about something else.
pub fn turn(question: &str, turn: usize) -> Option<Say> {
    match question {
        words if words.contains("birthday") => Some(birthday(turn)),
        words if words.contains("pocket money") => Some(pocket_money(turn)),
        words if words.contains("build the app") => Some(build(turn)),
        _ => None,
    }
}

/// The same for a chat without a folder. It gets one when it needs one.
pub fn in_any_chat(question: &str, turn: usize) -> Option<Say> {
    match question {
        words if words.contains("mandelbrot") => Some(mandelbrot(turn)),
        words if words.contains("on my mac") => Some(on_the_mac(turn)),
        words if words.contains("how much space") => Some(space(turn)),
        // Such as `Add the discount to the shop here, and to the app on Bob's Mac`.
        words => words.split_once("the app on ").map(|(_, other)| on_both(other.trim_end_matches(['.', '\n']), turn)),
    }
}

const MANDELBROT: &str = r#"import numpy as np
from PIL import Image

WIDTH, HEIGHT, STEPS = 1600, 1000, 120
x = np.linspace(-2.45, 1.0, WIDTH)
y = np.linspace(-1.08, 1.08, HEIGHT)
c = (x + 1j * y[:, None]).ravel()
smooth = np.zeros(c.size)

# Only the points that are still inside are worth another step.
left, start, z = np.arange(c.size), c, np.zeros_like(c)
for step in range(STEPS):
    z = z * z + start
    size = np.abs(z)
    gone = size > 16
    smooth[left[gone]] = step + 1 - np.log2(np.log2(size[gone]))
    left, start, z = left[~gone], start[~gone], z[~gone]
smooth = smooth.reshape(HEIGHT, WIDTH)

# Night blue, over violet and coral, to a warm light.
stops = np.array([[11, 13, 38], [63, 32, 112], [190, 60, 110], [247, 140, 86], [255, 224, 160], [11, 13, 38]])
at = (np.sqrt(np.maximum(smooth, 0)) * 0.62) % (len(stops) - 1)
low = at.astype(int)
share = (at - low)[..., None]
colors = stops[low] * (1 - share) + stops[low + 1] * share
colors.reshape(-1, 3)[left] = (6, 7, 18)
picture = Image.fromarray(colors.astype("uint8"))
picture.save("mandelbrot.png")
print("Saved mandelbrot.png,", picture.size)
"#;

fn mandelbrot(turn: usize) -> Say {
    match turn {
        0 => Say { calls: vec![("open_tools", json!({ "groups": ["computer"] }))], ..Say::default() },
        1 => {
            let script = json!({ "purpose": "Drawing the Mandelbrot set", "code": MANDELBROT,
                                 "packages": ["numpy", "pillow"] });
            Say { thinking: "I'll draw it with Python.", calls: vec![("run_python", script)], ..Say::default() }
        }
        _ => Say {
            text: "Here's the Mandelbrot set. The black part in the middle never escapes, and the colors show how \
                   quickly everything around it does. Do you want to see a part of the edge up close?",
            ..Say::default()
        },
    }
}

fn on_the_mac(turn: usize) -> Say {
    match turn {
        0 => Say { calls: vec![("open_tools", json!({ "groups": ["computer"] }))], ..Say::default() },
        1 => {
            let folder = json!({ "their_folder": true, "why": "Which folder is your app in?" });
            Say { calls: vec![("use_computer", folder)], ..Say::default() }
        }
        2 => Say { calls: vec![("list_files", json!({ "depth": 2 }))], ..Say::default() },
        _ => Say { text: "I found your app. What do you want to change?", ..Say::default() },
    }
}

/// Something that needs two computers, at the same time as far as that goes.
fn on_both(other: &str, turn: usize) -> Say {
    let there = |(name, mut input): (&'static str, Value)| {
        input["computer"] = other.into();
        (name, input)
    };
    match turn {
        0 => Say { calls: vec![("open_tools", json!({ "groups": ["computer"] }))], ..Say::default() },
        1 => Say {
            text: "The shop runs here, and the app is built on the other computer. I'll change both.",
            calls: vec![
                write("prices.json", "{\n  \"cake\": 40,\n  \"discount\": 0.1\n}\n"),
                there(write("Prices.swift", "struct Prices {\n    let cake = 40.0\n    let discount = 0.1\n}\n")),
                there(write("build.sh", "echo \"Building the app\"; sleep 4; echo \"Build succeeded\"\n")),
            ],
            ..Say::default()
        },
        2 => Say {
            calls: vec![
                run("grep discount prices.json", "Checking the shop"),
                there(run("sh build.sh", "Building the app")),
            ],
            ..Say::default()
        },
        3 => Say {
            text: "The app has the prices as well, so I'll keep a copy of them here.",
            calls: vec![("copy_files", json!({ "from": other, "paths": ["Prices.swift"] }))],
            ..Say::default()
        },
        4 => Say { calls: vec![("read_file", json!({ "path": "/etc/hosts" }))], ..Say::default() },
        _ => Say {
            text: "The discount of 10% is in the shop and in the app. The app was built without errors.",
            ..Say::default()
        },
    }
}

fn space(turn: usize) -> Say {
    match turn {
        0 => Say { calls: vec![("open_tools", json!({ "groups": ["computer"] }))], ..Say::default() },
        1 => Say { calls: vec![run("df -h .", "Checking the disk")], ..Say::default() },
        _ => Say { text: "There is plenty of space left on this computer.", ..Say::default() },
    }
}

/// Takes a minute, so that somebody can close the app meanwhile and see how it goes on.
fn build(turn: usize) -> Say {
    let parts = "for part in $(seq 1 20); do echo \"Compiling part $part of 20\"; sleep 3; done; echo Finished";
    match turn {
        0 => Say {
            text: "I'll build it now. That takes about a minute.",
            calls: vec![run(parts, "Building the app")],
            ..Say::default()
        },
        1 => Say { calls: vec![write("built.txt", "The app was built.\n")], ..Say::default() },
        _ => Say { text: "The app is built, without errors or warnings.", ..Say::default() },
    }
}

fn birthday(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "The folder is empty. I need a page, its styles and the candles.",
            text: "I'll create a page with a countdown and a cake with candles that Emma can blow out.",
            calls: vec![write("index.html", PAGE), write("style.css", STYLE), write("party.js", PARTY)],
            ..Say::default()
        },
        1 => {
            Say { calls: vec![look(json!({ "open": "index.html", "purpose": "Checking the page" }))], ..Say::default() }
        }
        2 => {
            let change = json!({
                "path": "style.css",
                "from": 14,
                "to": 14,
                "first": "  font-size: 2rem;",
                "text": "  font-size: clamp(3rem, 11vw, 6rem);\n  line-height: 1.1;\n  background: \
                         linear-gradient(90deg, #ffd166, #ff8fab);\n  background-clip: text;\n  color: transparent;"
            });
            Say { thinking: "The title is too small.", calls: vec![("edit_file", change)], ..Say::default() }
        }
        3 => {
            let steps = json!([{ "click": 1 }, { "click": 1 }, { "click": 1 }]);
            Say {
                calls: vec![look(json!({ "steps": steps, "purpose": "Blowing out three candles" }))],
                ..Say::default()
            }
        }
        4 => {
            let phone = json!({ "device": "phone", "purpose": "Checking the page on a phone" });
            Say { calls: vec![look(phone)], ..Say::default() }
        }
        5 => {
            let computer = json!({ "device": "computer", "purpose": "Checking the page on a computer" });
            Say { calls: vec![look(computer)], ..Say::default() }
        }
        _ => Say {
            text: "The page is ready. You can try it next to this chat.\n\n- It counts down the days until the party \
                   on January 16\n- The cake has eight candles, and each click blows one out\n- It also works on \
                   phones, so you can send it to the guests\n\nShould I add a list where guests can reply?",
            ..Say::default()
        },
    }
}

fn pocket_money(turn: usize) -> Say {
    match turn {
        0 => Say {
            text: "I'll write the program and a few tests first.",
            calls: vec![write("money.py", MONEY), write("test_money.py", MONEY_TEST)],
            ..Say::default()
        },
        1 => Say { calls: vec![run("sleep 2; python3 test_money.py -v", "Running the tests")], ..Say::default() },
        2 => {
            let change = json!({ "path": "money.py", "from": 7, "to": 7, "first": "        if age > from_age:", "text": "        if age >= from_age:" });
            Say {
                thinking: "At 10, a child still gets the amount for 8. It has to change on the birthday.",
                text: "One test fails: the higher amount starts a year too late at 10. I'll fix it.",
                calls: vec![("edit_file", change)],
                ..Say::default()
            }
        }
        3 => Say { calls: vec![run("python3 test_money.py -v", "Running the tests again")], ..Say::default() },
        _ => Say {
            text: "All three tests pass now. The bug was in `money.py:7`: `>` has to be `>=`, so that the new \
                   amount starts on the birthday.",
            ..Say::default()
        },
    }
}

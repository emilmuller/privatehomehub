//! What the pretend AI makes in the Workshop: a page for a birthday out of nothing, and a program with a mistake in it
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

const days = Math.ceil((party - new Date()) / 86_400_000);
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
        words if words.contains("birthday") => "A page for Emma's birthday",
        words if words.contains("pocket money") => "Pocket money that is right",
        _ => "Notes from the folder",
    }
}

/// Nothing if it is about something else.
pub fn turn(question: &str, turn: usize) -> Option<Say> {
    match question {
        words if words.contains("birthday") => Some(birthday(turn)),
        words if words.contains("pocket money") => Some(pocket_money(turn)),
        _ => None,
    }
}

fn birthday(turn: usize) -> Say {
    match turn {
        0 => Say {
            thinking: "An empty folder, so I can begin from nothing. A page, how it looks, and the candles.",
            text: "I'll make a page that counts the days, with a cake whose candles Emma can blow out.",
            calls: vec![write("index.html", PAGE), write("style.css", STYLE), write("party.js", PARTY)],
            ..Say::default()
        },
        1 => Say {
            calls: vec![look(json!({ "open": "index.html", "purpose": "Looking at the page" }))],
            ..Say::default()
        },
        2 => {
            let change = json!({
                "from": 14,
                "to": 14,
                "first": "  font-size: 2rem;",
                "text": "  font-size: clamp(3rem, 11vw, 6rem);\n  line-height: 1.1;\n  background: linear-gradient(90deg, #ffd166, #ff8fab);\n  background-clip: text;\n  color: transparent;"
            });
            Say {
                thinking: "The title is far too small for a party.",
                calls: vec![("edit_file", json!({ "path": "style.css", "changes": [change] }))],
                ..Say::default()
            }
        }
        3 => {
            let steps = json!([{ "click": 1 }, { "click": 1 }, { "click": 1 }]);
            Say {
                calls: vec![look(json!({ "steps": steps, "purpose": "Blowing out three candles" }))],
                ..Say::default()
            }
        }
        4 => {
            let phone = json!({ "device": "phone", "purpose": "Looking at it on a phone" });
            Say { calls: vec![look(phone)], ..Say::default() }
        }
        5 => {
            let computer = json!({ "device": "computer", "purpose": "Looking at it on a computer again" });
            Say { calls: vec![look(computer)], ..Say::default() }
        }
        _ => Say {
            text: "The page is ready, and you can use it right here beside our conversation.\n\n- It counts the days \
                   until the party on January 16\n- The cake has eight candles, and each click blows one out\n- It \
                   works on phones too, so you can send it to the guests\n\nShall I add a list where they can say that \
                   they come?",
            ..Say::default()
        },
    }
}

fn pocket_money(turn: usize) -> Say {
    match turn {
        0 => Say {
            text: "I'll write the program and a few checks for it first.",
            calls: vec![write("money.py", MONEY), write("test_money.py", MONEY_TEST)],
            ..Say::default()
        },
        1 => Say { calls: vec![run("sleep 2; python3 test_money.py -v", "Runs the checks.")], ..Say::default() },
        2 => {
            let change = json!({ "from": 7, "to": 7, "first": "        if age > from_age:", "text": "        if age >= from_age:" });
            Say {
                thinking: "Somebody who turns 10 still gets the money of a child of 8. It has to count from the \
                           birthday itself.",
                text: "One check fails: whoever turns 10 has to wait another year for more money. That is easy to fix.",
                calls: vec![("edit_file", json!({ "path": "money.py", "changes": [change] }))],
                ..Say::default()
            }
        }
        3 => Say { calls: vec![run("python3 test_money.py -v", "Runs the checks again.")], ..Say::default() },
        _ => Say {
            text: "All three checks pass now. The mistake was in `money.py`, line 7: `>` had to be `>=`, so that the \
                   new amount begins on the birthday.",
            ..Say::default()
        },
    }
}

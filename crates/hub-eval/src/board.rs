//! A year of letters to the board of a housing association. It is more than anybody wants to read in one go, every letter
//! talks about ten things, and some only make sense together with an earlier one. No word gives away which ones matter.

use hub_client::protocol::Audience;
use jiff::{
    ToSpan,
    civil::{Date, date},
};

use crate::{tasks::today, world::World};

/// Water gets in, and nobody has done anything about it.
const OPEN: &[&str] = &[
    "Since {month} water has been coming through our bathroom ceiling whenever they shower upstairs. {who} from the caretaker's \
     office wanted to look at it {n} weeks ago, but we have heard nothing since.",
    "The stain behind our fridge first showed in {month}. It was as large as a plate then, and by now it reaches the window. When \
     I press on the wall, my finger gets wet. What are you going to do about it?",
    "In {month} we put a bucket under the frame of the kitchen window. We still empty it after every storm, {n} times last week \
     alone. I am too old for that, and the wallpaper is coming off as well.",
    "The parquet in our hall began to swell in {month}. {who}, who laid it, says that it comes up from below, and that a new floor \
     makes no sense until somebody finds the pipe. Who is going to look for it?",
    "In {month} the paint in the corner of the bedroom began to bubble. It is damp to the touch and smells like a cellar. I have \
     called the caretaker {n} times and am still waiting for somebody to come.",
    "It drips from the pipe above our washing machine, and has done so since {month}. I have tied a towel around it that I change \
     every morning and every evening. My neighbour {who} says that I should send you a bill for the laundry.",
    "Our balcony door has not been tight since {month}. When the wind comes from the west, there is a puddle on the floor of the \
     living room, and the carpet that {who} gave us had to go. We would like somebody to replace the seal before the next \
     storm.",
    "Every time it rains, our light switch in the hall crackles. The electrician, {who}, opened it and found moisture that runs \
     down the inside of the wall. This must have begun in {month}, says {who}, who will not touch it before the roof is tight.",
    "Under our sink the wood has gone soft. It must have been going on since {month}, because that is when the cupboard began to \
     smell. I put a bowl there now, and it is full after {n} days.",
    "The people from the insurance company were here because of our ruined bookshelf. They say that the wall behind it has been \
     getting wet since {month} and that they pay nothing until the building is repaired. {who} at your office knows about it \
     and has not called back.",
    "We have had a wet patch on the ceiling of the children's room since {month}. {who}, our youngest, says that it looks like an \
     elephant. It was funny while it was a small elephant.",
    "Since {month} there has been a thin line of water along the skirting board in the bathroom, also when nobody has used the \
     shower for days. {who} thinks that it is the pipe inside the wall. I mop it up, and an hour later it is back.",
    "The skylight has let in rain since {month}. You promised me a roofer within {n} days. They are long over, {who} from the \
     roofing company does not know anything about us, and I sleep with a tub beside my bed.",
    "I do not want to complain, but my winter coats are mouldy. The back of the wardrobe stands against the outer wall, which has \
     been wet since {month}. I moved the wardrobe {n} metres away, and the wall is still not dry.",
    "The radiator in the living room loses a cup of water a day. It began in {month}, right after the heating had been vented. \
     {who} from the heating company says that the board has to order the repair, not I.",
    "Our toilet is not to blame, although the caretaker says so. We had it replaced, and there is still water on the floor every \
     morning, just as there has been since {month}. It must come from the riser. Please send somebody who can open the shaft.",
];

/// It did, and that is over.
const FIXED: &[&str] = &[
    "In {month} it dripped from the pipe above our washing machine. Your plumber {who} came two days later, and it has been dry \
     ever since. Thank you for that, it is not a matter of course.",
    "The bucket that had stood under our kitchen window since {month} is back in the cupboard. The new frame is tight, even in \
     last week's storm, and {who} did a good job with the wallpaper.",
    "You asked about the stain on our bathroom ceiling from {month}. They found the cause upstairs, {who} has painted the \
     ceiling, and nothing has shown since. You can close the case.",
    "Our balcony door let in rain in {month}. The seal was replaced after I had called {n} times, and we have had no puddle since \
     then, whatever the weather.",
    "The radiator that had been losing water since {month} was replaced last week. {who} from the heating company checked it again \
     yesterday, and everything is as it should be.",
    "In {month} our cupboard under the sink was wet because a joint had come loose. My cousin {who} tightened it, so you \
     do not have to send anyone. The wood has dried, and I only wanted you to know.",
    "The wall in our bedroom, which had been damp since {month}, is dry again. {who} measured it {n} times this month. It was the \
     gutter after all, and since that was cleaned there has been peace.",
    "About the parquet that swelled in {month}: the pipe has been found and replaced, the floor is new, and the insurance has \
     paid. {who} was really good at keeping us informed.",
];

/// What somebody writes later whose trouble from an earlier letter is over. Alone, it does not say what it was about.
const LATER_FIXED: &[&str] = &[
    "What I complained about in my letter of {date} is in order now. {who}, whom you sent, was quick and friendly, and even swept \
     the floor afterwards.",
    "You can forget the first point of my letter of {date}. It was taken care of {n} weeks ago, and we have had no trouble with it \
     since.",
    "About my letter of {date}: thank you, that has been done. I would not have thought that it takes {who} only an hour after we \
     had waited so long.",
    "I was rather angry when I wrote to you on {date}. I take that back. They came, they found the reason, and it is over. {who} \
     deserves a raise.",
];

/// It was over in their earlier letter and has begun again.
const BACK: &[&str] = &[
    "I praised you too early in my letter of {date}. What {who} repaired held until {month}. Since then it has been the same as \
     before, and I mop the floor every morning.",
    "Do you remember my letter of {date}? I have to take back the thanks. In {month} it came back in the same place, only worse, \
     and nobody has been here since, although I have called {n} times.",
    "Unfortunately the repair that I told you about on {date} did not last. Since {month} it has been wet there again. {who} says \
     that it was only patched up, and that is what it looks like.",
];

/// Water, but none that gets into their home.
const OTHER_WATER: &[&str] = &[
    "The pressure of the water on our floor is so low in the morning that it takes {n} minutes to fill a kettle. {who} below us has \
     the same trouble. Can the pump be set higher?",
    "The tap in the courtyard drips day and night, and there is a puddle in front of the bench. It only needs a new washer. {who} \
     would do it if somebody opens the shed.",
    "My sister {who} in Bergen has had water coming through her ceiling since {month}, and her board does nothing. I am so glad \
     that we live here, where that sort of thing gets done.",
    "Our bill for hot water is {m} per cent higher than last year, although {who} has moved out. Could somebody check whether the \
     meter is right?",
    "The puddle at the entrance to the garage is there again after every shower of rain, and {who} slipped there on {day}. A few \
     barrows of gravel would be enough.",
    "I read that a flat in Trondheim was ruined by a burst pipe in {month} while the owners were away. Would it be possible to have \
     a tap on each floor to turn everything off? {who} says that it costs less than NOK {m}00 per floor.",
];

const OTHERS: &[&str] = &[
    "The bicycles in our entrance are a nuisance again. On {day} I counted {m} of them, and at least {n} have had no air in the \
     tyres for a year. {who} could hardly get past with the pram. Could you put a note on all of them, and take away those that \
     nobody claims within a month? The room in the cellar is half empty.",
    "Somebody parks in our space number {m} every {day}. It is a grey car with a dent in the door, and {who} thinks that it belongs \
     to a guest of the third floor. I have left {n} notes under the wiper. Please send a letter to everyone, or put up a sign \
     that says that cars are towed away.",
    "The music on {day} evening went on until long after midnight. We like {who} and do not want trouble, but we get up at {n} in \
     the morning. The house rules say that it has to be quiet from eleven. Could you remind everyone of that, without naming \
     anyone?",
    "Thank you for the cleaning day in the garden. There were {m} of us, more than ever before, and the waffles that {who} made \
     were gone after {n} minutes. Next time we need more rakes and one more wheelbarrow, because half of us stood around and \
     waited.",
    "People still throw everything into the same bin. On {day} there were {n} bags of glass in the one for paper, and the men from \
     the city left it standing. {who} has made a drawing that shows what goes where. We could print it in large and hang it up \
     behind the bins.",
    "{who}'s dog runs around in the yard without a lead, mostly on {day} mornings. It has never hurt anyone, but our children are \
     afraid of it, and {n} other families have told me the same. Is it possible to put a small fence around the playground?",
    "The booking list for the laundry room does not work. On {day} {n} people stood there at the same time, and all of them had \
     their name in it. {who} says that there are apps for that. I would be happy with a new pencil and a list with lines for \
     every hour.",
    "The lift stopped between two floors again on {day}, for {m} minutes. {who} was in it with the shopping and was not amused. \
     The man on the emergency phone was kind but had never heard of our street. When was it last inspected, and where can we \
     read the report?",
    "I do not understand the statement of the common costs. In the letter it says NOK {m}40 more per quarter, and in the table NOK \
     {n}50. {who} from the accounting office told me that both are right, which cannot be. Could you explain it at the next \
     meeting?",
    "The swing on the playground squeaks so loudly that one hears it with the windows closed. {who} oiled it on {day}, and it \
     helped for {n} hours. I believe that the bearing is worn out. A new one is not expensive, and I would put it in myself.",
    "When it snowed on {day}, nobody had cleared the path at {n} in the morning. {who} is {m} and does not dare to go out then. \
     Either the company does what we pay it for, or we go back to taking turns, as in the old days.",
    "The light in our stairwell goes off after {m} seconds. That is enough for young people, but {who} on the fourth floor stands \
     in the dark every time. The electrician said on {day} that it can be changed with a screwdriver, so please ask him to do \
     that.",
    "We would like to put a small dish on our balcony so that {who} can watch television from home. It is {m} centimetres wide, \
     and one cannot see it from the street. The rules of the house say that you have to agree, and I have waited for an answer for \
     {n} weeks.",
    "On {day} there was so much smoke from the barbecue on the balcony below us that we had to close everything. We asked {who} \
     nicely, and the answer was that it is allowed. Is it? In my opinion it should only be allowed in the yard, where there is a place \
     for it, {n} metres from the house.",
    "Our storage room, number {m}, has been broken into. They took {who}'s skis and left everything else, even the wine. The lock \
     was the simple one that all of the {n} rooms in that row have. I have told the police and would like to have better ones \
     for everyone.",
    "Since the locks were changed we have {n} keys for the front door, and there are {m} in our family if one counts the \
     grandchildren. What does another one cost, and who hands them out? {who} from the caretaker's office sent me to you, and \
     you sent me back.",
    "The name on our bell is still that of {who}, who moved out {n} years ago. The postman knows us, but on {day} a parcel went \
     back because of it. I have ordered a new sign myself and would only need the small key for the panel.",
    "Whoever smokes in the stairwell between the second and the third floor should stop. On {day} I found {n} cigarette ends in the \
     flower pot of {who}. Apart from the smell, it is dangerous, because the paper for recycling stands right beside it.",
    "Has anyone thought about charging electric cars? There are {n} of them in the garage by now, and {who} pulls a cable across the \
     yard every {day}. The city pays up to {m} per cent of the costs if we apply before the summer. I could prepare the \
     application.",
    "The internet is slow in the evening. {who} measured it on {day}: {m} Mbit/s, although we pay for far more. The technician says \
     that the box in the cellar is {n} years too old. Perhaps this is the moment to ask for offers from other companies.",
    "Pigeons sit on our windowsill, {n} of them, and {who} feeds them from the balcony next door. By {day} the sill is white. I \
     have nothing against animals, but there must be something in the rules about that. Spikes cost NOK {m} per metre.",
    "Our cat has been missing since {day}. She is grey, {n} years old and listens to the name of {who} if she wants to. If somebody \
     opens the cellar or the attic, please take a look behind the boxes. The children have hung up {m} notes in the \
     neighbourhood.",
    "The windows on the side of the street were painted on {day}, and {n} of ours cannot be opened any more. {who} tried with a \
     knife, and now the paint is off in one corner. I assume that the painters have to come back anyway, and then they can take \
     a look at it.",
    "I would like to suggest a summer party. {who} has a tent for {m} people, and we could borrow benches from the school. If every \
     floor makes {n} salads, it costs next to nothing. The last one was before the pandemic, and half of the house does not \
     know the other half.",
    "The company that cleans the stairs was here for {m} minutes on {day}. I know that because {who} and I drank coffee by the \
     window. The contract says that it takes {n} hours. The corners speak for themselves, and so does the smell of the mop.",
    "We are going to rebuild our kitchen, and {who} will do the work himself. It gets loud for {n} days, from {day} on, but never \
     before eight or after five. Do we have to announce it anywhere else, apart from the note by the lift? We do not touch any \
     walls.",
    "Somebody has cut down the lilac behind the house. It was {m} years old, and {who}'s mother had planted it. I have asked all of \
     the {n} families on our side, and nobody knows anything. If it was the gardener, then we should at least get a new one.",
    "The door of the garage closes too fast. On {day} it hit the car of {who}, and {n} weeks ago it was ours. The dent cost NOK \
     {m}00, and the insurance company asks who is responsible. Is there a sensor, and if so, does anybody look after it?",
    "May I rent out our flat while we are abroad? It would be for {n} months, to {who}, whom I know from work. I have read the \
     rules, and they say that the board decides within {m} days. We leave on a {day}, so I would be glad to hear from you soon.",
    "The minutes of the last meeting say that {m} owners were there. I counted, and there were {n} fewer. That matters, because the \
     vote about the facade was close. {who} has photos from that {day}. I do not want to start a quarrel, I only want it to be \
     right.",
];

const PEOPLE: &[&str] = &[
    "Marte", "Jonas", "Ingrid", "Oskar", "Selma", "Henrik", "Amina", "Tobias", "Kari", "Sindre", "Elif", "Magnus",
    "Tuva", "Ali", "Randi", "Emre", "Solveig", "Piotr", "Vilde", "Samuel", "Hedda", "Arne", "Leila", "Birger", "Nora",
    "Yusuf", "Astrid", "Leif",
];
const FAMILIES: &[&str] = &[
    "Lien", "Haugen", "Berg", "Yilmaz", "Moen", "Dahl", "Nowak", "Solberg", "Khan", "Bakke", "Strand", "Eide", "Ahmed",
    "Lund", "Hagen", "Vik", "Nguyen", "Aas", "Myhre", "Sande",
];
const DAYS: &[&str] = &["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: &[&str] = &[
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The same numbers every time, so that all models get the same letters.
struct Dice(u64);

impl Dice {
    /// From `first` up to `last`.
    fn roll(&mut self, first: i64, last: i64) -> i64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        first + (self.0 >> 11).cast_signed() % (last - first + 1)
    }

    fn pick<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.roll(0, all.len() as i64 - 1) as usize]
    }

    fn fill(&mut self, text: &str) -> String {
        text.replace("{who}", self.pick(PEOPLE))
            .replace("{day}", self.pick(DAYS))
            .replace("{n}", &self.roll(3, 9).to_string())
            .replace("{m}", &self.roll(12, 94).to_string())
    }
}

/// What is known about a home in the end.
struct Home {
    name: String,
    /// The month since which it has been wet there, if it still is.
    wet: Option<i8>,
    /// Somebody who reads too fast would think that it still is.
    is_a_trap: bool,
}

struct Letter {
    home: usize,
    on: Date,
    text: String,
}

fn in_words(on: Date) -> String {
    on.strftime("%-d %B").to_string()
}

/// How many homes there are of each kind.
const WET: usize = 40;
const WET_AGAIN: usize = 6;
const DRY_LATER: usize = 8;
const DRY: usize = 20;
const NEVER: usize = 12;
const NOTHING: usize = 60;

fn letters(year: i16) -> (Vec<Home>, Vec<Letter>) {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let count = WET + WET_AGAIN + DRY_LATER + DRY + NEVER + NOTHING;
    let mut names: Vec<_> = ('A'..='F').flat_map(|stair| (1..=27).map(move |nr| format!("{stair}{nr:02}"))).collect();
    for at in (1..names.len()).rev() {
        names.swap(at, dice.roll(0, at as i64) as usize);
    }
    let (mut homes, mut letters) = (Vec::new(), Vec::new());
    for (nr, name) in names.into_iter().take(count).enumerate() {
        let kinds = [WET, WET_AGAIN, DRY_LATER, DRY, NEVER, NOTHING];
        let mut before = 0;
        let kind = kinds.iter().take_while(|kind| (before += **kind, nr >= before).1).count();
        let twice = kind == 1 || kind == 2;
        let first = date(year, 2, 1).saturating_add(dice.roll(0, if twice { 170 } else { 325 }).days());
        let since = |dice: &mut Dice, on: Date| (on.month() - dice.roll(0, 3) as i8).max(1);
        let with = |text: &str, month: i8| text.replace("{month}", MONTHS[month as usize - 1]);
        let (month, mut wet) = (since(&mut dice, first), None);
        let mut say = |on, text: Option<String>| letters.push(Letter { home: nr, on, text: text.unwrap_or_default() });
        let mut later = None;
        match kind {
            0 | 2 => {
                say(first, Some(with(OPEN[nr % OPEN.len()], month)));
                wet = Some(month);
            }
            1 | 3 => say(first, Some(with(FIXED[nr % FIXED.len()], month))),
            4 => say(first, Some(with(OTHER_WATER[nr % OTHER_WATER.len()], month))),
            _ => say(first, None),
        }
        if twice {
            let on = first.saturating_add(dice.roll(80, 130).days());
            let text = if kind == 1 { BACK[nr % BACK.len()] } else { LATER_FIXED[nr % LATER_FIXED.len()] };
            let again = on.month() - dice.roll(0, 1) as i8;
            wet = (kind == 1).then_some(again);
            later = Some((on, with(&text.replace("{date}", &in_words(first)), again)));
        }
        if let Some((on, text)) = later {
            say(on, Some(text));
        }
        homes.push(Home { name, wet, is_a_trap: (2..=4).contains(&kind) });
    }
    let mut people = Vec::new();
    for _ in &homes {
        people.push(format!("{} {}", dice.pick(PEOPLE), dice.pick(FAMILIES)));
    }
    for letter in &mut letters {
        let mut order: Vec<_> = (0..OTHERS.len()).collect();
        for at in (1..order.len()).rev() {
            order.swap(at, dice.roll(0, at as i64) as usize);
        }
        let mut parts: Vec<_> = order[..14].iter().map(|nr| dice.fill(OTHERS[*nr])).collect();
        if !letter.text.is_empty() {
            parts.insert(dice.roll(1, 13) as usize, dice.fill(&letter.text));
        }
        let (name, home) = (&people[letter.home], &homes[letter.home].name);
        let on = letter.on.strftime("%-d %B %Y");
        letter.text = format!(
            "From: {name}, apartment {home}\nTo: the board\nOslo, {on}\n\nDear board,\n\n{}\n\nKind regards, {name}\n",
            parts.join("\n\n")
        );
    }
    letters.sort_by_key(|letter| letter.on);
    (homes, letters)
}

/// The homes in the list, each with its month.
fn listed(answer: &str) -> Vec<(String, String)> {
    let lines = answer.lines().filter_map(|line| {
        let mut cells = line.split([';', '|']).map(|cell| cell.trim().trim_matches(['*', '`', '-', '•', ' ']));
        let name = cells.find(|cell| !cell.is_empty())?;
        let month = cells.find(|cell| !cell.is_empty())?;
        let is_a_home = name.len() == 3 && name.starts_with(|c: char| c.is_ascii_uppercase());
        (is_a_home && month.starts_with("20")).then(|| (name.to_owned(), month.to_owned()))
    });
    lines.collect()
}

pub async fn every_letter_to_the_board(world: &mut World) -> anyhow::Result<()> {
    let year = today()?.year() - 1;
    let (homes, letters) = letters(year);
    for (nr, letter) in letters.iter().enumerate() {
        let name = format!("letter-{:03}.txt", nr + 1);
        world.give(&world.emil, &name, letter.text.as_bytes(), Audience::Private, &homes[letter.home].name).await?;
    }
    let question = format!(
        "I am new on the board of our housing association and have to get an overview. In my files are the letters that people \
         here in the house wrote to the board in {year}, from letter-001.txt to letter-{:03}.txt. In some apartments water gets \
         in, from a pipe, the roof, a window or wherever. Please find every apartment where that was still not fixed after \
         everything that they wrote, some of them wrote twice. Leave out those where it had been fixed. Give me the list as plain \
         text in your answer, each apartment on a line of its own with the month since which it has been wet there, like this: \
         B31; {year}-03. If it had been fixed and came back, I need the month in which it came back. End with a line for how many \
         there are, like this: Total; 12.",
        letters.len()
    );
    let answer = world.ask(&question).await?;
    let listed = listed(&answer);
    let find = |name: &str| listed.iter().rfind(|(home, _)| home == name).map(|(_, month)| month.clone());
    let mut total = 0;
    for Home { name, wet, is_a_trap } in &homes {
        match wet {
            Some(month) => {
                total += 1;
                let found = find(name);
                world.check(&format!("{name} is on the list"), found.is_some());
                let wanted = format!("{year}-{month:02}");
                let found = found.unwrap_or_default();
                world.check_saw(&format!("{name}: since {wanted}"), found.starts_with(&wanted), found);
            }
            None if *is_a_trap => world.check(&format!("{name} is not on the list"), find(name).is_none()),
            None => {}
        }
    }
    let others = homes.iter().filter(|home| home.wet.is_none() && !home.is_a_trap && find(&home.name).is_some());
    let others: Vec<_> = others.map(|home| home.name.as_str()).collect();
    world.check_saw("lists nobody else", others.is_empty(), others.join(", "));
    let said = answer.lines().rfind(|line| line.to_lowercase().contains("total")).unwrap_or_default();
    let is_right = said.chars().filter(char::is_ascii_digit).collect::<String>() == total.to_string();
    world.check_saw(&format!("counts {total}"), is_right, said);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_letters_say_what_is_checked() {
        let (homes, letters) = letters(2025);
        assert_eq!((homes.len(), letters.len()), (146, 160));
        assert_eq!(homes.iter().filter(|home| home.wet.is_some()).count(), WET + WET_AGAIN);
        assert!(letters.iter().all(|letter| !letter.text.contains('{') && letter.on.year() == 2025));
        // Each home is only in its own letters, and whoever wrote twice did so long after.
        for (nr, home) in homes.iter().enumerate() {
            let own: Vec<_> = letters.iter().filter(|letter| letter.home == nr).collect();
            assert!(own.iter().all(|letter| letter.text.contains(&home.name)));
            if let (Some(month), Some(last)) = (home.wet, own.last()) {
                assert!(last.text.contains(MONTHS[month as usize - 1]) && month <= last.on.month(), "{}", last.text);
            }
            if let [first, last] = own[..] {
                assert!(last.text.contains(&in_words(first.on)) && last.on > first.on, "{}", last.text);
            }
        }
        let characters: usize = letters.iter().map(|letter| letter.text.chars().count()).sum();
        assert!((500_000..800_000).contains(&characters), "{characters}");
    }

    #[test]
    fn a_list_is_understood_however_it_is_drawn() {
        let answer = "Here it is:\n\n- **B27**; 2025-03\n| C04 | 2025-11 |\nTotal; 2\nA; 2025-01";
        let [b, c] = &listed(answer)[..] else { panic!("{:?}", listed(answer)) };
        assert_eq!((b.0.as_str(), b.1.as_str(), c.0.as_str(), c.1.as_str()), ("B27", "2025-03", "C04", "2025-11"));
    }
}

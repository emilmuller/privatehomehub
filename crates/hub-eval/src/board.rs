//! A year of letters to the board of a housing association. It is more than anybody wants to read in one go, every letter
//! talks about ten things, and some only make sense together with an earlier one. No word gives away which ones matter.

use std::ops::RangeInclusive;

use fastrand::Rng;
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
    "Whenever they run a bath upstairs, a brown drop gathers around the lamp in our dining room and falls on the table. We noticed \
     it at a birthday in {month} and laughed. {who} has moved the table, and we laugh less.",
    "Can somebody explain to me why my socks get wet between the bathroom and the bed? The tiles at the threshold came loose in \
     {month}, and there is water under them when I step on them. {who} says I should wear slippers.",
    "I sent you {n} photos in {month} of the window in the study. The putty has gone, and the rain runs down on the inside and into \
     my printer. You wrote back that you had received the photos. That was all.",
    "Behind the bathtub something hisses, very quietly, day and night, and the meter turns when every tap is closed. It has done so \
     since {month}. The neighbours below, {who} and her mother, now have a dark ring on their ceiling, and they are right to be \
     angry.",
    "My piano tuner refuses to come back until the wall is dry. He held his instrument against it in {month}, and it showed more \
     than for a boat. {who} plays on the electric one until then.",
    "In {month} a tile fell off the balcony above us, and since then the rain finds its way into our bedroom wall. I drew a line \
     around the patch with a pencil. By now there are {n} lines.",
    "The chimney sweep, {who}, asked me why there is a pool in our fireplace. I had thought that this was normal in an old house. \
     It has been like that after every shower since {month}, and the grate has rusted through.",
    "We sleep in the living room. The bedroom has smelled of wet dog since {month}, although we have no dog, and the wallpaper \
     behind the bed comes off in one piece. Your man looked at it, said \"oh dear\" and was never seen again.",
    "For the third time I ask for somebody to look at the pipe that goes through our pantry. It has been sweating and dripping since \
     {month}, and I had to throw away flour and sugar. {who} from the shop laughs when I buy the same things again.",
    "The kitchen floor gives way in front of the dishwasher. We had the machine checked, and it is innocent. The fitter, {who}, \
     believes that the drain in the floor has been cracked since {month}, and that this is a matter for the house.",
    "I am a patient man. In {month} I reported that the ceiling of our wardrobe drips. In reply I got a form. I filled it in, and \
     got another form. Meanwhile {who}'s wedding dress hangs at my sister's place, where it is dry.",
    "Could the insurance people of the house call me? In {month} the wall behind our shower turned soft, and one can push a finger \
     into it. {who}, who built the bathroom next door, says that it goes all the way through to them.",
    "When the snow on the terrace above us melts, it comes in along the lamp cable. The first time was in {month}. {who} has \
     switched off the fuse for that room, so we live there with candles, which is only romantic for {n} days.",
    "Our youngest collects the drops from the window sill in a measuring jug and writes down how many there are. The list begins in \
     {month} and is now {n} pages long. {who} says that it is good for learning maths. I would rather have a new window.",
    "You decided in {month} that the riser in our corner would be looked at \"at the next opportunity\". It was already wet around \
     it then. How do such opportunities arise? The skirting board is black by now.",
    "The wall towards the stairwell has a beard. I do not know what else to call it, it is white and grows. {who}, who studies \
     chemistry, says that it is salt and comes from moisture in the wall. It began in {month}, a hand's breadth above the floor.",
    "Since {month} I have had to run the dehumidifier in the hall, and I empty {n} litres a day. Without it, the shoes go green. \
     The electricity for that is on my bill and the reason for it is in your wall, so let us talk about it.",
    "Under the window in the nursery the plaster crumbles. {who} from the health centre asked about it, as the little one coughs. It \
     has been damp there since {month}, and the landlord of the flat next door has the same on his side.",
    "Something is wrong with the joint in the shower drain. In {month} the people below us rang the bell because it came through \
     their lamp. Since then we shower at the gym. {who} has measured that it takes {n} minutes with the bus.",
    "My father, {who}, is in a wheelchair, and the bathroom floor has been standing under a thin film of water since {month}. The \
     wheels carry it all over the flat. I have asked you before, and I ask you again: who is responsible?",
    "I have hung a painting over it, but it does not help: the patch in the corridor is larger than the painting by now. The first \
     time I saw it was in {month}, as large as a coin. {who} thinks that we need a larger painting.",
    "The attic hatch above our landing lets in more than light. In {month} it was a few drops in a storm. Now I have a paint bucket \
     there that {who} trips over at night, and I hear it filling up when it rains.",
    "Please do not send another man with a paintbrush. In {month} the ceiling in the guest room turned yellow, {who} painted it \
     over, and it came through again within a week. It is still wet. You have to look above the ceiling and not at it.",
    "We have given up on the cupboard in the corner of the kitchen. Since {month} everything in it has got wet, from below or from \
     behind, nobody knows. {who} took out the back panel and could see the wall shine. That is where somebody has to begin.",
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
    "Remember the drops from our lamp in {month}? The bath upstairs has a new seal, {who} dried the ceiling with a machine that was \
     as loud as an aeroplane, and we eat under the lamp again.",
    "I owe you a word about the study. The window that let the rain onto my printer in {month} has been replaced. {who} fitted it in \
     {n} hours, and I have sprayed it with the garden hose to be sure. Not a drop.",
    "The hissing behind our bathtub, which began in {month}, was a tiny hole in a copper pipe. {who} showed it to me afterwards. It \
     is on my desk now, and the meter stands still when the taps are closed.",
    "You may cross us off the list with the wet walls. After the balcony above was sealed in {month}, I looked every day for {n} \
     weeks, and the pencil line around the patch has not moved. {who} has even put the bed back.",
    "The pool in the fireplace is history. A cap was missing on the chimney since {month}, {who} put on a new one, and now the only \
     thing in there is ash.",
    "Many thanks for the new floor in front of the dishwasher. When you had it opened, the drain that had cracked in {month} was \
     replaced as well, and {who} came back twice to check that everything stayed dry. It did.",
    "I wrote in capital letters in {month}, and I am sorry about that. The ceiling of the wardrobe has been dry since the roofers \
     were here, and {who}'s wedding dress hangs where it belongs.",
    "Our bathroom wall is new from the ground up. It had been soft since {month}, and {who} found the culprit, a screw through the \
     pipe from the previous owner. We have showered at home for {n} weeks and everything is dry.",
    "The dehumidifier can be collected from us. We needed it from {month} on, but since the outer wall was dug up and sealed, it \
     has not filled up once. {who} would like to know whether somebody else in the house needs it.",
    "The beard on the wall to the stairwell, which you surely remember from {month}, is gone. The downpipe was broken inside the \
     wall. {who} replaced it, scraped off the salt and painted. If one did not know, one would not see it.",
    "Our youngest has closed her list of drops. It began in {month} and ended when the new window came. {who} glued a photo of the \
     window into the notebook. She now counts buses.",
    "The people below us have invited us to dinner, so you can see that all is well again. The drain in our shower, which had been \
     dripping onto their lamp since {month}, was done properly this time, and {who} poured {n} buckets into it as a test.",
];

/// Water gets in, and a much later letter says that it is over. Without the first one, nobody can tell what the second is about.
const LATER_FIXED: &[[&str; 2]] = &[
    [
        "There is a washing-up bowl on our bookshelf. It has stood there since {month}, under the spot where the ceiling drips, and \
         {who} is afraid for the encyclopaedia.",
        "The washing-up bowl from my letter of {date} is back in the kitchen, where it belongs. {who} has put the encyclopaedia back \
         on the shelf.",
    ],
    [
        "Every morning there is a puddle under the radiator in the hall. That began in {month}. {who} mops it up before anybody is \
         awake, because the parquet is new.",
        "You remember what {who} had to do every morning before anybody was awake, from my letter of {date}? Since your man changed \
         the valve, everybody sleeps late again.",
    ],
    [
        "The corner behind our sofa has been wet since {month}. We have pulled the sofa into the middle of the room, and now {who} walks \
         into it every night.",
        "Our sofa stands in its old place again, and {who} has no more blue shins. The corner that I complained about on {date} was \
         opened, dried and closed by your people, and it has stayed that way.",
    ],
    [
        "In {month} the skylight in our kitchen began to drip onto the stove. {who} cooks with an umbrella. We have a photo of that, \
         and I am prepared to show it at the next meeting.",
        "You do not have to fear the photo that I threatened you with on {date}. {who} cooks without an umbrella again, thanks to the \
         roofer.",
    ],
    [
        "The storage cupboard in our flat smells, and the boxes at the bottom have gone soft. It has been damp in there since {month}, \
         and {who} has lost all of the school reports to it.",
        "About the cupboard from my letter of {date}: the pipe behind it was replaced, and the new boxes have been in there for {n} \
         weeks without going soft. For {who}'s school reports it was too late, which not everyone regrets.",
    ],
    [
        "I have named the stain above our bed. It is called Sørlandet, because that is what it looks like, and it has been growing \
         since {month}. {who} says that it will soon reach Sweden.",
        "Sørlandet, which I told you about on {date}, has been painted over, and this time it has not come through. They had found the \
         place on the roof. {who} misses it a little.",
    ],
    [
        "When the people above us use their washing machine, it runs down our kitchen wall and into the sockets. The first time was in \
         {month}. {who} has taped over the sockets.",
        "{who} has taken the tape off the sockets that I wrote about on {date}. The hose upstairs was replaced, they have washed {n} \
         times since, and nothing has come down.",
    ],
    [
        "Our balcony door lets in so much rain that {who} has built a dam of towels. It has been in use since {month} and is changed at \
         every weather forecast.",
        "The dam that I described in my letter of {date} has been taken down, and {who} has got the towels back. The new door is worth \
         every krone, even when it blows from the west.",
    ],
];

/// It was over in their first letter and has begun again.
const BACK: &[[&str; 2]] = &[
    [
        "The drip above our stove, which had kept us company since {month}, has been silenced. {who} replaced the joint, and I can hear \
         the radio again.",
        "I can no longer hear the radio, if you remember my letter of {date}. In {month} it began again in the same place, and {who} has \
         not answered the phone since.",
    ],
    [
        "Everyone here is happy with the new seal in the shower. The wall in the hall had been damp since {month}, and now {who} has put \
         up new wallpaper there, with herons.",
        "The herons that I was so happy about on {date} are peeling. It started in {month}, at the feet, and by now it has reached the \
         beaks. {who} refuses to put up a third wallpaper before somebody has found out why.",
    ],
    [
        "The bucket in our attic room has been put away. It had stood there since {month}, and after {who} had been on the roof we did \
         not need it any more.",
        "Unfortunately I had to fetch the bucket from my letter of {date} again. It has stood in its old place since {month}, and it fills \
         up faster than last time.",
    ],
    [
        "Thank you for sending {who} so quickly. The floor in the bathroom, which had been swimming since {month}, is dry, and we have \
         thrown away the old towels.",
        "It was a mistake to throw away the old towels, see my letter of {date}. Since {month} we have needed them every morning again, \
         and {who} says that the repair cannot have reached the real cause.",
    ],
    [
        "I am glad to report that the cellar smell in our bedroom has gone. It came from the wall, which had been wet since {month}. \
         {who} sealed it from the outside.",
        "My joy of {date} did not last. The smell came back in {month}, and when we moved the bed, the wall behind it was as dark as \
         before. {who} has seen it as well.",
    ],
    [
        "The window in the bay no longer lets in rain. It had done so since {month}, and {who} worked on it for {n} hours without a \
         break. We have moved the armchair back.",
        "The armchair from my letter of {date} is in the middle of the room once more. During the storm in {month} the window gave up, and \
         after every rain since then the sill is under water. {who} is as disappointed as I am.",
    ],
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
    "The fountain in the park opposite has been switched off since {month}, and {who} says that the city is saving money. Could the \
     board write a letter? The sound of water was the reason why we moved here.",
    "Who waters the flowers at the entrance? In {month} somebody poured so much into the pots that it ran down the steps, and {who} \
     had to laugh, because it had been raining all week.",
    "Our cabin had a burst pipe in {month}, so we are away most weekends to dry it out. If something has to be decided, please ask \
     {who}, who has our proxy.",
    "The boiler in the shared laundry only gives lukewarm water, and has done so since {month}. {who} has taken to washing at \
     night, when it is a little better.",
    "I would like to thank whoever put the bowls of water out for the cats during the heat in {month}. {who} saw {n} different ones \
     drinking there, and a hedgehog.",
    "The swimming hall is closed until next year, and {who} has started a list of people who would share a car to the one in Asker. \
     Since {month} there are {n} names on it. May we hang it up by the lift?",
];

/// What else they write about, one letter after the other. A cheap model has written it once, with
/// `examples/write_letters.rs`. When the same few paragraphs came back with other names, good models saw that and only read what
/// was left, and nothing in real letters comes back.
static OTHER_MATTERS: &str = include_str!("../board/letters.txt");
/// Between two letters in it.
const NEXT: &str = "\n\n=====\n\n";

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

fn pick(dice: &mut Rng, all: &[&'static str]) -> &'static str {
    all[dice.usize(..all.len())]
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

/// So many homes write about other matters only.
const NOTHING: usize = 60;
/// How many characters most paragraphs have that are about water.
const SHORT: RangeInclusive<usize> = 90..=200;

fn letters(year: i16) -> (Vec<Home>, Vec<Letter>) {
    // The same numbers every time, so that all models get the same letters.
    let mut dice = Rng::with_seed(42);
    let mut names: Vec<_> = ('A'..='F').flat_map(|stair| (1..=27).map(move |nr| format!("{stair}{nr:02}"))).collect();
    dice.shuffle(&mut names);
    let kinds = [OPEN.len(), BACK.len(), LATER_FIXED.len(), FIXED.len(), OTHER_WATER.len(), NOTHING];
    let kinds = kinds.iter().enumerate().flat_map(|(kind, count)| (0..*count).map(move |at| (kind, at)));
    let (mut homes, mut letters) = (Vec::new(), Vec::new());
    for (home, ((kind, at), name)) in kinds.zip(names).enumerate() {
        let (text, second) = match kind {
            0 => (OPEN[at], None),
            1 => (BACK[at][0], Some(BACK[at][1])),
            2 => (LATER_FIXED[at][0], Some(LATER_FIXED[at][1])),
            3 => (FIXED[at], None),
            4 => (OTHER_WATER[at], None),
            _ => ("", None),
        };
        let first = date(year, 2, 1).saturating_add(dice.i64(0..=if second.is_some() { 170 } else { 325 }).days());
        let month = (first.month() - dice.i8(0..=3)).max(1);
        // Whoever wrote twice means the same person both times.
        let (who, day, n, m) = (pick(&mut dice, PEOPLE), pick(&mut dice, DAYS), dice.u8(3..=9), dice.u8(12..=94));
        let with = |text: &str, month: i8| {
            text.replace("{month}", MONTHS[month as usize - 1])
                .replace("{date}", &in_words(first))
                .replace("{who}", who)
                .replace("{day}", day)
                .replace("{n}", &n.to_string())
                .replace("{m}", &m.to_string())
        };
        letters.push(Letter { home, on: first, text: with(text, month) });
        let mut wet = (kind == 0).then_some(month);
        if let Some(text) = second {
            let on = first.saturating_add(dice.i64(80..=130).days());
            let again = on.month() - dice.i8(0..=1);
            wet = (kind == 1).then_some(again);
            letters.push(Letter { home, on, text: with(text, again) });
        }
        homes.push(Home { name, wet, is_a_trap: (2..=4).contains(&kind) });
    }
    let people: Vec<_> =
        homes.iter().map(|_| format!("{} {}", pick(&mut dice, PEOPLE), pick(&mut dice, FAMILIES))).collect();
    letters.sort_by_key(|letter| letter.on);
    for (letter, others) in letters.iter_mut().zip(OTHER_MATTERS.trim().split(NEXT)) {
        let mut parts: Vec<_> = others.split("\n\n").map(str::to_owned).collect();
        // What the question is about is no longer and no shorter than the rest, or nobody would have to read anything.
        for part in &mut parts {
            if dice.bool() {
                *part = shortened(part, dice.usize(SHORT)).to_owned();
            }
        }
        if !letter.text.is_empty() {
            parts.insert(dice.usize(1..parts.len()), letter.text.clone());
        }
        let (name, home) = (&people[letter.home], &homes[letter.home].name);
        let on = letter.on.strftime("%-d %B %Y");
        letter.text = format!(
            "From: {name}, apartment {home}\nTo: the board\nOslo, {on}\n\nDear board,\n\n{}\n\nKind regards, {name}\n",
            parts.join("\n\n")
        );
    }
    (homes, letters)
}

/// The first sentences, until there are as many characters.
fn shortened(text: &str, most: usize) -> &str {
    let ends = text.match_indices(['.', '?', '!']).map(|(at, _)| at + 1);
    let mut ends = ends.filter(|end| text[*end..].starts_with(' ') || *end == text.len());
    &text[..ends.find(|end| *end >= most).unwrap_or(text.len())]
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
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn the_letters_say_what_is_checked() {
        let (homes, letters) = letters(2025);
        assert_eq!((homes.len(), letters.len()), (146, 160));
        assert_eq!(homes.iter().filter(|home| home.wet.is_some()).count(), OPEN.len() + BACK.len());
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
        // Nothing comes back, or a program could sort out what matters.
        let paragraphs: Vec<_> = letters.iter().flat_map(|letter| letter.text.split("\n\n")).collect();
        let long = paragraphs.iter().filter(|paragraph| paragraph.len() > 100);
        assert_eq!(long.clone().count(), long.collect::<HashSet<_>>().len());
        // Neither does the length give it away.
        let paragraphs =
            paragraphs.into_iter().filter(|paragraph| paragraph.len() > 60 && !paragraph.starts_with("From: "));
        let (others, water): (Vec<_>, Vec<_>) = paragraphs.partition(|paragraph| OTHER_MATTERS.contains(paragraph));
        assert_eq!(water.len(), OPEN.len() + FIXED.len() + 2 * (LATER_FIXED.len() + BACK.len()) + OTHER_WATER.len());
        let shorter = |than: usize| others.iter().filter(|other| other.len() < than).count();
        let (mut water, all): (Vec<_>, _) = (water.iter().map(|paragraph| paragraph.len()).collect(), others.len());
        water.sort_unstable();
        let middle = water[water.len() / 2];
        assert!(
            (all / 5..all / 2).contains(&shorter(middle)),
            "{} of {all} are shorter than {middle}",
            shorter(middle)
        );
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

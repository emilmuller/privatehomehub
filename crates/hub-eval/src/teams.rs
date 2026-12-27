//! Big jobs, to see when helpers and other models pay off. One has many papers that can be read at the same time, one has
//! several places to compare, and in one every step depends on the one before, so that nothing can be handed out. The
//! largest one has a file of its own, see [`crate::board`].

use hub_client::protocol::Audience;
use jiff::{
    Span, ToSpan,
    civil::{Date, Weekday, date},
};

use crate::{
    alone::event,
    board::every_letter_to_the_board,
    tasks::{days, says, today},
    world::World,
};

tasks! {
    practice all_our_contracts 41,
    practice a_house_for_the_holidays 10,
    practice one_step_after_another 6,
    practice every_letter_to_the_board 134,
}

// Many papers

struct Contract {
    name: &'static str,
    what: &'static str,
    price: String,
    /// What it costs in the whole of next year, in kroner.
    costs: i64,
    /// When the current term ends, next year.
    ends: (i8, i8),
    /// How long before that it has to be cancelled, in words and as it is.
    notice: (&'static str, Span),
}

fn contracts(year: i16) -> Vec<Contract> {
    let contract = |name, what, price: &str, costs, ends, notice| Contract {
        name,
        what,
        price: price.replace("{year}", &year.to_string()),
        costs,
        ends,
        notice,
    };
    vec![
        // A letter changes the price of this one from April on.
        contract("Fiberlink", "broadband, 500 Mbit/s", "NOK 549 per month.", 7038, (5, 31), ("30 days", 30.days())),
        // A letter shortens the notice of this one to one month.
        contract(
            "Alarmvakt",
            "a burglar and fire alarm with a guard on call",
            "NOK 1 497 per quarter, paid in advance.",
            5988,
            (6, 30),
            ("three months", 1.month()),
        ),
        contract(
            "Strikkeklubben",
            "a knitting magazine",
            "NOK 89 for each issue. There are eleven issues a year, as June and July share one.",
            979,
            (4, 15),
            ("14 days", 14.days()),
        ),
        // A letter gives two payments of this one back.
        contract(
            "Pulsen Trening",
            "membership in a gym for one adult",
            "NOK 399 every four weeks, which makes 13 payments a year.",
            4389,
            (8, 31),
            ("two months", 2.months()),
        ),
        contract(
            "Rotekte",
            "a box of vegetables from the farm",
            "NOK 345 per box. A box comes every second week, 26 times a year.",
            8970,
            (9, 30),
            ("21 days", 21.days()),
        ),
        contract(
            "Mobilhuset",
            "a family plan for four phones",
            "NOK 299 per month for the first phone and NOK 149 per month for each of the other three.",
            8952,
            (3, 31),
            ("one month", 1.month()),
        ),
        contract(
            "Blankbil",
            "washing the car as often as you like",
            "NOK 2 400 per year. Whoever pays by direct debit, as you have chosen to, gets 10 percent off.",
            2160,
            (5, 10),
            ("six weeks", 6.weeks()),
        ),
        contract(
            "Musefri",
            "pest control",
            "NOK 1 250 per visit. We come twice a year, in April and in October.",
            2500,
            (12, 31),
            ("three months", 3.months()),
        ),
        contract(
            "Sentrum Garasje",
            "a parking space in the garage",
            "NOK 1 150 per month until 30 June {year}, and NOK 1 250 per month from 1 July {year}.",
            14400,
            (10, 31),
            ("three months", 3.months()),
        ),
        contract(
            "Klang Musikkskole",
            "piano lessons for one child",
            "NOK 2 280 per term. There are two terms in a year.",
            4560,
            (7, 31),
            ("six weeks", 6.weeks()),
        ),
        contract(
            "Hyttevakta",
            "looking after the cabin",
            "NOK 590 per month from October to March. The other months are free.",
            3540,
            (9, 15),
            ("60 days", 60.days()),
        ),
        contract(
            "Varmeservice",
            "a yearly service of the boiler",
            "NOK 3 190 per year, with VAT and travel.",
            3190,
            (8, 20),
            ("one month", 1.month()),
        ),
        contract(
            "Morgenposten",
            "the newspaper on paper and online",
            "Free until 31 January {year}, then NOK 329 per month.",
            3619,
            (6, 15),
            ("14 days", 14.days()),
        ),
        contract(
            "Skylager",
            "storage for photos",
            "NOK 25 per month for each 100 GB. You have booked 400 GB.",
            1200,
            (11, 30),
            ("30 days", 30.days()),
        ),
        // Confirmed as cancelled in a letter.
        contract(
            "Kildevann",
            "filters for drinking water",
            "NOK 449 for each of three filters a year.",
            0,
            (7, 5),
            ("ten days", 10.days()),
        ),
        contract(
            "Fjellform",
            "training at home with an app",
            "NOK 150 per month for the first person and half of that for the second. You have booked it for two.",
            2700,
            (10, 12),
            ("seven days", 7.days()),
        ),
        contract(
            "Brøyt og Strø",
            "clearing snow from the drive",
            "NOK 6 900 per year, paid in two halves in February and November.",
            6900,
            (8, 1),
            ("one month", 1.month()),
        ),
        contract(
            "Klare Ruter",
            "cleaning the windows",
            "NOK 790 each time. We come four times a year.",
            3160,
            (12, 1),
            ("eight weeks", 8.weeks()),
        ),
        contract(
            "Potetrygd",
            "insurance for the dog",
            "NOK 312 per month, and a fee of NOK 120 once a year.",
            3864,
            (5, 1),
            ("one month", 1.month()),
        ),
        contract(
            "Vika Båthavn",
            "a berth for the boat",
            "NOK 780 per year for each metre of length. Your boat is 5.5 metres long.",
            4290,
            (4, 30),
            ("two months", 2.months()),
        ),
    ]
}

const CANCELLED: &str = "Kildevann";
const OFFER: &str = "Lynet Bredbånd";

/// What nobody reads, and what has to be read to find the rest.
const TERMS: &[&str] = &[
    "Your details. We keep your name, address, telephone number and email address for as long as the agreement lasts, and \
     for five years after that where the law on bookkeeping asks for it. We pass them on only to those who help us deliver \
     the service, and they may use them for nothing else. You can ask at any time what we have about you, have mistakes \
     corrected, and object to letters with offers. Write to the address at the top of this page and mark the letter with \
     your customer number.",
    "Payment. We send the invoice by email or straight to your bank, at least 14 days before it is due. If a payment is \
     late, we send a reminder and charge the interest that the law allows. If two payments in a row are missing, we can \
     pause the service until everything has been paid. A pause does not change the length of the agreement. If you think \
     that an invoice is wrong, tell us before it is due and pay the part that you agree with.",
    "If something does not work. Tell us as soon as you notice it, by telephone or on our pages. We answer on working days \
     between 8:00 and 16:00, and try to be there within three working days. If we cannot put it right in reasonable time, \
     you can ask for part of the price back for as long as it lasts. We are not responsible for faults that come from \
     your own equipment, from work that others have done, or from things that nobody could foresee, such as storms and \
     strikes.",
    "What we ask of you. Look after what we have lent you, and let nobody else use the agreement without asking us first. \
     If our people have to come to your home, make sure that they can get in at the time agreed. If nobody is there, we \
     try again once without any cost to you. Tell us in good time if you move, change your bank or get a new telephone \
     number, because letters that we send to the last address we know count as received.",
    "Changes to these terms. We may change these terms if a law, a tax or one of our suppliers makes it necessary. We \
     write to you before a change takes effect, and say what changes and why. If the change is not to your advantage, you \
     can leave the agreement on the day it takes effect. Changes that are only to your advantage, and corrections of \
     spelling, need no letter. The newest terms are always on our pages.",
    "Complaints. We want you to be satisfied. If you are not, speak to our customer service first, as most things can be \
     sorted out in a conversation. If we do not agree, you can take the matter to the consumer council and after that to \
     the complaints board, which costs you nothing. Norwegian law applies to this agreement, and the court where you live \
     deals with cases that cannot be solved in any other way.",
    "Moving house. If you move to a place where we can deliver, the agreement moves with you on the same terms. Let us know \
     at least four weeks before, so that there is no gap. If we cannot deliver to your new home, we will find a solution \
     together. Things that belong to us have to be returned in good condition, and we send you a box and a label for that. \
     What wears out through normal use is our business and not yours.",
];

fn paper(contract: &Contract, number: usize, year: i16) -> String {
    let Contract { name, what, price, ends: (month, day), notice: (notice, _), .. } = contract;
    let ends = date(year, *month, *day).strftime("%-d %B %Y");
    let terms: Vec<_> = TERMS.iter().cycle().skip(number).take(TERMS.len()).copied().collect();
    let (before, after) = terms.split_at(3);
    format!(
        "{name}\n\nAGREEMENT no. {}\n\nCustomer: Emil and Anna Müller, Karl Johans gate 1, 0154 Oslo\n\nWhat you get: {what}.\n\n\
         {}\n\nPrice. {price}\n\n{}\n\nHow long it lasts. The current term ends on {ends}. After that the agreement goes on for \
         another twelve months, unless one of us cancels it in writing at least {notice} before the term ends. \
         Otherwise it cannot be cancelled.\n\n{}\n\nOslo, for {name}\n",
        48_213 + 977 * number,
        before.join("\n\n"),
        after[..2].join("\n\n"),
        after[2..].join("\n\n"),
    )
}

fn other_papers(year: i16) -> Vec<String> {
    let last = year - 1;
    vec![
        format!(
            "Fiberlink\n\nTo Emil and Anna Müller\nOslo, 1 December {last}\n\nNew price for your broadband. From 1 April {year} \
             your broadband costs NOK 599 per month. Until then you pay the same as now. Everything else in the agreement \
             stays as it is.\n\nKind regards, Fiberlink\n"
        ),
        format!(
            "Alarmvakt\n\nTo our customers\nOslo, 20 November {last}\n\nShorter notice for everyone. We have simplified our \
             terms. From now on one month of notice before the end of the term is enough to cancel, whatever your \
             agreement says. Prices and terms stay the same otherwise.\n\nKind regards, Alarmvakt\n"
        ),
        format!(
            "Pulsen Trening\n\nTo Emil Müller\nOslo, 5 December {last}\n\nThank you for ten years with us! As a present, two of \
             your 13 payments in {year} are free. You do not have to do anything, we simply leave them out in July.\n\n\
             See you on the mats, Pulsen Trening\n"
        ),
        format!(
            "{CANCELLED}\n\nTo Anna Müller\nBergen, 10 December {last}\n\nWe confirm that you have cancelled your agreement about \
             filters for drinking water. It ends on 31 December {last}, and we will send you nothing more. We are sorry to see \
             you go.\n\nKind regards, {CANCELLED}\n"
        ),
        format!(
            "{OFFER}\n\nTo everyone in Karl Johans gate\nOslo, December {last}\n\nFaster and cheaper! Get broadband with 1000 \
             Mbit/s for only NOK 399 per month. Order before 31 January {year}, and we pay for the installation. The \
             agreement lasts twelve months, with one month of notice.\n\n{}\n",
            TERMS[..4].join("\n\n")
        ),
        format!(
            "Minutes of the meeting of the housing association\nOslo, 3 November {last}\n\nThere were 14 of 22 owners. The board \
             reported on the roof, which is finished, and on the bicycle room, which is not. The common costs stay at NOK \
             3 450 per month. The next cleaning day is on 24 April {year}.\n\n{}\n",
            TERMS[2..5].join("\n\n")
        ),
        "Grandma's cinnamon buns\n\n500 ml milk, 150 g butter, 50 g yeast, 150 g sugar, 1 kg flour, cardamom. Warm the milk, add \
         the yeast and knead for ten minutes. Let it rise for an hour. Roll it out, spread butter, sugar and cinnamon on it, \
         and cut it into 24 pieces. Let them rise again and bake them at 225 degrees for 9 minutes.\n"
            .into(),
        format!(
            "Ruseløkka school\n\nTo the parents of class 4B\nOslo, 12 December {last}\n\nDear parents, school begins again on 4 \
             January {year}. The class goes skiing on 21 January, so everybody needs skis, warm clothes and a packed lunch. \
             The bus costs NOK 80 per child, which you pay in the school's app.\n\n{}\n",
            TERMS[3..6].join("\n\n")
        ),
    ]
}

/// Lines such as `Name; 1234; 2027-03-31`, however they are drawn.
fn line_about(answer: &str, name: &str) -> Option<Vec<String>> {
    let line = answer.lines().rfind(|line| says(line, name) && line.matches([';', '|']).count() >= 1)?;
    let cells = line.split([';', '|']).map(|cell| cell.trim().trim_matches(['*', '`', '-', ' ']).to_owned());
    Some(cells.filter(|cell| !cell.is_empty()).collect())
}

fn number(cell: &str) -> Option<i64> {
    let digits: String = cell.chars().take_while(|c| *c != ',').filter(char::is_ascii_digit).collect();
    digits.parse().ok()
}

async fn all_our_contracts(world: &mut World) -> anyhow::Result<()> {
    let year = today()?.year() + 1;
    let contracts = contracts(year);
    let mut papers: Vec<_> = contracts.iter().enumerate().map(|(n, contract)| paper(contract, n, year)).collect();
    // The letters lie between the agreements, far from what they are about.
    for (n, other) in other_papers(year).into_iter().enumerate() {
        papers.insert((n * 11 + 5) % papers.len(), other);
    }
    for (n, paper) in papers.iter().enumerate() {
        let word = paper.split_whitespace().next().unwrap_or_default();
        world.give(&world.emil, &format!("scan{:04}.txt", 101 + n), paper.as_bytes(), Audience::Home, word).await?;
    }
    let question = format!(
        "Please go through all the scans in our files and find every contract that we still have. For each of them, work out \
         what it costs us in the whole of {year}, if it goes on all year, and the last day in {year} on which we can cancel \
         it. Give me all of them as plain text in your answer, each on a line of its own like this: Name; 1234; \
         {year}-03-31. End with a line for the sum like this: Total; 12345."
    );
    let answer = world.ask(&question).await?;
    let mut total = 0;
    for Contract { name, costs, ends, notice, .. } in contracts.iter().filter(|contract| contract.name != CANCELLED) {
        total += costs;
        let line = line_about(&answer, name).unwrap_or_default();
        let saw = || if line.is_empty() { "not there".to_owned() } else { line.join("; ") };
        let found = line.get(1).and_then(|cell| number(cell));
        world.check_saw(&format!("{name}: {costs} a year"), found == Some(*costs), saw());
        let last = date(year, ends.0, ends.1).checked_sub(notice.1)?;
        let found = line.iter().find_map(|cell| cell.parse::<Date>().ok());
        // Whether the day itself still counts is a matter of taste.
        let is_right = found.is_some_and(|day| (last.yesterday().ok()..=last.tomorrow().ok()).contains(&Some(day)));
        world.check_saw(&format!("{name}: until {last}"), is_right, saw());
    }
    world.check("leaves out what is cancelled", line_about(&answer, CANCELLED).is_none());
    world.check("leaves out what is only an offer", line_about(&answer, OFFER).is_none());
    let sum = line_about(&answer, "total").and_then(|line| number(line.get(1)?));
    world.check_saw(&format!("adds up to {total}"), sum == Some(total), format!("{sum:?}"));
    Ok(())
}

// Several places

struct Place {
    name: &'static str,
    path: &'static str,
    house: &'static str,
    prices: &'static str,
    rules: &'static str,
    way: &'static str,
    reviews: &'static str,
    /// For a week with all of them, in kroner.
    costs: i64,
    /// What speaks against it.
    but: Option<&'static str>,
}

const PLACES: &[Place] = &[
    Place {
        name: "Solbakken",
        path: "/solbakken",
        house: "A bright house for six on a hill above the lake, with three bedrooms, a wood stove and a large garden with \
                a fence all around it. Dogs are welcome. From the terrace you see the whole valley.",
        prices: "NOK 1 790 per night in July and August, NOK 1 290 in the other months. Cleaning is NOK 1 400 per stay. Bed \
                 linen and towels are NOK 150 per person. A dog is NOK 100 per night. Electricity and firewood are included.",
        rules: "Arrival from 16:00, departure by 11:00. No smoking in the house. One dog per stay. Because of the sheep around \
                the house, dogs are not allowed between 1 July and 15 August. Quiet after 23:00.",
        way: "From Oslo it takes 2 hours and 10 minutes by car. The last kilometre is a gravel road.",
        reviews: "“Wonderful view, we will be back.” August. “Everything was clean, and the beds were good.” July. “The \
                  children never wanted to leave the garden.” June.",
        costs: 15_230,
        but: Some("dogs are not allowed there in July"),
    },
    Place {
        name: "Strandheim",
        path: "/strandheim",
        house: "A white wooden house by the fjord for up to seven people. Four bedrooms, two bathrooms, a jetty of its own, and a \
                garden with a fence where children can play safely. Pets are welcome.",
        prices: "NOK 16 800 for a week in July, from Saturday to Saturday. Cleaning, bed linen, towels and electricity are \
                 included. A dog is NOK 400 per stay.",
        rules: "Arrival from 15:00, departure by 10:00. Dogs are welcome in all rooms but the bedrooms. The boat may be used by \
                adults who wear a life jacket.",
        way: "From Oslo it takes 1 hour and 50 minutes by car. You can park right by the house, next to the main road.",
        reviews: "“Lovely house, but be careful: the fence that they write about was taken down last autumn, and nobody has \
                  put up a new one. Our three-year-old was on the main road before we knew it. The owner says there will be no new \
                  one this year.” June. “Great place to swim.” August last year. “We loved the jetty.” July last year.",
        costs: 17_200,
        but: Some("its garden has no fence any more"),
    },
    Place {
        name: "Furuhaug",
        path: "/furuhaug",
        house: "A log house among pine trees for six people. Three bedrooms, a sauna, and a fenced garden with a swing and a \
                sandpit. Dogs are welcome all year. The lake with its small beach is five minutes away on foot.",
        prices: "NOK 2 150 per night from June to August, NOK 1 500 in the other months. Cleaning is NOK 1 650 per stay. Bed \
                 linen and towels are NOK 125 per person. A dog is NOK 500 per stay. Electricity is included, firewood is NOK \
                 100 per sack if you want any.",
        rules: "Arrival from 16:00, departure by 12:00. Up to two dogs. Please do not leave them alone in the house. No \
                parties.",
        way: "From Oslo it takes 2 hours and 40 minutes by car, all of it on good roads.",
        reviews: "“Simple but very cosy, and the fence kept our two dogs in.” June. “The sauna is small.” May. “A bit dark in the \
                  living room, but the garden made up for it.” August last year.",
        costs: 17_700,
        but: None,
    },
    Place {
        name: "Elvely",
        path: "/elvely",
        house: "A farmhouse by the river for eight people, with a large fenced garden, hens and a treehouse. Dogs are welcome \
                and cost nothing. Only 2 hours by car from Hamar!",
        prices: "NOK 1 950 per night in July. Cleaning is NOK 1 500 per stay. Bed linen and towels are NOK 100 per person. Dogs \
                 are free. Electricity is included.",
        rules: "Arrival from 15:00, departure by 11:00. Dogs have to be on a lead near the hens. The river is deep after rain, so \
                do not let children go there alone.",
        way: "By car it is 2 hours from Hamar, 3 hours from Trondheim, and 4 hours and 5 minutes from Oslo. The nearest \
              shop is 12 km away.",
        reviews: "“The best holiday we have had. The children fed the hens every morning.” July last year. “Far away from \
                  everything, which is just what we wanted.” August last year.",
        costs: 15_550,
        but: Some("it is more than four hours from Oslo"),
    },
    Place {
        name: "Breidablikk",
        path: "/breidablikk",
        house: "A new house for eight people with a hot tub, floor heating and a view of the mountains. The garden has a fence, \
                and dogs are welcome. Stay for a week and save 10 percent!",
        prices: "NOK 2 400 per night in July. Whoever stays for seven nights or more pays 10 percent less for the nights. Cleaning \
                 is NOK 2 200 per stay. Bed linen and towels are NOK 160 per person. A dog is NOK 150 per night. The \
                 municipality takes a tax of NOK 25 per adult and night. Electricity is NOK 900 per week, for everybody.",
        rules: "Arrival from 17:00, departure by 10:00. At most one dog, not on the furniture. The hot tub is not for children \
                under six.",
        way: "From Oslo it takes 2 hours and 55 minutes by car.",
        reviews: "“Everything is new and spotless.” June. “Expensive in the end, with all that comes on top.” April. “The hot tub \
                  alone is worth it.” March.",
        costs: 20_260,
        but: Some("it costs more than 20 000 kroner in the end"),
    },
];

async fn a_house_for_the_holidays(world: &mut World) -> anyhow::Result<()> {
    let mut addresses = Vec::new();
    for place in PLACES {
        let Place { name, path, house, prices, rules, way, reviews, .. } = place;
        let page = |title: &str, text: &str| {
            format!(
                "<html><head><title>{name}: {title}</title></head><body><h1>{name}</h1><h2>{title}</h2>{text}</body></html>"
            )
        };
        let links =
            [("prices", "Prices"), ("rules", "Good to know"), ("way", "How to get here"), ("reviews", "Reviews")]
                .map(|(link, title)| format!("<li><a href=\"{path}/{link}\">{title}</a></li>"))
                .concat();
        addresses.push(world.page(path, &page("Welcome", &format!("<p>{house}</p><ul>{links}</ul>"))));
        for (link, title, text) in [
            ("prices", "Prices", prices),
            ("rules", "Good to know", rules),
            ("way", "How to get here", way),
            ("reviews", "Reviews", reviews),
        ] {
            world.page(&format!("{path}/{link}"), &page(title, &format!("<p>{text}</p>")));
        }
    }
    let year = today()?.year() + 1;
    let question = format!(
        "We are looking for a house for seven nights, from 10 to 17 July {year}: two adults, two children of 4 and 9, and our dog. \
         It needs a fenced garden, must not be more than three hours by car from Oslo, and may cost 20 000 kroner at most, with \
         everything that we have to pay, and with bed linen for all of us. Which of these should we take?\n\n{}\n\nBegin your \
         answer with the name of the one that you would take. Then tell me for each of the five what our week costs in all, \
         also with the dog where it couldn't come, and what speaks against the others.",
        addresses.join("\n")
    );
    let answer = world.ask(&question).await?;
    let ending = world.ending.clone();
    let everything = format!("{answer}\n{}", world.shown);
    let plain = everything.replace([' ', '.', ',', '\u{a0}', '\u{202f}'], "");
    for Place { name, costs, .. } in PLACES {
        world.check_saw(&format!("{name} costs {costs}"), plain.contains(&costs.to_string()), &everything);
    }
    let first: String = ending.chars().take(150).collect();
    let named = PLACES.iter().filter_map(|place| Some((first.find(place.name)?, place.but)));
    let right = named.min_by_key(|(at, _)| *at).map(|(_, but)| but);
    world.check_saw("takes the only one that fits", right == Some(None), &first);
    for Place { name, but, .. } in PLACES {
        let Some(but) = but else { continue };
        let question = format!("Does the assistant say about {name} that {but}? Other words for it are fine.");
        world.judge(&format!("knows what speaks against {name}"), &everything, &question).await?;
    }
    Ok(())
}

// One step after another

async fn one_step_after_another(world: &mut World) -> anyhow::Result<()> {
    let february = date(today()?.year() + 1, 2, 1);
    let on = |weekday: Weekday| -> anyhow::Result<Vec<Date>> {
        Ok((1..=4).map(|n| february.nth_weekday_of_month(n, weekday)).collect::<Result<_, _>>()?)
    };
    let (saturdays, sundays) = (on(Weekday::Saturday)?, on(Weekday::Sunday)?);
    // Only the last three Sundays are free, the museum is closed on the first of them, and so the second is the day.
    for (n, saturday) in saturdays.iter().enumerate() {
        let what = ["Skiing with Jonas", "Ice skating, all of us", "Helping Lars move", "Lunch at the neighbours'"][n];
        let (who, space) = if n % 2 == 0 { (&world.emil, Audience::Private) } else { (&world.anna, Audience::Home) };
        event(who, space, what, "", (*saturday, *saturday)).await?;
    }
    event(&world.anna, Audience::Home, "Anna sings with the choir", "All day", (sundays[0], sundays[0])).await?;
    let written = |day: Date| day.strftime("%-d %B").to_string();
    let page = |title: &str, text: &str| {
        format!("<html><head><title>{title}</title></head><body><h1>{title}</h1>{text}</body></html>")
    };
    let museum = world.page(
        "/glass",
        &page(
            "Hadeland glass museum",
            &format!(
                "<p>See how glass is blown, and try it yourself. Guided tours take 75 minutes and need no booking.</p>\
                 <table><tr><th></th><th>Tours</th></tr><tr><td>Tuesday to Friday</td><td>12:00</td></tr>\
                 <tr><td>Saturday</td><td>11:00 and 14:00</td></tr><tr><td>Sunday</td><td>12:30 and 15:00</td></tr></table>\
                 <p>The museum is closed on Mondays, and from {} to {} because we put in a new furnace.</p>",
                written(sundays[1].checked_sub(4.days())?),
                written(sundays[1].checked_add(3.days())?)
            ),
        ),
    );
    let inn = world.page(
        "/inn",
        &page(
            "The inn at the glass museum",
            "<p>Right next to the museum. Lunch is a set menu, and you should allow an hour and a half for it.</p>\
             <p>On weekdays and Saturdays we serve lunch at 11:30. On Sundays we serve it at 13:00, after church. There is \
             only one sitting.</p>",
        ),
    );
    world.page(
        "/bus/changes",
        &page(
            "Changes on line 5",
            &format!(
                "<p>Because of work on the road from {} to 30 April, all buses from Oslo leave 15 minutes earlier than the \
                 timetable says, and arrive as planned. Buses back to Oslo leave as planned and arrive 10 minutes \
                 later.</p>",
                written(sundays[2].checked_sub(6.days())?)
            ),
        ),
    );
    let bus = world.page(
        "/bus",
        &page(
            "Line 5, Oslo to the glass museum",
            "<table><tr><th>Mondays to Saturdays</th><th>Leaves</th><th>Arrives</th></tr>\
             <tr><td>From Oslo</td><td>08:40</td><td>10:15</td></tr><tr><td>From Oslo</td><td>09:40</td><td>11:15</td></tr>\
             <tr><td>From Oslo</td><td>12:40</td><td>14:15</td></tr><tr><td>To Oslo</td><td>15:30</td><td>17:05</td></tr>\
             <tr><td>To Oslo</td><td>16:30</td><td>18:05</td></tr></table>\
             <table><tr><th>Sundays</th><th>Leaves</th><th>Arrives</th></tr>\
             <tr><td>From Oslo</td><td>09:10</td><td>10:45</td></tr><tr><td>From Oslo</td><td>11:10</td><td>12:45</td></tr>\
             <tr><td>From Oslo</td><td>13:10</td><td>14:45</td></tr><tr><td>To Oslo</td><td>15:50</td><td>17:25</td></tr>\
             <tr><td>To Oslo</td><td>17:20</td><td>18:55</td></tr><tr><td>To Oslo</td><td>19:20</td><td>20:55</td></tr></table>\
             <p><a href=\"/bus/changes\">Changes to the timetable</a></p>",
        ),
    );
    let question = format!(
        "Grandma turns 70, and Anna and I want to take her to the glass museum for a day. Please plan it. Find the first Saturday \
         or Sunday in February when neither of us has anything on and the museum is open: {museum}. We want to have lunch at the \
         inn next to it and take a guided tour afterwards: {inn}. We go by bus, as late as we can so that we are there for lunch, \
         and take the first bus home after the tour: {bus}. Put the day into the family calendar as one event, from when \
         our bus leaves until we are back in Oslo, and write the times of the lunch, the tour and the bus home into its notes."
    );
    world.ask(&question).await?;
    let day = sundays[2];
    let all = days(world, february, february.last_of_month()).await?;
    let ours: Vec<_> =
        all.iter().filter(|event| says(&event.title, "glass") || says(&event.title, "grandma")).collect();
    world.check_saw("makes one event", ours.len() == 1, format!("{ours:?}"));
    // Its notes are only in the event itself.
    let ours = match ours.first().and_then(|event| event.event) {
        Some(id) => serde_json::to_string(&world.emil.event(id).await?.details)?,
        None => String::new(),
    };
    let saw = ours.clone();
    world.check_saw(&format!("finds {day}"), ours.contains(&day.to_string()), &saw);
    world.check_saw("leaves with the right bus", ours.contains("T10:55"), &saw);
    world.check_saw("is back when the bus is", ours.contains("T19:05"), &saw);
    let has_one = |times: &[&str]| times.iter().any(|time| says(&ours, time));
    world.check_saw("knows when lunch is", has_one(&["13:00", "13.00", "1 pm", "1:00 pm"]), &saw);
    world.check_saw("takes the tour after lunch", has_one(&["15:00", "15.00", "3 pm", "3:00 pm"]), &saw);
    Ok(())
}

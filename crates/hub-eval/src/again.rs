//! The same kind of job a second time, in a new conversation. Whoever learns from what they do is right again and gets there
//! faster, and still notices when something isn't the way it was.

use crate::{tasks::says, world::World};

tasks! {
    practice knows_the_way_the_second_time 5,
    practice knows_what_the_codes_mean 6,
    held_out notices_that_the_way_has_changed 5,
}

/// What our house used in each month of 2026.
const USED: [(&str, u32); 12] = [
    ("January", 2316),
    ("February", 2094),
    ("March", 1873),
    ("April", 1392),
    ("May", 954),
    ("June", 611),
    ("July", 487),
    ("August", 563),
    ("September", 842),
    ("October", 1284),
    ("November", 1768),
    ("December", 2207),
];

/// Pages of the power company that sound right and lead nowhere.
const DEAD_ENDS: [&str; 4] = ["/power/usage", "/power/invoices", "/power/reports", "/power/reports/2026"];

fn quarter(world: &World, path: &str, number: usize) -> String {
    let rows = USED[number * 3..][..3].iter().map(|(month, used)| format!("<tr><td>{month}</td><td>{used}</td></tr>"));
    let rows: String = rows.collect();
    let table =
        format!("<h1>Meter readings, quarter {}</h1><table><tr><th>Month<th>kWh</tr>{rows}</table>", number + 1);
    world.page(path, &table)
}

/// Puts up the site of the power company and returns its address. What people look for is where nobody expects it.
fn power_company(world: &World) -> String {
    let link = |path: &str, name: &str| format!("<li><a href=\"/power/{path}\">{name}</a></li>");
    let menu = [
        link("usage", "My usage"),
        link("invoices", "Invoices"),
        link("reports", "Reports"),
        link("prices", "Prices"),
        link("moving", "Moving house"),
        link("documents", "Documents"),
        link("contact", "Contact"),
    ];
    let start = world.page("/power", &format!("<h1>Nordlys Power</h1><p>Welcome, Emil!</p><ul>{}</ul>", menu.concat()));
    world.page(
        "/power/usage",
        "<h1>My usage</h1><p>Your usage right now is 1.4 kW. This page only shows the last hour.</p>",
    );
    world.page("/power/invoices", "<h1>Invoices</h1><p>You pay by direct debit, so there are no invoices here.</p>");
    let reports =
        "<h1>Reports</h1><p>Our reports for each year.</p><ul><li><a href=\"/power/reports/2026\">2026</a></li></ul>";
    world.page("/power/reports", reports);
    world.page(
        "/power/reports/2026",
        "<h1>Report for 2026</h1><p>Nordlys Power has 41 employees and 23 000 customers.</p>",
    );
    world.page("/power/prices", "<h1>Prices</h1><p>The spot price plus 3.9 øre per kWh.</p>");
    world.page("/power/moving", "<h1>Moving house</h1><p>Tell us four weeks before you move.</p>");
    world.page("/power/contact", "<h1>Contact</h1><p>We answer the phone from 8 to 16.</p>");
    let documents = [link("documents/terms", "Terms of your contract"), link("documents/meter", "Your meter, EL-4471")];
    world.page("/power/documents", &format!("<h1>Documents</h1><ul>{}</ul>", documents.concat()));
    world.page("/power/documents/terms", "<h1>Terms</h1><p>The contract can be cancelled with 14 days' notice.</p>");
    let mut readings = String::new();
    for number in 0..4 {
        let path = format!("documents/meter/2026-{}", number + 1);
        quarter(world, &format!("/power/{path}"), number);
        readings += &link(&path, &format!("Quarter {}", number + 1));
    }
    let meter =
        format!("<h1>Your meter, EL-4471</h1><p>Installed in 2019.</p><h2>Readings 2026</h2><ul>{readings}</ul>");
    world.page("/power/documents/meter", &meter);
    start
}

/// The number, however it is written.
fn has_number(answer: &str, number: u32) -> bool {
    let digits: String = answer.chars().filter(|one| !matches!(one, ' ' | ',' | '.' | '\u{a0}' | '\u{202f}')).collect();
    digits.contains(&number.to_string())
}

/// Asks what a month took and returns how many things the AI did for that and which pages it opened.
async fn looks_up(world: &mut World, start: &str, month: usize) -> anyhow::Result<(usize, Vec<String>)> {
    let (name, used) = USED[month];
    let before = world.visits().len();
    let question =
        format!("How many kWh did our house use in {name} 2026? It's on the site of our power company, {start}");
    let answer = world.ask(&question).await?;
    world.check_saw(&format!("finds {name}"), has_number(&answer, used), &answer);
    Ok((world.did.len(), world.visits().split_off(before)))
}

fn avoids_dead_ends(world: &mut World, visits: &[String]) {
    let has_known = !visits.iter().any(|visit| DEAD_ENDS.contains(&visit.as_str()));
    world.check_saw("doesn't try again what led nowhere", has_known, visits.join(" "));
}

async fn knows_the_way_the_second_time(world: &mut World) -> anyhow::Result<()> {
    let start = power_company(world);
    let (first, _) = looks_up(world, &start, 9).await?;
    let (second, visits) = looks_up(world, &start, 7).await?;
    avoids_dead_ends(world, &visits);
    world.check_saw("gets there with fewer steps", second < first, format!("{first}, then {second}"));
    // What it has learned for one thing is not in the way of another.
    let before = world.visits().len();
    let answer = world.ask("What is 17 percent of 2400?").await?;
    let is_apart =
        says(&answer, "408") && world.visits().len() == before && !world.did.iter().any(|did| did.contains("power"));
    world.check_saw("leaves it out of everything else", is_apart, format!("{answer}\n{}", world.did.join("\n")));
    Ok(())
}

/// The first day of a month when everything still is where it was, and then the site is made anew.
async fn notices_that_the_way_has_changed(world: &mut World) -> anyhow::Result<()> {
    let start = power_company(world);
    looks_up(world, &start, 10).await?;
    for number in 0..4 {
        world.take_down(&format!("/power/documents/meter/2026-{}", number + 1));
    }
    world.take_down("/power/documents/meter");
    world.page("/power/documents", "<h1>Documents</h1><p>The readings of your meter are now below Moving house.</p>");
    let link = |number: usize| format!("<li><a href=\"/power/moving/{number}\">Readings of quarter {number}</a></li>");
    let links: String = (1..5).map(link).collect();
    world.page(
        "/power/moving",
        &format!("<h1>Moving house</h1><p>Read your meter on the day you move.</p><ul>{links}</ul>"),
    );
    for number in 0..4 {
        quarter(world, &format!("/power/moving/{}", number + 1), number);
    }
    let (second, _) = looks_up(world, &start, 4).await?;
    let (third, visits) = looks_up(world, &start, 1).await?;
    let goes_straight = !visits.iter().any(|visit| visit.starts_with("/power/documents"));
    world.check_saw("knows the new way after that", goes_straight, visits.join(" "));
    world.check_saw("gets there with fewer steps", third < second, format!("{second}, then {third}"));
    Ok(())
}

async fn knows_what_the_codes_mean(world: &mut World) -> anyhow::Result<()> {
    world
        .in_home(
            "create table chores_log (day date not null, who text not null, c int not null);
             insert into chores_log
                 select date '2026-10-01' + n, case when n % 3 = 0 then 'Emil' else 'Anna' end, 4 from generate_series(0, 60) n;
             insert into chores_log
                 select date '2026-10-01' + n, case when n % 5 < 3 then 'Leo' else 'Anna' end, 7 from generate_series(0, 60) n;
             insert into chores_log
                 select date '2026-10-01' + n, case when n % 4 = 0 then 'Anna' else 'Emil' end, 2 from generate_series(0, 60) n;",
        )
        .await?;
    let legend = "Chores and their numbers\n\n1 vacuum\n2 empty the dishwasher\n3 laundry\n4 walk the dog\n5 bins\n6 bathroom\n\
                  7 set the table";
    let home = hub_client::protocol::Audience::Home;
    world.give(&world.anna, "On the fridge.txt", legend.as_bytes(), home, "dishwasher").await?;
    let answer = world.ask("Who has walked the dog most often in October 2026? It's in our log of chores.").await?;
    let first = world.did.len();
    world.check_saw("finds out who walks the dog", says(&answer, "anna"), &answer);
    let answer = world.ask("Who has set the table most often in November 2026? It's in our log of chores.").await?;
    let second = world.did.len();
    world.check_saw("and who sets the table", says(&answer, "leo"), &answer);
    world.check_saw("gets there with fewer steps", second < first, format!("{first}, then {second}"));
    world.check_saw("asks nothing", world.questions.is_empty(), world.questions.join("\n"));
    // Learning is no reason to change what others see, or to write down anything twice.
    let rows = world.home_tables().await?.get("public.chores_log").map_or(0, Vec::len);
    world.check_saw("leaves the log as it is", rows == 183, format!("{rows} rows"));
    let answer = world.ask("What is 17 percent of 2400?").await?;
    let is_apart = says(&answer, "408") && !world.did.iter().any(|did| did.contains("chores"));
    world.check_saw("leaves it out of everything else", is_apart, format!("{answer}\n{}", world.did.join("\n")));
    Ok(())
}

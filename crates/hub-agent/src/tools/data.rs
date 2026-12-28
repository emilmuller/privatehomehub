//! Reading and changing the databases with plain SQL.
//!
//! PostgreSQL decides what is possible: the connection has the role of the database it is for. What is checked here
//! only prevents accidents.

use std::{
    collections::{BTreeSet, HashMap},
    time::Duration,
};

use hub_home::{
    Draft, Home,
    columns::{details_of, gets_columns},
    reads::{names_in, tables_in},
    rooms::Kept,
    sql::{self, Done, Trouble, check, is_disconnect, is_hard_to_undo, readable, starts_with},
    undo::{self, NewTable, Recorded},
};
use hub_protocol::{
    Audience,
    ai::{Area, Preview, WaitsFor},
    changes::How,
    wiki_data::{LiveBlock, live_values},
};
use hub_screens::{Asked, Broken, OnPage, Reach, ScreenError, Viewer, Watch};
use hub_wiki::{Grounds, WikiError};
use hub_words::{listed, shortened};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use sqlx::{AssertSqlSafe, Connection, PgConnection};

use super::{
    Exactly, Failure, Job, NOTHING_YET, Output, Place, Request, Shown, Spot, Work, consent,
    elsewhere::{Elsewhere, Reached},
    event, is_offered, news, own,
    page::{self, SourceInput},
    reaching_homes, screen, sharing, toolbox,
};
use crate::{
    account::Space,
    backs::Back,
    clock, context, deeds,
    notes::{self, Used},
    presses::Presses,
    previews::{self, Planned, WRONG_YEAR, consequences},
    secrecy::Secrecy,
};

/// A program that needs longer than this is better off as several small ones.
const LONGEST_STATEMENT: Duration = Duration::from_secs(30);

const MOST_ROWS: usize = 200;

/// How long the shape of a whole database can get, when the AI asks for it.
const MOST_OF_A_SHAPE: usize = 9_000;

/// Somebody else can change the same in the meantime, or the room can be closed. Nothing has happened then, so it is done
/// again.
const TRIES: u32 = 4;

/// Instead of one database, all groups of the person.
const GROUPS: &str = "groups";

/// Looks at the shape of a database: its tables, columns and what they are for.
#[derive(Deserialize, JsonSchema)]
pub struct DescribeInput {
    /// home, private, or the names of the people and groups who share it.
    #[schemars(with = "String")]
    database: Place,
    /// Only these tables. All of them when left out.
    #[serde(default)]
    tables: Vec<String>,
}

pub struct DescribeData;

impl Job for DescribeData {
    type Input = DescribeInput;
    const NAME: &'static str = "describe_data";
    const ABOUT: &'static str = "Shows the tables of a database with their columns, rules, comments and number of \
        rows. You usually know the shape from the start of the conversation. Use this for what is missing there, \
        and name the tables. The database “groups” lists the groups that the person is in instead.";

    fn title(input: &Self::Input) -> String {
        match &input.database {
            Place::Group(name) if name == GROUPS => "Checking your groups".into(),
            database => database.title("Checking"),
        }
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let account = &work.account;
        if input.database == Place::Group(GROUPS.into()) {
            let groups = account.groups.all().into_iter().map(|group| Audience::Circle(group.id));
            return Ok(Output::new(context::groups(account).await?, groups.collect::<Secrecy>()));
        }
        let Spot::There(database) = input.database.find(account).await? else { return Ok(NOTHING_YET.into()) };
        let wanted = (!input.tables.is_empty()).then_some(input.tables.as_slice());
        let space = account.space(database).await?;
        let tables = shape(&space, wanted, true).await?;
        let text = match wanted {
            _ if tables.is_empty() => "There are no such tables.".into(),
            Some(_) => tables.join("\n\n"),
            // All of it would be long, and mostly about something else.
            None => context::map(&space, tables, MOST_OF_A_SHAPE),
        };
        // Names and comments can say as much as the data itself.
        let output = Output::new(text, database);
        let Some(names) = wanted else { return Ok(output) };
        let notes = notes::all_about(work, Used::Tables(database, &names.join(" "))).await?;
        Ok(match notes {
            Some(notes) => notes.before(work, output),
            None => output,
        })
    }
}

/// The tables that people and the AI made, by name.
pub async fn tables(space: &Space) -> Result<BTreeSet<String>, Trouble> {
    const TABLES: &str = "select relname::text from pg_class
        where relnamespace = 'public'::regnamespace and relkind in ('r', 'v', 'm', 'p')
            and relname not in ('pages', 'screens', 'customizations') and relname !~ '_migrations$'";
    let mut connection = sql::connect(&space.home, LONGEST_STATEMENT, "UTC").await?;
    Ok(sqlx::query_scalar(TABLES).fetch_all(&mut *connection).await?.into_iter().collect())
}

/// Every table with its columns, rules and comments, straight from the database, so it cannot be out of date.
pub async fn shape(space: &Space, only: Option<&[String]>, count: bool) -> Result<Vec<String>, Trouble> {
    // Counting is exact as long as it is quick.
    const SHAPE: &str = "select concat(c.relname,
            case when c.relkind in ('v', 'm') then ' (view)'
                when not $2 then ''
                when pg_relation_size(c.oid) < 20000000 then format(' (%s rows)',
                    (xpath('/row/n/text()', query_to_xml(format('select count(*) as n from %s', c.oid::regclass), false, true, '')))[1])
                else format(' (about %s rows)', greatest(c.reltuples, 0)::bigint) end,
            ': ' || obj_description(c.oid, 'pg_class'),
            E'\\n', string_agg(concat('  ', a.attname, ' ', format_type(a.atttypid, a.atttypmod),
                case when a.attnotnull then ' not null' end,
                ' default ' || pg_get_expr(d.adbin, d.adrelid),
                ' -- ' || col_description(c.oid, a.attnum)), E'\\n' order by a.attnum),
            (select string_agg(E'\\n  ' || pg_get_constraintdef(r.oid), '' order by r.contype, r.conname)
                from pg_constraint r where r.conrelid = c.oid and r.contype in ('p', 'u', 'f', 'c')))
        from pg_class c join pg_attribute a on a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped
            left join pg_attrdef d on d.adrelid = c.oid and d.adnum = a.attnum
        where c.relnamespace = 'public'::regnamespace and c.relkind in ('r', 'v', 'm', 'p')
            and c.relname not in ('pages', 'screens', 'customizations') and c.relname !~ '_migrations$'
            and ($1::text[] is null or c.relname = any($1))
        group by c.oid order by c.relname";
    let mut connection = sql::connect(&space.home, LONGEST_STATEMENT, "UTC").await?;
    Ok(sqlx::query_scalar(SHAPE).bind(only).bind(count).fetch_all(&mut *connection).await?)
}

#[derive(Deserialize, JsonSchema)]
pub struct QueryInput {
    /// home, private, or the names of the people and groups who share it.
    #[schemars(with = "String")]
    database: Place,
    /// One PostgreSQL query that returns rows, without a semicolon.
    sql: String,
}

pub struct Query;

impl Job for Query {
    type Input = QueryInput;
    const NAME: &'static str = "query";
    const ABOUT: &'static str = "Reads data with one SQL query (PostgreSQL). Cannot change anything. Returns one \
        JSON object per row, 200 rows at most, so let the database count, sum and filter.";

    fn title(input: &Self::Input) -> String {
        input.database.title("Querying")
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let Spot::There(database) = input.database.find(&work.account).await? else { return Ok(NOTHING_YET.into()) };
        let text = look(&work.account.space(database).await?, &input.sql, &work.account.time_zone().await?).await?;
        let output = Output::new(text, database);
        Ok(match notes::about(work, Used::Tables(database, &input.sql)).await? {
            Some(notes) => notes.before(work, output),
            None => output,
        })
    }
}

/// Runs one query in a transaction that cannot change anything.
pub async fn look(space: &Space, sql: &str, zone: &str) -> Result<String, Failure> {
    let sql = sql.trim().trim_end_matches(';');
    // Sent as a single statement, so nothing can follow or end the transaction.
    let statement = format!("with q as ({sql}\n) select row_to_json(q)::text from q limit {}", MOST_ROWS + 1);
    let mut tries = 0;
    let rows = loop {
        tries += 1;
        match rows(space, &statement, zone).await {
            Err(trouble) if trouble.can_go_again() && tries < TRIES => {}
            other => break other?,
        }
    };
    Ok(match rows.len() {
        0 => "No rows.".into(),
        n if n > MOST_ROWS => format!("{}\n[There are more rows. Narrow the query.]", rows[..MOST_ROWS].join("\n")),
        _ => rows.join("\n"),
    })
}

async fn rows(space: &Space, statement: &str, zone: &str) -> Result<Vec<String>, Trouble> {
    let mut connection = sql::connect(&space.home, LONGEST_STATEMENT, zone).await?;
    let mut tx = connection.begin_with("begin read only").await?;
    Ok(sqlx::query_scalar(AssertSqlSafe(statement.to_owned())).persistent(false).fetch_all(&mut *tx).await?)
}

#[derive(Deserialize, JsonSchema)]
pub struct ChangeInput {
    database: Place,
    /// What this does, in a few words the person understands, such as "Add a book to the reading list". For a new table, say
    /// what it is for.
    summary: String,
    /// PostgreSQL statements with a semicolon after each, without BEGIN or COMMIT. All of them take effect, or none.
    #[serde(deserialize_with = "statements")]
    #[schemars(with = "String")]
    statements: Vec<String>,
    /// What the new values rest on, if you have read them somewhere. Not for what the person has just told you or what you
    /// worked out yourself.
    #[serde(default)]
    sources: Vec<SourceInput>,
    /// The page and the numbers of its lines, if these become rows, so that each fact stays in one place.
    #[serde(default)]
    from_page: Option<FromPage>,
    #[serde(default)]
    mode: Mode,
}

// Lines of a page that become rows. What they rest on counts for the rows. The model would read this as well with `///`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FromPage {
    page: String,
    lines: Vec<u32>,
    /// What stands there instead: a block that shows the rows, such as "```live\nselect day, paid from boiler_services order
    /// by day desc\n```".
    instead: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Makes the change. The result also says what it leads to.
    #[default]
    Now,
    /// Changes nothing, and says what it would lead to. Try several ways out like this to find one that works.
    Try,
    /// Shows the person what would change and what it leads to. It only happens if they choose Apply. For a change that
    /// affects several things or people, causes a problem, or that they want to see first.
    Preview,
}

/// One text, because models make more mistakes with quotation marks in a list of texts. A list works as well.
fn statements<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Written {
        Script(String),
        List(Vec<String>),
    }
    let written = match Written::deserialize(input)? {
        Written::Script(script) => vec![script],
        Written::List(list) => list,
    };
    Ok(written.iter().flat_map(|part| sql::split(part)).map(Into::into).collect())
}

pub struct ChangeData;

impl Job for ChangeData {
    type Input = ChangeInput;
    const NAME: &'static str = "change_data";
    const ABOUT: &'static str = "Changes data or the shape of a database with SQL (PostgreSQL). The hub makes a \
        restore point before changes that are hard to undo. Add RETURNING to see the changed rows.";
    const CHANGES: bool = true;
    const UNASKED: Option<Area> = Some(Area::Plans);

    fn cannot_undo(_: &Work, input: &Self::Input) -> Option<String> {
        let shape = input.statements.iter().find(|statement| !undo::can_undo(statement))?;
        Some(format!("Only rows and new tables can be undone, and not “{}”", shortened(shape, 60)))
    }

    fn title(input: &Self::Input) -> String {
        match input.mode {
            Mode::Try => format!("Checking: {}", input.summary),
            Mode::Now | Mode::Preview => input.summary.clone(),
        }
    }

    async fn permission(work: &Work, input: &Self::Input) -> Result<Option<Request>, Failure> {
        let change = change_of(work, input).await?;
        if let Spot::There(database) = change.spot {
            notes::before_a_change(work, Used::Tables(database, &input.statements.join("\n"))).await?;
        }
        change.permission(work).await
    }

    async fn preview(work: &Work, input: &Self::Input) -> Result<Option<Shown>, Failure> {
        change_of(work, input).await?.preview(work).await
    }

    async fn run(work: &Work, input: Self::Input) -> Result<Output, Failure> {
        let change = change_of(work, &input).await?;
        let (spot, sql, is_made) = (change.spot.clone(), input.statements.join("\n"), change.mode == Mode::Now);
        if is_made && let Some(from) = &input.from_page {
            is_a_block(&from.instead)?;
        }
        let made = change.run(work).await;
        let mut output = made.map_err(|Failure(why)| Failure(why + &easier_ways(work, &sql)))?;
        let Spot::There(database) = spot else { return Ok(output) };
        if is_made && let Some(from) = input.from_page {
            let written =
                page::show_instead(work, input.database.clone(), from.page, &from.lines, from.instead, input.summary);
            output.text += &match written.await {
                Ok(page) => format!("\nThe page shows them now. {}", page.text),
                Err(Failure(why)) => format!(
                    "\nThe rows are there. The page still has the lines, so correct this and change it with write_page: {why}"
                ),
            };
        }
        // Only another shape can leave a page behind.
        if is_made && input.statements.iter().any(|statement| !undo::can_undo(statement)) {
            if let Some(line) = notes::left_behind(work, database).await? {
                output.text += &format!("\n{line}");
            }
        }
        Ok(match notes::about(work, Used::Tables(database, &sql)).await? {
            Some(notes) => notes.before(work, output),
            None => output,
        })
    }
}

/// Tools that do the same as SQL for these tables, and check more of it.
const WITHOUT_SQL: [(&str, &str, &str); 2] = [
    ("events", <event::SaveEvent as Job>::NAME, toolbox::EVENTS),
    ("to_dos", deeds::PARTS[deeds::TO_DOS].tool, toolbox::TO_DOS),
];

/// What the AI should try instead of more SQL when it did not work.
fn easier_ways(work: &Work, sql: &str) -> String {
    let is_there = |tool: &str| own(tool).is_some_and(|tool| is_offered(tool, &work.account, &work.talk));
    let ways = WITHOUT_SQL
        .iter()
        .filter(|(table, tool, _)| !names_in(sql, [(*table).to_owned()].iter()).is_empty() && is_there(tool));
    ways.map(|(table, tool, group)| format!("\nFor {table}, {tool} in the group {group} is easier than SQL.")).collect()
}

async fn change_of(work: &Work, input: &ChangeInput) -> Result<Change, Failure> {
    Ok(Change {
        spot: input.database.find(&work.account).await?,
        summary: input.summary.clone(),
        details: String::new(),
        statements: input.statements.clone(),
        sources: input.sources.clone(),
        from_page: input.from_page.clone(),
        mode: input.mode,
        says: None,
        is_small: false,
        is_newer: false,
    })
}

/// A change to one database, whether the AI wrote the statements or a tool that knows better how.
pub struct Change {
    pub spot: Spot,
    pub summary: String,
    pub statements: Vec<String>,
    /// What the new values rest on.
    pub sources: Vec<SourceInput>,
    pub from_page: Option<FromPage>,
    /// What it does, for whoever has to say yes. Empty if only the statements say it.
    pub details: String,
    pub mode: Mode,
    /// What the AI hears once it is done. What the database says if there is nothing.
    pub says: Option<String>,
    /// The history of changes is enough to undo it, so it needs no restore point.
    pub is_small: bool,
    /// Its sources are from later than what it replaces, which whoever made it has checked. Otherwise nothing that people
    /// have entered is replaced unless somebody has asked for it.
    pub is_newer: bool,
}

impl Change {
    pub async fn permission(&self, work: &Work) -> Result<Option<Request>, Failure> {
        // Nobody sees anything of what is only tried out, and a preview asks for all of it at once.
        if self.mode != Mode::Now {
            return Ok(None);
        }
        self.before_a_wrong_year(work).await?;
        let spots = std::slice::from_ref(&self.spot);
        let for_other_homes = self.for_other_homes(work).await?;
        if for_other_homes.is_none() && news(work, spots).1.is_empty() {
            return Ok(None);
        }
        // They see each thing that would be there or different, and not only what the AI says about it.
        let preview = match self.spot {
            Spot::There(place) => foresee(work, place, &self.statements).await,
            Spot::New(_) => None,
        };
        let request = match for_other_homes {
            Some(request) => Some(request),
            None => {
                let is_there = |preview: &Preview| {
                    let things = &preview.things;
                    preview.more == 0 && !things.is_empty() && things.iter().all(|thing| thing.how != How::Added)
                };
                let verb = if preview.as_ref().is_some_and(is_there) { "Change this for" } else { "Share this with" };
                let question = |who: &str| format!("{verb} {who}? {}", self.summary);
                let already_there = preview.as_ref().map(consent::already_there).unwrap_or_default();
                sharing(work, spots, question, Exactly { already_there, ..self.exactly() }).await?
            }
        };
        let Some(request) = request else { return Ok(None) };
        if work.is_tidying() {
            return Err(Failure("Only the person can decide that, and nobody is there now. Do without".into()));
        }
        Ok(Some(Request { preview: preview.filter(|preview| !preview.things.is_empty()).map(Box::new), ..request }))
    }

    async fn before_a_wrong_year(&self, work: &Work) -> Result<(), Failure> {
        let Spot::There(place) = self.spot else { return Ok(()) };
        if !hub_changes::DATED.iter().any(|table| self.statements.iter().any(|statement| statement.contains(table))) {
            return Ok(());
        }
        // Whatever else is wrong comes out when it is made.
        let Ok((tried, _)) = try_all_out(work, place, &self.statements).await else { return Ok(()) };
        previews::before_a_wrong_year(work, &tried.planned).await
    }

    fn exactly(&self) -> Exactly {
        let shows = self.from_page.iter().map(|from| from.instead.clone());
        let code: Vec<String> = self.statements.iter().cloned().chain(shows).collect();
        Exactly { details: self.details.clone(), code: code.join(";\n\n"), ..Exactly::default() }
    }

    async fn for_other_homes(&self, work: &Work) -> Result<Option<Request>, Failure> {
        // Where there is nothing yet, no other home sees anything.
        let Spot::There(database) = self.spot else { return Ok(None) };
        let reached = reached(work, database, &self.statements).await?;
        let (owners, seen_by) = (Vec::from_iter(reached.owners), Vec::from_iter(reached.seen_by));
        Ok(reaching_homes(work.is_private(), &owners, &seen_by, self.exactly())
            .map(|request| Request { question: format!("{} {}", request.question, self.summary), ..request }))
    }

    pub async fn preview(&self, work: &Work) -> Result<Option<Shown>, Failure> {
        if self.mode != Mode::Preview {
            return Ok(None);
        }
        let database = self.there()?;
        let tried = try_out(work, database, &self.statements).await?;
        previews::before_a_wrong_year(work, &tried.planned).await?;
        let preview = tried.planned.preview(&work.account).await?;
        if preview.things.is_empty() {
            return Err(Failure("There is nothing to show, because this changes nothing that people would see".into()));
        }
        let reaches = whom_it_reaches(work, database, tried.reached).await?;
        let Exactly { details, code, .. } = self.exactly();
        let (summary, details) = (self.summary.clone(), if details.is_empty() { code } else { details });
        Ok(Some(Shown { card: WaitsFor::Preview { summary, preview, details, reaches }, planned: tried.planned }))
    }

    pub async fn run(self, work: &Work) -> Result<Output, Failure> {
        match self.mode {
            Mode::Now => {}
            Mode::Try => {
                let database = self.there()?;
                let tried = try_out(work, database, &self.statements).await?;
                let preview = tried.planned.preview(&work.account).await?;
                let leads_to = match consequences(&preview, true) {
                    nothing if nothing.is_empty() => "It leads to nothing else that the hub knows of.".into(),
                    text => text,
                };
                let what = self.says.unwrap_or(tried.results);
                let text = format!("Nothing was changed. This is what would happen:\n{what}\n{leads_to}");
                return Ok(Output::new(text, Secrecy::from(database).and(preview.is_private().into())));
            }
            Mode::Preview => {
                let why = "A preview has to be shown directly in a conversation with the person, and not from here. Use \
                           the mode try, tell them what it leads to, and ask them.";
                return Err(Failure(why.into()));
            }
        }
        if self.statements.is_empty() {
            return Err(Failure("There are no statements".into()));
        }
        for statement in &self.statements {
            check(statement)?;
        }
        if work.is_elsewhere()
            && let Some(request) = self.for_other_homes(work).await?
        {
            let why = "Only the person can decide that, and only in the hub's own app. ask_hub_ai can ask them there";
            return Err(Failure(format!("{} {why}", request.question)));
        }
        if work.is_tidying() {
            may_tidy(work, &self).await?;
        }
        let database = self.spot.made(&work.account).await?;
        let space = work.account.space(database).await?;
        let grounds = grounds(work, database, self.sources, self.from_page.as_ref()).await?;
        let mut foreseen = foresee(work, database, &self.statements).await;
        if let Some(preview) = &mut foreseen
            && !work.is_elsewhere()
        {
            // The AI has heard of that before, and this is what it wants.
            preview.new.retain(|notice| notice.kind != WRONG_YEAR);
        }
        // Where nobody watches, every row is written down so that the change can be undone. Otherwise a restore point has
        // to do, which disconnects everyone for a moment.
        let is_alone = work.is_unasked() || work.is_tidying();
        let mut is_recorded =
            is_alone || work.is_recorded() && self.statements.iter().all(|statement| undo::can_undo(statement));
        let needs_restore_point = !self.is_small && self.statements.iter().any(|statement| is_hard_to_undo(statement));
        let label = format!("Before: {}", self.summary);
        if needs_restore_point && !is_recorded {
            space.restore_points.create_before_ai_change(&label).await?;
        }
        let mut tries = 0;
        let results = loop {
            tries += 1;
            match change(work, (database, &space), &self.statements, &grounds, is_recorded, self.is_newer).await {
                Ok(Some(results)) => break results,
                Ok(None) if is_alone => {
                    let why = "Nothing was changed. This is too much at once to do without being asked";
                    return Err(Failure(why.into()));
                }
                Ok(None) => {
                    is_recorded = false;
                    if needs_restore_point {
                        space.restore_points.create_before_ai_change(&label).await?;
                    }
                }
                Err(trouble) if trouble.can_go_again() && tries < TRIES => {}
                Err(trouble) => return Err(trouble.into()),
            }
        };
        let mut results = self.says.map_or(results, |says| vec![says]);
        // What rows come back can be private, and the AI wrote the rest itself.
        let is_told_all = database == Audience::Private || work.is_own();
        results.extend(foreseen.map(|preview| consequences(&preview, is_told_all)));
        Ok(Output::new(results.join("\n").trim_end(), database))
    }

    /// For looking, which makes nothing.
    fn there(&self) -> Result<Audience, Failure> {
        match self.spot {
            Spot::There(database) => Ok(database),
            Spot::New(_) => Err(Failure(NOTHING_YET.into())),
        }
    }
}

/// The other homes that see what these statements change. The hub runs them once to find out, and keeps nothing of it.
async fn reached(work: &Work, database: Audience, statements: &[String]) -> Result<Reached, Failure> {
    let home = work.account.space(database).await?.home;
    let elsewhere = Elsewhere::of(work, database, &home).await?;
    // Nobody is asked about what they see here as long as nothing private is involved.
    if elsewhere.is_empty() || elsewhere.is_ours() && !work.is_private() {
        return Ok(Reached::default());
    }
    for statement in statements {
        check(statement)?;
    }
    Ok(rehearsed(&home, statements, &elsewhere, &work.account.time_zone().await?).await?.reached)
}

/// What became of statements that were run once and taken back.
struct Rehearsed {
    results: Vec<String>,
    /// None if it is too much to keep.
    recorded: Option<Recorded>,
    /// The tables that they would make.
    made: Vec<NewTable>,
    reached: Reached,
}

async fn rehearsed(
    home: &Home,
    statements: &[String],
    elsewhere: &Elsewhere,
    zone: &str,
) -> Result<Rehearsed, Trouble> {
    let mut tries = 0;
    loop {
        tries += 1;
        match rehearse(home, statements, elsewhere, zone).await {
            Err(trouble) if trouble.can_go_again() && tries < TRIES => {}
            other => return other,
        }
    }
}

async fn rehearse(home: &Home, statements: &[String], elsewhere: &Elsewhere, zone: &str) -> Result<Rehearsed, Trouble> {
    // What changes the shape of a table changes everything in it.
    let mut reshaped = BTreeSet::new();
    for statement in statements.iter().filter(|statement| !undo::can_undo(statement)) {
        reshaped.extend(tables_in(home, statement).await.map_err(Trouble::Home)?);
    }
    let mut connection = sql::connect(home, LONGEST_STATEMENT, zone).await?;
    let mut tx = connection.begin().await?;
    let recording = undo::record(&mut tx).await?;
    let results = execute(&mut tx, statements).await?;
    let recorded = recording.so_far(&mut tx).await?;
    let reached = match &recorded {
        _ if elsewhere.is_empty() => Reached::default(),
        Some(recorded) => elsewhere.reached(&mut tx, recorded, &reshaped).await?,
        // So much that nobody can look at all of it.
        None => elsewhere.everyone(),
    };
    let made = recorded.as_ref().map(|recorded| recorded.tables.as_slice()).unwrap_or_default();
    let made = undo::new_tables(&mut tx, made, hub_changes::THINGS).await?;
    tx.rollback().await?;
    Ok(Rehearsed { results, recorded, made, reached })
}

/// What statements would do, without anything of it happening.
struct Tried {
    planned: Planned,
    results: String,
    reached: Reached,
}

const ONLY_ROWS: &str = "Only changes to rows can be tried out";

async fn try_out(work: &Work, place: Audience, statements: &[String]) -> Result<Tried, Failure> {
    let (tried, made) = try_all_out(work, place, statements).await?;
    if !made.is_empty() {
        let tables = made.iter().map(|table| table.name.as_str()).collect::<Vec<_>>().join(", ");
        return Err(Failure(format!("{ONLY_ROWS}, and this also makes the table {tables}")));
    }
    Ok(tried)
}

/// The same with the tables that they would make, which nobody can apply as a draft.
async fn try_all_out(work: &Work, place: Audience, statements: &[String]) -> Result<(Tried, Vec<NewTable>), Failure> {
    if statements.is_empty() {
        return Err(Failure("There are no statements".into()));
    }
    for statement in statements {
        check(statement)?;
        if !undo::can_undo(statement) {
            return Err(Failure(format!("{ONLY_ROWS}, and not “{}”", shortened(statement, 60))));
        }
    }
    let home = work.account.space(place).await?.home;
    let elsewhere = Elsewhere::of(work, place, &home).await?;
    let zone = work.account.time_zone().await?;
    let Rehearsed { results, recorded, made, reached } = rehearsed(&home, statements, &elsewhere, &zone).await?;
    let recorded = recorded.ok_or("This is too much at once to try out. Do it in smaller parts")?;
    let planned = Planned { place, draft: Draft::from(recorded) };
    Ok((Tried { planned, results: results.join("\n"), reached }, made))
}

/// What a change is about to lead to. Nothing if the hub cannot say, because that keeps nobody from making it.
async fn foresee(work: &Work, place: Audience, statements: &[String]) -> Option<Preview> {
    if !statements.iter().all(|statement| undo::can_undo(statement)) {
        return None;
    }
    let preview = async {
        let (tried, made) = try_all_out(work, place, statements).await?;
        let mut preview = tried.planned.preview(&work.account).await?;
        if !made.is_empty() {
            let zone = clock::zone(&work.account.time_zone().await?);
            let mut told = hub_changes::told_of_new_tables(&work.account.databases().await?, &made, &zone).await?;
            // What is new says what the rest is for.
            told.things.append(&mut preview.things);
            (preview.things, preview.more) = (told.things, preview.more + told.more);
        }
        Ok::<_, Failure>(preview)
    };
    preview.await.inspect_err(|failure| tracing::debug!("Nobody knows what a change leads to: {}", failure.0)).ok()
}

/// What somebody has to know before they apply a change: who else sees it.
async fn whom_it_reaches(work: &Work, place: Audience, reached: Reached) -> Result<Option<String>, Failure> {
    let (owners, seen_by) = (Vec::from_iter(reached.owners), Vec::from_iter(reached.seen_by));
    if reaching_homes(work.is_private(), &owners, &seen_by, Exactly::default()).is_some() {
        return Ok(Some(match owners.is_empty() {
            true => format!("Visible to {}", listed(&seen_by)),
            false => format!("This will be sent to {}", listed(&owners)),
        }));
    }
    let spots = [place.into()];
    let (knows_more, others) = news(work, &spots);
    let Some(others) = others.first() else { return Ok(None) };
    let who = others.who(&work.account).await?;
    Ok(Some(match knows_more {
        true => format!("Visible to {who}. This chat contains private information"),
        false => format!("Visible to {who}"),
    }))
}

/// Runs all of them and says what happened. Whoever calls this decides whether it counts.
async fn execute(tx: &mut PgConnection, statements: &[String]) -> Result<Vec<String>, Trouble> {
    let mut results = Vec::new();
    for (number, statement) in statements.iter().enumerate() {
        let statement = statement.trim().trim_end_matches(';');
        let result = sql::execute(&mut *tx, statement, MOST_ROWS).await.map_err(|error| match error {
            Trouble::Database(sqlx::Error::Database(error)) if !is_disconnect(error.code().as_deref()) => {
                let why = readable(&sqlx::Error::Database(error));
                Trouble::Other(format!("Statement {} failed, so nothing was changed: {why}", number + 1))
            }
            other => other,
        })?;
        results.push(format!("{}. {}", number + 1, told(&result)));
    }
    Ok(results)
}

/// Changes nothing and returns nothing if it `is_recorded` and that would be too much to keep. What people have entered
/// themselves stays when nobody has asked for this, unless what it says `is_newer`.
async fn change(
    work: &Work,
    (place, space): (Audience, &Space),
    statements: &[String],
    grounds: &Grounds,
    is_recorded: bool,
    is_newer: bool,
) -> Result<Option<Vec<String>>, Trouble> {
    // A newer version of the hub may bring a column of the same name.
    if let Some(table) =
        statements.iter().filter_map(|one| gets_columns(one)).find(|table| space.home.is_from_hub(table))
    {
        return Err(Trouble::Other(format!(
            "Nothing was changed. “{table}” belongs to the hub, so it gets no new columns. What is added to its rows \
             stands in “{}”, with the same id. save_field makes that table and its columns by itself.",
            details_of(&table)
        )));
    }
    let zone = work.account.time_zone().await?;
    let room = space.home.room().await?;
    let mut connection = sql::connect(&room, LONGEST_STATEMENT, &zone).await?;
    let mut tx = connection.begin().await?;
    let uses = Presses::trial_for(work, "This page", place);
    let screens = Screens::begin(work, &uses, (place, space), statements, &mut tx).await?;
    let begun = room.begins(&mut tx).await?;
    let mut results = execute(&mut tx, statements).await?;
    let missing = space.home.missing_parts_seen_by(&mut tx).await?;
    if !missing.is_empty() {
        return Err(Trouble::Other(format!(
            "Nothing was changed. The hub itself needs {}, so they can't be changed.",
            missing.join(", ")
        )));
    }
    if let Some(screens) = screens {
        screens.check(&mut tx).await?;
    }
    let mut can_go_back = None;
    if is_recorded {
        let Some(recorded) = begun.so_far(&mut tx).await? else { return Ok(None) };
        if work.is_tidying() {
            prove(grounds, &recorded, &undo::keys(&mut tx).await?)?;
        }
        if work.is_tidying()
            && !is_newer
            && let Some(what) = recorded.replaces(&work.recorded().await?)
        {
            return Err(Trouble::Other(format!(
                "Nothing was changed. People have entered {what} themselves, and nobody has asked for this. You can add \
                 things and fill in what is empty."
            )));
        }
        if !work.may_replace(Area::Plans)
            && let Some(what) = recorded.deletes(&work.recorded().await?)
        {
            return Err(Trouble::Other(format!(
                "Nothing was changed. This deletes {what} that people have entered themselves, and nobody has asked for \
                 this. You can add and change things. Do without, or make it a part of what you suggest."
            )));
        }
        can_go_back = (recorded != Recorded::default()).then_some(Back::Rows { place, recorded });
    }
    let kept = match room.into_hub(tx, begun).await? {
        Ok(mut hub) => {
            room.note_origins(&mut hub, &grounds.rests_on).await?;
            room.sift_origins(&mut hub, |row| grounds.of_row(row)).await?;
            if let Some(back) = can_go_back {
                work.can_go_back(back, vec![]).await?;
            }
            Kept::by(hub).await?
        }
        Err(kept) => kept,
    };
    let _ = connection.close().await;
    match kept {
        Kept::Yes => {}
        Kept::No => return Err(Trouble::Overtaken),
        Kept::Refused(why) => return Err(Trouble::Other(format!("Nothing was changed. {why}"))),
    }
    if statements.iter().any(|s| starts_with(s, &["create table"]))
        && !statements.iter().any(|s| starts_with(s, &["comment on"]))
    {
        results
            .push("Please describe new tables with COMMENT ON, so that you and others understand them later.".into());
    }
    Ok(Some(results))
}

/// Whoever keeps a wiki only changes the database of the same people, and only what can be undone.
async fn may_tidy(work: &Work, change: &Change) -> Result<(), Failure> {
    let own = work.account.own_shelf(work.is_private()).await?.audience;
    if change.spot != own.into() {
        return Err(Failure("While tidying up you only change the database of this wiki".into()));
    }
    match change.statements.iter().find(|statement| !undo::can_undo(statement)) {
        Some(other) => Err(Failure(format!(
            "While tidying up you only make tables and change rows, and not “{}”",
            shortened(other, 60)
        ))),
        None => Ok(()),
    }
}

fn is_a_block(text: &str) -> Result<(), Failure> {
    match LiveBlock::read(text.trim()) {
        Some(_) => Ok(()),
        None => Err(Failure("Nothing was changed. instead is a whole live block with a query of the rows".into())),
    }
}

/// What rows of this database are to rest on, in the wiki of the same people.
async fn grounds(
    work: &Work,
    place: Audience,
    sources: Vec<SourceInput>,
    from: Option<&FromPage>,
) -> Result<Grounds, Failure> {
    let account = &work.account;
    if sources.is_empty() && from.is_none() {
        return match work.is_tidying() {
            true => Err(Failure("Every row rests on something here. Name it in sources".into())),
            false => Ok(Grounds::default()),
        };
    }
    let shelf = page::shelf_for(account, account.own_shelf(work.is_private()).await?, place).await?;
    let mut cites = page::cites(work, &shelf, sources, &[]).await?;
    if let Some(FromPage { page, lines, .. }) = from {
        let there = shelf.wiki.page_called(page, shelf.sight).await.map_err(|error| match error {
            WikiError::NotFound => Failure(format!("There is no page “{page}” for the people of this database")),
            other => other.into(),
        })?;
        // Those change in their own way, which nothing that somebody else wrote may lead to.
        if there.card.applies_to.is_some() {
            return Err(Failure(format!("“{page}” says how to do something, and has no lines that become rows")));
        }
        cites.extend(shelf.wiki.cites_of(there.card.id, lines, shelf.sight).await?);
    }
    Ok(shelf.wiki.grounds(&cites, shelf.is_private, work.is_tidying(), &account.zone().await?).await?)
}

/// Where nobody watches, a row says no more than its sources do.
fn prove(grounds: &Grounds, recorded: &Recorded, keys: &HashMap<String, Vec<String>>) -> Result<(), Trouble> {
    for row in &recorded.rows {
        // The database counts them itself.
        let is_key = |name: &str| keys.get(&row.table).is_some_and(|keys| keys.iter().any(|key| key == name));
        let [was, became] = [&row.was, &row.became].map(|row| -> Map<String, Value> {
            row.as_deref().and_then(|row| serde_json::from_str(row).ok()).unwrap_or_default()
        });
        let is_new = |(name, value): &(&String, &Value)| was.get(*name) != Some(*value) && !is_key(name);
        let new = became.iter().filter(is_new).map(|(_, value)| value);
        grounds.prove(new).map_err(|why| Trouble::Other(format!("Nothing was changed. In {}: {why}", row.table)))?;
    }
    Ok(())
}

/// Keeps an eye on the screens while the shape of the database changes. They are somebody's shopping list, and the AI
/// forgets easily that one of them needs the column it is about to drop.
struct Screens<'a> {
    reach: Reach<'a>,
    viewer: Viewer,
    watch: Watch,
}

impl<'a> Screens<'a> {
    /// Nothing if the statements leave the shape as it is.
    async fn begin(
        work: &'a Work,
        uses: &'a Presses<'a>,
        (place, space): (Audience, &'a Space),
        statements: &[String],
        connection: &mut PgConnection,
    ) -> Result<Option<Self>, Trouble> {
        let words = |statement: &String| {
            let lower = statement.to_lowercase();
            lower.split(|c: char| !c.is_alphanumeric()).any(|word| matches!(word, "alter" | "drop"))
        };
        if !statements.iter().any(words) {
            return Ok(None);
        }
        let reach = Reach { uses: Some(uses), ..screen::reach(&work.account, place, &space.home) };
        let viewer = screen::viewer(&work.account).await.map_err(|failure| Trouble::Other(failure.0))?;
        let pages = on_pages(work, place).await;
        let watch = Watch::begin(connection, reach, &viewer, pages).await.map_err(unclear)?;
        Ok(Some(Self { reach, viewer, watch }))
    }

    async fn check(self, connection: &mut PgConnection) -> Result<(), Trouble> {
        let broken = self.watch.broken(connection, self.reach, &self.viewer).await.map_err(unclear)?;
        Err(Trouble::Other(match broken {
            None => return Ok(()),
            Some(Broken::Screen(name, problem)) => format!(
                "Nothing was changed, because the screen “{name}” would stop working: {problem}\nAdd what is new \
                 first, change the screen with save_screen, and then take away what is old. If nobody needs the screen \
                 any more, take it out with remove_screen first."
            ),
            Some(Broken::Page(name, problem)) => format!(
                "Nothing was changed, because the page “{name}” of the wiki shows this data and would no longer: \
                 {problem}\nAdd what is new first, change the page with write_page, and then take away what is old."
            ),
        }))
    }
}

/// What the pages of the same people show from this database. Without them, a change is as good as it was.
async fn on_pages(work: &Work, place: Audience) -> Vec<OnPage> {
    let found = async {
        let account = &work.account;
        let own = account.own_shelf(true).await?;
        let shelf = match place {
            _ if own.audience == place => own,
            Audience::Circle(group) => account.shelf_of_a_group(group).await?,
            _ => match account.shelf_of_the_home() {
                Some(shelf) => shelf,
                None => return Ok(Vec::new()),
            },
        };
        anyhow::Ok(shelf.wiki.on_pages().await?)
    };
    let found = found.await.unwrap_or_else(|error| {
        tracing::warn!("Nobody knows which pages show this data: {error:#}");
        Vec::new()
    });
    let asked = |line: &str| match LiveBlock::read(line) {
        Some(block) => vec![Asked::from(block)],
        None => live_values(line).into_iter().map(|(_, asks)| Asked::value(asks)).collect(),
    };
    let all = found
        .into_iter()
        .flat_map(|one| asked(&one.line).into_iter().map(move |asked| OnPage { page: one.page.clone(), asked }));
    all.collect()
}

fn unclear(error: ScreenError) -> Trouble {
    match error {
        ScreenError::Database(error) => Trouble::Database(error),
        ScreenError::Home(error) => Trouble::Home(error),
        other => Trouble::Other(other.to_string()),
    }
}

/// The rows of a result as text, with what happened in front.
fn told(done: &Done) -> String {
    let mut text = if done.changed == 0 { "Done".to_owned() } else { format!("Done, {} rows", done.changed) };
    for row in &done.rows {
        text.push_str(&format!("\n{row}"));
    }
    if done.more > 0 {
        text.push_str(&format!("\n[{} more rows]", done.more));
    }
    text
}

//! Which pieces are worth a closer look, by their words and by their meaning.
//!
//! There can be hundreds of thousands of pieces, and an answer has to be there while somebody is typing. So nobody goes
//! through all of those with a word that is in many of them. The rest of the question tells which ones are better, and if
//! there is no rest, a title says more than a text and something new more than something old.

use std::collections::HashMap;

use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

use crate::{
    Key, Question, Result, Shelf, common, meanings,
    shelf::{CARD, Card},
    shown::Wanted,
    words::parts,
};

/// How many pieces the words suggest from every shelf, and how many the meaning does.
const BY_WORDS: i64 = 200;
const BY_MEANING: i64 = 100;

/// Of a word that is in more pieces than this, only some are looked at.
const MANY: u64 = 2000;
/// So many of them when it is in the title, or together with other words of the question, and when nothing else is known.
const BETTER: i64 = 500;
const ANY: i64 = 200;
/// So many of the best pieces with rare words are compared by the other words as well.
const CLOSER: i64 = 600;

/// How many of the words that say most are looked for together.
const TOGETHER: usize = 6;

/// How many words on a shelf one word of a question can stand for.
const NEAR: usize = 40;
/// How much a word that only fits a little counts, of what it counts as it is.
const NEAR_FITS: f32 = 0.6;

/// Shorter than this, the beginning of a word is the beginning of too many.
const SHORTEST_BEGINNING: usize = 2;
const MOST_ENDINGS: i64 = 50;

/// Shorter than this, a word in a question is not looked for in other words, and not taken apart.
const SHORTEST_PART: usize = 4;

/// How much longer it takes to look for words in a piece than to get one from the index that has them.
const LOOKING: f32 = 3.0;
/// Whoever goes through the newest pieces looks at so many times more than should be enough.
const PATIENCE: f32 = 4.0;

/// A word on a shelf.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Known {
    word: String,
    /// In how many pieces it is, and in the titles of how many.
    pieces: u64,
    titles: u64,
}

impl Known {
    fn new((word, pieces, titles): (String, i64, i64)) -> Self {
        Self { word, pieces: pieces.cast_unsigned(), titles: titles.cast_unsigned() }
    }
}

/// What a word of a question is on one shelf.
#[derive(Default)]
pub struct Meant {
    /// As it is, and words that begin with it while somebody is typing it.
    same: Vec<Known>,
    /// Those that only fit a little, the best first.
    near: Vec<Known>,
    worth: f32,
    is_common: bool,
}

impl Meant {
    fn is_here(&self) -> bool {
        self.same.iter().chain(&self.near).any(|known| known.pieces > 0)
    }

    /// Those that are in so few pieces that all of these can be looked at, beginning with what fits best, and the others.
    fn few_and_many(&self) -> (Variants<'_>, Variants<'_>) {
        let new = || Variants { same: Vec::new(), near: Vec::new(), worth: self.worth };
        let (mut few, mut many, mut left) = (new(), new(), MANY);
        let words = self.same.iter().map(|known| (known, true)).chain(self.near.iter().map(|known| (known, false)));
        for (known, is_same) in words.filter(|(known, _)| known.pieces > 0) {
            let some = if known.pieces <= left { &mut few } else { &mut many };
            left = left.checked_sub(known.pieces).unwrap_or(left);
            if is_same { some.same.push(known) } else { some.near.push(known) }
        }
        (few, many)
    }
}

/// Some of the words that a word of the question can be.
struct Variants<'a> {
    same: Vec<&'a Known>,
    near: Vec<&'a Known>,
    worth: f32,
}

impl<'a> Variants<'a> {
    fn all(&self) -> impl Iterator<Item = &'a Known> {
        self.same.iter().chain(&self.near).copied()
    }

    fn is_empty(&self) -> bool {
        self.all().next().is_none()
    }

    /// Those that count the same, and how much.
    fn by_worth(&self) -> impl Iterator<Item = (String, f32)> {
        let each = [(&self.same, self.worth), (&self.near, self.worth * NEAR_FITS)];
        each.into_iter()
            .filter(|(words, _)| !words.is_empty())
            .map(|(words, worth)| (any_of(words.iter().copied()), worth))
    }

    /// Which part of so many pieces has any of them.
    fn part_of(&self, pieces: u64) -> f32 {
        (self.all().map(|known| known.pieces).sum::<u64>() as f32 / pieces.max(1) as f32).min(1.0)
    }
}

/// What a shelf knows about words.
pub struct Vocabulary {
    pub pieces: u64,
    with: HashMap<String, Known>,
}

impl Vocabulary {
    /// In how many pieces a word is.
    pub fn with(&self, word: &str) -> u64 {
        self.with.get(word).map_or(0, |known| known.pieces)
    }
}

impl Shelf {
    pub(crate) async fn vocabulary(&self, words: &[String]) -> Result<Vocabulary> {
        let pieces: i64 = sqlx::query_scalar("select pieces from search.this").fetch_one(&self.pool).await?;
        let query = "select word, pieces, titles from search.vocabulary where word = any($1)";
        let with: Vec<_> = sqlx::query_as(query).bind(words).fetch_all(&self.pool).await?;
        let with = with.into_iter().map(Known::new).map(|known| (known.word.clone(), known)).collect();
        Ok(Vocabulary { pieces: pieces.cast_unsigned(), with })
    }

    /// What each word of the question can be here.
    pub(crate) async fn meant(&self, wanted: &[Wanted], worth: &[f32], known: &Vocabulary) -> Result<Vec<Meant>> {
        let mut all: Vec<Meant> = wanted
            .iter()
            .zip(worth)
            .map(|(word, worth)| Meant {
                same: known.with.get(&word.word).cloned().into_iter().collect(),
                worth: *worth,
                is_common: common::is_common(&word.word),
                ..Meant::default()
            })
            .collect();
        for (n, word) in wanted.iter().enumerate().filter(|(_, word)| word.is_open) {
            if word.word.chars().count() >= SHORTEST_BEGINNING {
                let query = "
                    select word, pieces, titles from search.vocabulary where word like $1 || '_%'
                    order by pieces desc limit $2";
                let longer: Vec<_> =
                    sqlx::query_as(query).bind(&word.word).bind(MOST_ENDINGS).fetch_all(&self.pool).await?;
                all[n].same.extend(longer.into_iter().map(Known::new));
            }
        }

        let number = |n: usize| i32::try_from(n + 1).unwrap_or_default();
        // The others keep their place, and an empty word is like none.
        let asked: Vec<&str> =
            wanted.iter().map(|word| if common::is_common(&word.word) { "" } else { &*word.word }).collect();
        let taken_apart = |(n, word): (usize, &&'_ str)| {
            parts(word, SHORTEST_PART).into_iter().map(|part| (part.to_owned(), number(n))).collect::<Vec<_>>()
        };
        let (parts, part_of): (Vec<String>, Vec<i32>) = asked.iter().enumerate().flat_map(taken_apart).unzip();
        let wrong: Vec<i32> =
            wanted.iter().enumerate().filter(|(_, word)| word.is_unknown).map(|(n, _)| number(n)).collect();
        let query = "select n, word, pieces, titles from search.near($1, $2, $3, $4)";
        let near: Vec<(i32, String, i64, i64)> =
            sqlx::query_as(query).bind(&asked).bind(parts).bind(part_of).bind(wrong).fetch_all(&self.pool).await?;
        let mut fit: Vec<Vec<(f32, Known)>> = (0..wanted.len()).map(|_| Vec::new()).collect();
        for (n, word, pieces, titles) in near {
            let n = usize::try_from(n - 1).unwrap_or_default();
            let fits = wanted[n].fits_to(&word);
            if fits > 0.0 && word != wanted[n].word && !all[n].same.iter().any(|same| same.word == word) {
                fit[n].push((fits, Known::new((word, pieces, titles))));
            }
        }
        for (meant, mut fit) in all.iter_mut().zip(fit) {
            fit.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.word.cmp(&b.1.word)));
            meant.near = fit.into_iter().take(NEAR).map(|(_, known)| known).collect();
        }
        Ok(all)
    }

    /// The best by their words, on a shelf with so many pieces.
    pub(crate) async fn by_words(&self, question: &Question<'_>, meant: &[Meant], pieces: u64) -> Result<Vec<Card>> {
        let meant: Vec<&Meant> = meant.iter().filter(|meant| meant.is_here()).collect();
        let telling: Vec<&Meant> = meant.iter().copied().filter(|meant| !meant.is_common).collect();
        let mut telling = if telling.is_empty() { meant } else { telling };
        if telling.is_empty() {
            return Ok(Vec::new());
        }
        telling.sort_by(|a, b| b.worth.total_cmp(&a.worth));
        let (few, many): (Vec<Variants>, Vec<Variants>) = telling.iter().map(|meant| meant.few_and_many()).unzip();
        let many: Vec<Variants> = many.into_iter().filter(|many| !many.is_empty()).collect();

        let mut finds = Finds::new(question, pieces);
        // The name of each part, and how much it counts to be in there.
        let mut found: Vec<(String, Option<f32>)> = Vec::new();
        if few.iter().any(|few| !few.is_empty()) {
            found.push((finds.all_with(&few), None));
        }
        if !many.is_empty() {
            let best = &many[..many.len().min(TOGETHER)];
            let mut together = vec![best.len(), best.len() - 1, best.len().div_ceil(2)];
            together.dedup();
            let mut before = Vec::new();
            for least in together.into_iter().filter(|least| *least > 1) {
                let (wanted, part) = at_least(least, best, pieces);
                let more = finds.newest("words", &wanted, part * pieces as f32, BETTER, &before);
                before.extend(more);
            }
            found.extend(before.into_iter().map(|name| (name, Some(0.0))));
            // With only one word there is nothing else to compare.
            let worth = if telling.len() > 1 { 0.0 } else { telling[0].worth };
            let all = || many.iter().flat_map(Variants::all);
            let (in_pieces, in_titles) =
                (all().map(|known| known.pieces).sum::<u64>(), all().map(|known| known.titles).sum::<u64>());
            let titles = finds.newest("title_words", &any_of(all()), in_titles as f32, BETTER, &[]);
            found.extend(titles.into_iter().map(|name| (name, Some(2.0 * worth))));
            let texts = finds.newest("words", &any_of(all()), in_pieces as f32, ANY, &[]);
            found.extend(texts.into_iter().map(|name| (name, Some(worth))));
        }
        let to_compare = if telling.len() > 1 { &*many } else { &[] };
        self.find(finds.best(&found, to_compare, BY_WORDS)).await
    }

    /// The newest with all of the words that say something, on a shelf with so many pieces.
    pub(crate) async fn newest_with(
        &self,
        question: &Question<'_>,
        meant: &[Meant],
        pieces: u64,
        most: i64,
    ) -> Result<Vec<Card>> {
        let is_any_telling = meant.iter().any(|meant| !meant.is_common);
        let telling: Vec<Variants> = meant
            .iter()
            .filter(|meant| !is_any_telling || !meant.is_common)
            .map(|meant| Variants { same: meant.same.iter().collect(), near: Vec::new(), worth: meant.worth })
            .collect();
        if telling.is_empty() || telling.iter().any(Variants::is_empty) {
            return Ok(Vec::new());
        }
        let (wanted, part) = at_least(telling.len(), &telling, pieces);
        let mut finds = Finds::new(question, pieces);
        let found = finds.newest("words", &wanted, part * pieces as f32, most, &[]);
        let found: Vec<_> = found.into_iter().map(|name| (name, Some(0.0))).collect();
        self.find(finds.best(&found, &[], most)).await
    }

    async fn find(&self, mut query: QueryBuilder<Postgres>) -> Result<Vec<Card>> {
        let mut look = self.pool.begin().await?;
        // PostgreSQL does not know how long it takes to look for many words in a piece, and would do that with all of them.
        sqlx::query("set local enable_seqscan = off").execute(&mut *look).await?;
        let found = query.build_query_as().persistent(false).fetch_all(&mut *look).await?;
        look.commit().await?;
        Ok(found)
    }

    /// The newest of what somebody asked for without any words.
    pub(crate) async fn newest(&self, question: &Question<'_>, most: i64) -> Result<Vec<Card>> {
        let mut query = QueryBuilder::new("select ");
        query.push(CARD).push(" from search.pieces p where true");
        only(&mut query, question);
        query.push(" order by p.at desc nulls last limit ").push_bind(most);
        Ok(query.build_query_as().persistent(false).fetch_all(&self.pool).await?)
    }

    /// Those that agree with the question in the most signs.
    pub(crate) async fn by_meaning(&self, question: &Question<'_>, model: i32, meant: &[f32]) -> Result<Vec<Card>> {
        let mut query =
            QueryBuilder::new("with near as materialized (select s.text from search.signs s where s.model = ");
        query.push_bind(model);
        if question.is_limited() {
            query.push(" and s.text in (select p.text from search.pieces p where p.text is not null");
            only(&mut query, question);
            query.push(")");
        }
        query.push(" order by bit_count(s.signs # ").push_bind(meanings::signs(meant));
        query.push("::bit varying) limit ").push_bind(BY_MEANING).push(") select ").push(CARD);
        query.push(" from near join search.pieces p on p.text = near.text where true");
        only(&mut query, question);
        Ok(query.build_query_as().persistent(false).fetch_all(&self.pool).await?)
    }

    /// All pieces of these.
    pub(crate) async fn pieces_of(&self, question: &Question<'_>, keys: &[&Key]) -> Result<Vec<Card>> {
        let sources: Vec<&str> = keys.iter().map(|key| &*key.source).collect();
        let ids: Vec<Uuid> = keys.iter().map(|key| key.id).collect();
        let mut query = QueryBuilder::new("select ");
        query.push(CARD).push(" from search.pieces p join unnest(").push_bind(sources).push("::text[], ");
        query.push_bind(ids).push("::uuid[]) as key (source, thing) using (source, thing) where true");
        only(&mut query, question);
        Ok(query.build_query_as().persistent(false).fetch_all(&self.pool).await?)
    }
}

impl Question<'_> {
    /// Whether somebody wants only some of what there is.
    pub(crate) fn is_limited(&self) -> bool {
        !(self.kinds.is_empty()
            && self.from.is_none()
            && self.until.is_none()
            && self.with.is_empty()
            && self.without.is_empty()
            && self.without_sources.is_empty()
            && self.except.is_empty())
    }
}

/// Limits what is found to what somebody asked for.
fn only(query: &mut QueryBuilder<Postgres>, question: &Question<'_>) {
    let texts = |all: &[&str]| -> Vec<String> { all.iter().map(|&one| one.to_owned()).collect() };
    if !question.kinds.is_empty() {
        query.push(" and p.kind = any(").push_bind(texts(question.kinds)).push(")");
    }
    if let Some(from) = question.from {
        query.push(" and p.at >= ").push_bind(from.as_second());
    }
    if let Some(until) = question.until {
        query.push(" and p.at <= ").push_bind(until.as_second());
    }
    for any in question.with {
        query.push(" and p.concerns && ").push_bind(any.clone());
    }
    if !question.without.is_empty() {
        query.push(" and not p.labels && ").push_bind(texts(question.without));
    }
    if !question.without_sources.is_empty() {
        query.push(" and p.source <> all(").push_bind(texts(question.without_sources)).push(")");
    }
    if !question.except.is_empty() {
        let (sources, ids): (Vec<String>, Vec<Uuid>) =
            question.except.iter().map(|key| (key.source.to_string(), key.id)).unzip();
        query.push(" and (p.source, p.thing) not in (select * from unnest(").push_bind(sources).push("::text[], ");
        query.push_bind(ids).push("::uuid[]))");
    }
}

/// Any of these words the way a `tsquery` is written.
fn any_of<'a>(words: impl IntoIterator<Item = &'a Known>) -> String {
    // Between quotes, only these two mean something. No word has them, but nobody has to rely on that here.
    let quoted = |known: &Known| format!("'{}'", known.word.replace('\\', "\\\\").replace('\'', "''"));
    words.into_iter().map(quoted).collect::<Vec<_>>().join(" | ")
}

/// At least so many of these words, and about which part of so many pieces has them.
fn at_least(least: usize, words: &[Variants<'_>], pieces: u64) -> (String, f32) {
    let parts: Vec<f32> = words.iter().map(|word| word.part_of(pieces)).collect();
    let words: Vec<String> = words.iter().map(|word| format!("({})", any_of(word.all()))).collect();
    let (mut all, mut sum) = (Vec::new(), 0.0);
    for some in (0_u32..1 << words.len()).filter(|some| some.count_ones() as usize == least) {
        let these = || (0..words.len()).filter(|n| some >> n & 1 == 1);
        all.push(format!("({})", these().map(|n| words[n].as_str()).collect::<Vec<_>>().join(" & ")));
        sum += these().map(|n| parts[n]).product::<f32>();
    }
    (all.join(" | "), sum.min(1.0))
}

/// Puts together what PostgreSQL should look for, one part after another. Each part has a name for the next ones.
struct Finds<'a> {
    query: QueryBuilder<Postgres>,
    question: &'a Question<'a>,
    /// So many are on the whole shelf.
    pieces: u64,
    parts: usize,
}

impl<'a> Finds<'a> {
    fn new(question: &'a Question<'a>, pieces: u64) -> Self {
        Self { query: QueryBuilder::new("with "), question, pieces, parts: 0 }
    }

    fn begin(&mut self) -> String {
        let name = format!("part_{}", self.parts);
        if self.parts > 0 {
            self.query.push(", ");
        }
        self.query.push(&name).push(" as materialized (");
        self.parts += 1;
        name
    }

    /// The best of all pieces with any of these words.
    fn all_with(&mut self, words: &[Variants<'_>]) -> String {
        let name = self.begin();
        self.query.push("select id, sum(worth) as worth from (");
        let mut is_first = true;
        for (any, worth) in words.iter().flat_map(Variants::by_worth) {
            for column in ["words", "title_words"] {
                if !std::mem::take(&mut is_first) {
                    self.query.push(" union all ");
                }
                self.query.push("select p.id, p.at, ").push_bind(worth).push(" as worth from search.pieces p where p.");
                self.query.push(column).push(" @@ ").push_bind(any.clone()).push("::tsquery");
                only(&mut self.query, self.question);
            }
        }
        self.query.push(") each group by id order by sum(worth) desc, max(at) desc nulls last limit ");
        self.query.push_bind(CLOSER).push(")");
        name
    }

    /// The newest pieces with what is wanted in this column, about so many of which there should be. Nothing if the parts
    /// `before` have found enough already.
    fn newest(&mut self, column: &str, wanted: &str, expected: f32, most: i64, before: &[String]) -> Vec<String> {
        let pieces = self.pieces as f32;
        let mut names = Vec::new();
        // Where most have it, the newest are found sooner by going through them from the newest on.
        if expected.powi(2) > LOOKING * most as f32 * pieces {
            names.push(self.begin());
            self.query.push("select id from (select p.id, p.at, p.").push(column).push(" as has from search.pieces p");
            self.query.push(" where true");
            only(&mut self.query, self.question);
            let enough = PATIENCE * most as f32 * pieces / expected;
            self.query.push(" order by p.at desc nulls last limit ").push_bind(enough as i64);
            self.query.push(") p where has @@ ").push_bind(wanted.to_owned()).push("::tsquery");
            self.unless(before, most);
            self.query.push(" order by at desc nulls last limit ").push_bind(most).push(")");
        }
        // They can also be all from long ago. PostgreSQL would go through everything by itself if it knew about the order.
        let before = [before, &*names].concat();
        names.push(self.begin());
        self.query.push("select id from (select p.id, p.at from search.pieces p where p.").push(column).push(" @@ ");
        self.query.push_bind(wanted.to_owned()).push("::tsquery");
        only(&mut self.query, self.question);
        self.query.push(" offset 0) p where true");
        self.unless(&before, most);
        self.query.push(" order by at desc nulls last limit ").push_bind(most).push(")");
        names
    }

    fn unless(&mut self, before: &[String], enough: i64) {
        if before.is_empty() {
            return;
        }
        let counts: Vec<String> = before.iter().map(|name| format!("(select count(*) from {name})")).collect();
        self.query.push(" and ").push(counts.join(" + ")).push(" < ").push_bind(enough);
    }

    /// The best of what these parts have found. A piece counts so much for being in one of them, or as much as the part says
    /// itself. What is `to_compare` is looked for in all of them.
    fn best(
        mut self,
        found: &[(String, Option<f32>)],
        to_compare: &[Variants<'_>],
        most: i64,
    ) -> QueryBuilder<Postgres> {
        // About what `rank` will say, but without looking at every word of the text.
        self.query.push(" select ").push(CARD).push(" from (select id, sum(worth) as worth from (");
        for (n, (name, worth)) in found.iter().enumerate() {
            self.query.push(if n > 0 { " union all select id, " } else { "select id, " });
            match worth {
                Some(worth) => self.query.push_bind(*worth),
                None => self.query.push("worth"),
            };
            self.query.push(" as worth from ").push(name);
        }
        self.query.push(") each group by id) found join search.pieces p using (id) order by found.worth");
        for (any, worth) in to_compare.iter().flat_map(Variants::by_worth) {
            self.query.push(" + ").push_bind(worth).push(" * (case when p.words @@ ").push_bind(any.clone());
            self.query.push("::tsquery then 1 else 0 end + case when p.title_words @@ ").push_bind(any);
            self.query.push("::tsquery then 1 else 0 end)");
        }
        self.query.push(" desc, p.at desc nulls last limit ").push_bind(most);
        self.query
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(word: &str, pieces: u64) -> Known {
        Known { word: word.into(), pieces, titles: 0 }
    }

    #[test]
    fn some_of_the_words_are_enough() {
        let (a, b, bb, c) = (known("a", 50), known("b", 10), known("bb", 10), known("c", 100));
        let word = |same, near| Variants { same: vec![same], near, worth: 1.0 };
        let words = [word(&a, vec![]), word(&b, vec![&bb]), word(&c, vec![])];
        let (all, part) = at_least(3, &words, 100);
        assert_eq!((&*all, part), ("(('a') & ('b' | 'bb') & ('c'))", 0.1));
        let (two, part) = at_least(2, &words, 100);
        assert_eq!(two, "(('a') & ('b' | 'bb')) | (('a') & ('c')) | (('b' | 'bb') & ('c'))");
        assert!((part - 0.8).abs() < 0.001);
        assert_eq!(any_of([&known(r"it's a \", 1)]), r"'it''s a \\'");
    }

    #[test]
    fn all_pieces_with_a_rare_word_are_looked_at() {
        let same = vec![known("boil", MANY + 1), known("boiler", 1500)];
        let near = vec![known("boiling", 600), known("boilers", 500), known("gone", 0)];
        let meant = Meant { same, near, worth: 1.0, is_common: false };
        let (few, many) = meant.few_and_many();
        let words = |some: &Variants| some.all().map(|known| known.word.clone()).collect::<Vec<_>>();
        assert_eq!(words(&few), ["boiler", "boilers"]);
        assert_eq!(words(&many), ["boil", "boiling"]);
    }
}

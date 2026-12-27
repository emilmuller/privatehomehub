-- What the search needs to know about the things that the same people may see. All of it can be made again, so there are no
-- migrations: when something here changes, change FORMAT in shelf.rs, and every shelf begins anew.

create schema search;
create extension if not exists pg_trgm with schema search;
create extension if not exists fuzzystrmatch with schema search;

-- After a crash PostgreSQL empties what is unlogged. Then this has no row, and everything is read again.
create unlogged table search.this (
    pieces bigint not null
);

-- What stands here, and in which version.
create unlogged table search.things (
    source text not null,
    id uuid not null,
    version bigint not null,
    primary key (source, id)
);

-- The things are cut into pieces that are about one thing each.
create unlogged table search.pieces (
    id bigint generated always as identity primary key,
    source text not null,
    thing uuid not null,
    kind text not null,
    title text not null,
    within text not null,
    -- When it happens, in seconds.
    at bigint,
    labels text[] not null,
    -- The ids of what it has to do with, its own among them.
    concerns uuid[] not null,
    -- What the part is called, and where it is in the whole.
    part jsonb not null,
    content text not null,
    -- The number of the text that a model reads for it. Nothing if none should.
    text bigint,
    -- Both without the places where the words are. The second has those of the title as well.
    title_words tsvector not null,
    words tsvector not null
) with (autovacuum_vacuum_scale_factor = 0.05, toast_tuple_target = 128);
-- What is long lies somewhere else, so that hundreds of pieces with a word are found without reading all that is in them.
alter table search.pieces
    alter column words set storage external,
    alter column content set storage external,
    alter column title set storage main,
    alter column within set storage main,
    alter column labels set storage main,
    alter column concerns set storage main,
    alter column part set storage main,
    alter column title_words set storage main;
create index on search.pieces (source, thing);
create index on search.pieces (text);
create index on search.pieces (at desc nulls last);
create index on search.pieces (kind, at desc nulls last);
-- Without a list of what is still to be sorted in, because every question would have to go through all of that.
create index on search.pieces using gin (concerns) with (fastupdate = off);
create index on search.pieces using gin (title_words) with (fastupdate = off);
create index on search.pieces using gin (words) with (fastupdate = off);

-- Every word that is in a piece, in how many, and how many of those have it in the title. Words that are nearly the same are
-- found here, and not in the texts.
create unlogged table search.vocabulary (
    word text collate "C" primary key,
    pieces bigint not null,
    titles bigint not null
) with (fillfactor = 80);
create index on search.vocabulary using gin (word search.gin_trgm_ops) with (fastupdate = off);
create index on search.vocabulary (left(word, 1), length(word));

-- What a model says takes the longest to make again, so this is not lost in a crash.
create table search.models (
    number integer primary key,
    name text not null
);
create table search.meanings (
    model integer not null,
    text bigint not null,
    meaning bytea not null,
    primary key (model, text)
);
alter table search.meanings alter column meaning set storage external;

-- Only whether each number is above zero. All of these are looked at for every question, so there is nothing else in here.
create table search.signs (
    model integer not null,
    text bigint not null,
    signs bit varying not null
);
create unique index on search.signs (text, model);

-- Texts that the newest model has not read. The last one goes first.
create unlogged table search.waiting (
    place bigint generated always as identity primary key,
    text bigint not null unique
);

-- Words that a word of a question may stand for, with how many pieces and titles have them. More of them than fit, because whoever asks
-- has a closer look at each. `n` counts the words of the question from 1.
--
-- `parts` are the pieces of a word that can be words themselves, with the number of that word in `part_of`. Only the words
-- that `may_be_wrong` can be somebody's mistake.
create function search.near(asked text[], parts text[], part_of integer[], may_be_wrong integer[])
returns table (n integer, word text, pieces bigint, titles bigint)
language sql stable
set pg_trgm.similarity_threshold = 0.35
set pg_trgm.word_similarity_threshold = 0.5
as $$
    select a.n, near.word, near.pieces, near.titles
    from unnest(asked) with ordinality as each (word, place)
    cross join lateral (select each.place::integer as n, each.word) a
    cross join lateral (
        (
            select v.word, v.pieces, v.titles from search.vocabulary v
            where v.word like '%' || a.word || '%'
            order by length(v.word) limit 200
        )
        union
        (
            select v.word, v.pieces, v.titles from search.vocabulary v
            where length(a.word) >= 4 and (v.word operator(search.%) a.word or v.word operator(search.%>) a.word)
            order by search.similarity(v.word, a.word) desc limit 200
        )
        union
        (
            select v.word, v.pieces, v.titles from search.vocabulary v
            where a.n = any (may_be_wrong) and left(v.word, 1) = left(a.word, 1)
                and length(v.word) between length(a.word) - 1 and length(a.word) + 1
                -- Two letters that changed places count twice here.
                and search.levenshtein_less_equal(v.word, a.word, 2) <= 2
            order by v.pieces desc limit 200
        )
    ) near
    where length(a.word) >= 3
    union
    select part.n, v.word, v.pieces, v.titles
    from unnest(parts, part_of) as part (word, n)
    join search.vocabulary v on v.word = part.word
$$;

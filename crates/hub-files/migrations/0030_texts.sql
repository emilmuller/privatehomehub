-- The words in documents, scans and photos, so that people and the AI find what is written in them. They can be read
-- again at any time. Like names, they are only found by who may see the file.
create table texts (
    source  bytea primary key references blobs on delete cascade,
    -- The reader that did it. 0 while nobody has managed to.
    version integer not null default 0,
    tries   integer not null default 0,
    -- Some of it is left out, because it is too long.
    is_cut  boolean not null default false,
    -- Some of it is a picture, and nothing could look at pictures.
    unseen  boolean not null default false
);

-- Pages, in pieces that are short enough to look through.
create table text_parts (
    source bytea not null references texts on delete cascade,
    part   integer not null,
    page   integer not null,
    -- What the page is called, such as the name of a sheet.
    name   text,
    -- Read from a picture, so some of it may be wrong.
    seen   boolean not null,
    text   text not null,
    -- The same in simple small letters, and which three letters stand next to each other in it. So also a word within a
    -- word is found quickly: the Nordic languages and German write several as one.
    folded text not null,
    grams  integer[] not null,
    primary key (source, part)
);
create index on text_parts using gin (grams);

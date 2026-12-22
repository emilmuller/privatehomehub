-- The home database belongs to the AI. It may add tables and columns, move things around and link anything to
-- anything. The server only relies on what `Home::missing_parts` checks for.
--
-- Later migrations meet a database that has changed on its own, so they must always check before they change.

create table entities (
    id         uuid primary key default uuidv7(),
    kind       text not null,
    name       text not null default '',
    attributes jsonb not null default '{}' check (jsonb_typeof(attributes) = 'object'),
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now()
);
create index on entities (kind);

comment on table entities is
    'Everything the hub knows about has one row here: people, events, photos, posts, lists, and kinds nobody has thought of yet. Details that many entities of a kind share belong in a table of their own whose id refers to this one. Details that only a few have go into attributes.';
comment on column entities.kind is 'What it is, as a lower case word in the singular, such as person.';
comment on column entities.name is 'What people call it.';

create table links (
    id         uuid primary key default uuidv7(),
    from_id    uuid not null references entities on delete cascade,
    relation   text not null,
    to_id      uuid not null references entities on delete cascade,
    attributes jsonb not null default '{}' check (jsonb_typeof(attributes) = 'object'),
    created_at timestamptz not null default now(),
    unique (from_id, relation, to_id)
);
create index on links (to_id);

comment on table links is
    'Connects any entity to any other. Read it as a sentence: from relation to, such as Emma, child of, Emil, or Emma''s birthday, is about, Emma.';

create table people (
    id       uuid primary key references entities on delete cascade,
    birthday date
);

comment on table people is
    'People the family knows, with or without an account on this hub. The name is in entities. Add columns as they turn out to be useful.';

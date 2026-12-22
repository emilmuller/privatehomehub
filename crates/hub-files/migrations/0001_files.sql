-- What is stored, what it is called and who may see it. Only the server uses this database.
--
-- It is never rolled back. Household files also have a row in `entities` of the home database, so that everything can
-- link to them. Private files have not, because everyone's AI can read that database.

create table audiences (
    id          uuid primary key default uuidv7(),
    -- Null for the household.
    owner       uuid unique nulls not distinct,
    -- The key its files are sealed with, itself sealed with the key in the hub's secrets.
    wrapped_key bytea not null
);

create table blobs (
    -- Fingerprint of the sealed bytes.
    id       bytea primary key check (octet_length(id) = 32),
    audience uuid not null references audiences,
    -- Fingerprint of the original content. Duplicates are only found within an audience, because anything else would
    -- tell people what others keep.
    content  bytea not null check (octet_length(content) = 32),
    len      bigint not null,
    added_at timestamptz not null default now(),
    -- Not tidied away before this, although nothing refers to it yet. Moving a large folder to another audience takes
    -- a while, and its files are stored before the folder moves.
    keep_until timestamptz not null default now(),
    unique (audience, content)
);

create table items (
    id           uuid primary key default uuidv7(),
    audience     uuid not null references audiences,
    parent       uuid references items on delete cascade,
    kind         text not null check (kind in ('folder', 'photo', 'video', 'file')),
    name         text not null,
    mime         text not null default '',
    blob         bytea references blobs,
    width        integer,
    height       integer,
    taken_at     timestamptz not null default now(),
    latitude     double precision,
    longitude    double precision,
    uploaded_by  uuid not null,
    added_at     timestamptz not null default now(),
    trashed_at   timestamptz,
    check ((kind = 'folder') = (blob is null))
);
create index on items (audience, parent, name);
create index on items (audience, taken_at desc, id desc) where kind in ('photo', 'video') and trashed_at is null;
create index on items (parent);
create index on items (blob);
create index on items (trashed_at) where trashed_at is not null;

-- Smaller versions for viewing. They can be made again, so backups leave them out.
create table previews (
    source bytea not null references blobs on delete cascade,
    size   text not null check (size in ('small', 'large')),
    blob   bytea not null unique,
    primary key (source, size)
);

-- Pictures that still need previews. A row that stays after three tries is a format the hub cannot read.
create table preview_jobs (
    blob  bytea primary key references blobs on delete cascade,
    tries integer not null default 0
);

create table uploads (
    id          uuid primary key,
    -- What the storage calls it.
    name_there  text not null,
    user_id     uuid not null,
    request     jsonb not null,
    created_at  timestamptz not null default now()
);

create table albums (
    id         uuid primary key default uuidv7(),
    audience   uuid not null references audiences,
    name       text not null,
    created_by uuid not null,
    created_at timestamptz not null default now()
);

create table album_items (
    album    uuid not null references albums on delete cascade,
    item     uuid not null references items on delete cascade,
    added_at timestamptz not null default now(),
    primary key (album, item)
);
create index on album_items (item);

create table tags (
    id         uuid primary key default uuidv7(),
    item       uuid not null references items on delete cascade,
    -- An entity in the home database, or a person of another home if `home` is set.
    person     uuid not null,
    home       text,
    name       text not null,
    face_x     real,
    face_y     real,
    face_w     real,
    face_h     real,
    confirmed  boolean not null,
    -- Null if the AI did it.
    tagged_by  uuid,
    created_at timestamptz not null default now(),
    unique nulls not distinct (item, person, home)
);
create index on tags (person);

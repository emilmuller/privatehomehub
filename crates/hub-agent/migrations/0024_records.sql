-- What is too large for an entry and that people can open there, such as a picture of a web page or an output that was too long
-- for the AI.
create table kept (
    id              uuid primary key,
    conversation_id uuid not null references conversations on delete cascade,
    media_type      text not null,
    content         bytea not null,
    created_at      timestamptz not null default now()
);
create index on kept (conversation_id);
-- Pictures are compressed already.
alter table kept alter column content set storage external;

-- Since when a call runs, here or on somebody's computer. Empty while it waits for a person.
alter table calls add column began_at timestamptz;

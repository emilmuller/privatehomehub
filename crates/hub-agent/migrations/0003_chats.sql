-- For a chat between several people: what was said there, also when the AI had nothing to add. It gets to see what it
-- has not been told yet as soon as it speaks up.
create table heard (
    id              bigint generated always as identity primary key,
    -- Empty when the AI said it.
    who             text,
    text            text not null,
    said_at         timestamptz not null default now(),
    told            boolean not null default false
);

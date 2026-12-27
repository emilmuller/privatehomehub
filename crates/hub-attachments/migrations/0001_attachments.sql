-- What is attached to something. An event is for some people and a file for others, so this is in neither of their databases,
-- and nothing here says who may know it: whoever asks has to see both. That is why there are no names, except for pages on
-- the web, which only have one here.
create table attachments (
    -- What it is attached to: the part of the hub that keeps that, and its id there.
    to_source text not null,
    to_id uuid not null,
    -- What is attached: something that the hub keeps, or a page on the web.
    source text,
    thing uuid,
    address text,
    title text not null default '',
    -- The person, and whether the assistant did it for them.
    added_by uuid,
    by_assistant boolean not null default false,
    added_at timestamptz not null default clock_timestamp(),
    -- Since when one of the two is nowhere to be found. It may still come back out of the trash.
    missing_since timestamptz,
    -- A file can become a newer version of another one, which takes its place here. This is the id of the one that is gone,
    -- so that somebody can still undo it.
    instead_of uuid,
    check ((source is null) = (thing is null)),
    check ((thing is null) <> (address is null))
);
create unique index attachments_once on attachments (to_source, to_id, source, thing, address) nulls not distinct;
create index attachments_thing on attachments (thing);

-- What people and the assistant attached and removed, for Activity.
create table changes (
    deed uuid not null,
    at timestamptz not null default now(),
    -- Who did it, or whom the assistant did it for.
    done_by uuid,
    done_by_assistant boolean not null,
    -- Otherwise it was removed.
    was_added boolean not null,
    -- The attachment with all that is known of it, so that it is the same again when somebody undoes that it was removed.
    to_source text not null,
    to_id uuid not null,
    source text,
    thing uuid,
    address text,
    title text not null,
    added_by uuid,
    by_assistant boolean not null,
    added_at timestamptz not null,
    undone_at timestamptz,
    undone_by uuid,
    -- As above.
    instead_of uuid
);
create unique index changes_once on changes (deed, to_source, to_id, source, thing, address) nulls not distinct;
create index changes_at on changes (at);

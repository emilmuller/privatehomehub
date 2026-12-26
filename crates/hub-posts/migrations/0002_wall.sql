-- Notes on the wall at home, see `wall.rs`. A note is a post that no other home can ever see.
alter table posts
    add column is_note      boolean not null default false,
    -- When a post was added to the wall. Nothing for what was a note from the beginning.
    add column hung_at      timestamptz,
    add column color        text not null default '',
    -- When it is removed automatically.
    add column until        timestamptz,
    -- `person`, `assistant`, or `undecided` while the assistant reads it.
    add column chosen_by    text not null default 'person',
    add column why          text not null default '',
    add column removed_at   timestamptz,
    -- Nobody if its time was over.
    add column removed_by   uuid,
    add column removed_name text;
create index on posts (removed_at, until) where is_note;

-- What a person has written among their instructions, line by line, and the task that does it if it has to happen by itself.
create table standing (
    id         uuid primary key default uuidv7(),
    -- Whose wiki it is in, the page there, and what the line is called on it.
    audience   text not null,
    page       uuid not null,
    line       integer not null,
    text       text not null,
    -- How much of it a task has to do: `nothing`, `part` or `all`.
    needs      text not null,
    -- What the AI took care of at that time as it came in, going by the instructions, such as `mail`.
    handled    text[] not null default '{}',
    -- No reference, because it can be in the trash.
    task       uuid,
    -- The line is gone, or the task. Whoever restores one of them gets both back.
    gone_at    timestamptz
);
create index on standing (task);
-- What was set up together with a task, for another time.
alter table schedules add column part_of uuid references schedules on delete cascade;

-- What programs that run on the devices of this person want to find again, such as how far somebody is in a game.
create table programs_keep (
    -- The page, or the answer and who it was shown to.
    place       text not null,
    program     text not null,
    -- JSON, as the program wrote it.
    value       text not null,
    changed_at  timestamptz not null default now(),
    primary key (place, program)
);

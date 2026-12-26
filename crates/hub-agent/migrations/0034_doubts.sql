-- What the AI asked about before somebody shared something, and what they chose. It reads the last of these before it asks
-- again, so that it learns what is right for them.
create table doubts (
    id uuid primary key,
    asked_at timestamptz not null default now(),
    kind text not null,
    -- The beginning of what they wrote.
    text text not null,
    -- Who would have seen it, and what the AI proposed, in words.
    reach text not null,
    reason text not null,
    better text not null,
    -- Whether it was right the way it was. Null if they have not chosen, such as when they went back to it.
    was_right boolean
);

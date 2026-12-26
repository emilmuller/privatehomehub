-- What has happened in the hub that this person may know of. Stays until the AI has looked at it, and a few days longer.
create table happenings (
    id              bigint generated always as identity primary key,
    -- Such as message, event or mail.
    kind            text not null,
    -- What happened, in words.
    text            text not null,
    -- The chat it was said in.
    chat            uuid,
    private         boolean not null,
    at              timestamptz not null default now(),
    -- Whether somebody has checked if a conversation waits for it.
    compared        boolean not null default false
);
create index on happenings (id) where not compared;

-- Questions that the AI asks here for somebody else at home.
create table asked (
    conversation_id uuid primary key references conversations on delete cascade,
    -- Where the answer goes: the account, its conversation, and the schedule there that waits for it.
    account         uuid not null,
    asked_from      uuid not null,
    schedule        uuid not null,
    -- Who wants to know.
    name            text not null
);

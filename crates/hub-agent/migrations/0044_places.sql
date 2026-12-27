-- The other computers that a conversation uses as well, or a project for all of its conversations: one folder on each.
-- In a project that has several, this says on which one the conversation mainly works, if not on the first.
alter table conversations add column also_on jsonb not null default '[]', add column mainly_on uuid;
alter table projects add column also_on jsonb not null default '[]', alter column computer type jsonb;

-- What a conversation went on without, because the computer that should do it went away. It hears of it when that is back.
create table left_behind (
    call_id uuid primary key,
    conversation_id uuid not null references conversations on delete cascade,
    device_id uuid not null,
    title text not null
);

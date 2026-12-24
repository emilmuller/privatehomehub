-- How much the AI does that nobody has asked for, and where it asks first anyway.
alter table settings
    add autonomy text not null default 'suggests'
        check (autonomy in ('only_when_asked', 'suggests', 'helps_out', 'works_freely')),
    add asks_first text[] not null default '{}';
update settings set autonomy = 'only_when_asked' where initiative = 'never';
alter table settings drop initiative;

alter table ideas drop constraint ideas_outcome_check;
alter table ideas
    add check (outcome in ('nothing', 'wanted', 'not_wanted', 'no_answer', 'done', 'undone')),
    -- Who at home it matters to. Everyone if this is empty.
    add who uuid[] not null default '{}',
    -- Every change it made, in words.
    add did text[] not null default '{}',
    -- They are notified as soon as it is day. Otherwise they see it the next time they look.
    add is_due boolean not null default false;

-- How to undo what the AI did without being asked, in the order in which it did it.
create table backs (
    id              bigint generated always as identity primary key,
    conversation_id uuid not null references conversations on delete cascade,
    back            json not null,
    created_at      timestamptz not null default now()
);
create index on backs (conversation_id);

-- What the AI changes outside of the databases of the home can be undone everywhere, also in a conversation and from
-- another app. People see it among the other changes.
alter table backs
    -- Everything of one deed is one change, see hub_home::Doer.
    add deed uuid,
    -- What was changed, for people. Empty if it is in the history of the home already.
    add things json not null default '[]',
    add undone_at timestamptz,
    add undone_by uuid,
    -- Null if it was undone and cannot be done again.
    alter back drop not null,
    -- Something can still be undone when the conversation is gone, and another app has none.
    alter conversation_id drop not null,
    drop constraint backs_conversation_id_fkey,
    add foreign key (conversation_id) references conversations on delete set null;
create index on backs (deed);
create index on backs (created_at);

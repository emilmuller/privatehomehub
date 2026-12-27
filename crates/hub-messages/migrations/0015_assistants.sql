-- The assistants of other homes, as their hubs say. Nobody has to allow a child to be in a chat with one.
create table assistants (
    home bytea primary key,
    account uuid not null
);

-- What a child does not get before somebody has allowed the chat that it is from. Then it gets a new number, because its
-- devices have asked for what comes after this one.
alter table archive add column withheld boolean not null default false;
create index on archive (account) where withheld;

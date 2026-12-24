-- What the AI knows is in the wiki now, where every line says where it is known from, see hub-wiki. How it does something
-- stays here.
drop table memories;
delete from pages where kind <> 'skill';
alter table pages drop column kind;
alter table pages rename to skills;

-- The wiki itself knows when it was put in order.
alter table settings drop column tidied_at, drop column tidied_entry;
-- Everything up to this entry was looked at to see whether something in it is worth keeping.
alter table conversations add column tidied_entry uuid;

-- The conversations in which the AI puts a wiki in order.
create table tidying (
    conversation_id uuid primary key references conversations on delete cascade,
    -- Those that belong together. They come one after the other.
    turn            uuid not null,
    -- What it was given: memos, conversations with the last entry of each, and what else came in.
    memos           uuid[] not null,
    talks           uuid[] not null,
    entries         uuid[] not null,
    happenings      bigint[] not null,
    -- Empty until it is over.
    went_well       boolean
);
create index on tidying (turn);

alter table happenings
    -- What it was, for whoever wants to look at it. Empty when it is gone.
    add column thing uuid,
    -- Only this account can see it, and not the whole family.
    add column is_own boolean not null default false,
    -- Somebody has looked at it to see whether the wiki needs it.
    add column tidied boolean not null default false;

-- Who said it, and where, because that is evidence.
alter table heard
    add column message uuid,
    -- Their account at home. Empty for the AI and for somebody from another home.
    add column account uuid,
    -- What the hub knows about it, such as which message it answers. They did not say that.
    add column note text not null default '';

-- Mails as their senders designed them, ready to be shown.

alter table mails add column is_designed boolean not null default false;
-- What came before this was not looked at like that. Going by how it was sent is close.
update mails m set is_designed = true from threads t
    where t.id = m.thread and m.has_page and not m.is_mine and t.kind <> 'for_you';

-- How much the hub saw in a mail when it read it. It reads those again that are behind.
alter table mails add column reading smallint not null default 0;
create index on mails (mailbox, reading, at);

-- Whether the hub gets the pictures of what comes in, before anybody sees it.
alter table mailboxes add column loads_pictures boolean not null default true;

-- Nothing here is worth anything by itself. All of it can be made again from the mail, as long as the service has it.
create table pages (
    mail            uuid primary key references mails on delete cascade,
    html            text not null,
    -- The ids of its pictures, and where to get those that did not come with it.
    pictures        jsonb not null,
    trackers        text[] not null,
    -- Somebody wants to see its pictures, whatever counts for others.
    shows_pictures  boolean not null default false,
    -- The hub has not looked for its pictures yet.
    is_new          boolean not null,
    used_at         timestamptz not null default now()
);
create index on pages (mail) where is_new;

-- The same picture is often in many mails.
create table pictures (
    id              text primary key,
    -- Null if there is nothing to see.
    content         bytea,
    size            integer not null,
    used_at         timestamptz not null default now()
);
-- Nobody can make them any smaller.
alter table pictures alter column content set storage external;

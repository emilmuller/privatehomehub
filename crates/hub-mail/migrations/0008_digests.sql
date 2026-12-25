-- What the AI found out about conversations that somebody has to do something about, or that are long.

-- What to do, by when, and since when it is done.
alter table threads add column to_do text;
alter table threads add column due date;
alter table threads add column done_at timestamptz;
-- Whether a reply is all there is to do.
alter table threads add column is_reply boolean not null default false;
-- Whether the AI should read the whole conversation.
alter table threads add column wants_digest boolean not null default false;
update threads set wants_digest = true where (to_answer or to_remember) and not is_doubtful and at > now() - interval '7 days';
create index on threads (at) where wants_digest;
create index on threads (at) where to_do is not null;

create table digests (
    thread          uuid primary key references threads on delete cascade,
    points          jsonb not null default '[]',
    replies         jsonb not null default '[]',
    made_at         timestamptz not null default now()
);

-- What goes into the calendar once a mail is out, and for whom.
alter table drafts add column event jsonb;
alter table drafts add column event_for uuid;

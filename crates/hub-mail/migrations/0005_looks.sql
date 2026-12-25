-- What the files of mails look like. The pictures themselves are among the others, and can be made again.
create table looks (
    mail            uuid not null references mails on delete cascade,
    file            integer not null,
    pages           jsonb not null,
    primary key (mail, file)
);

-- Somebody will soon want to see the files of this one.
alter table mails add column wants_looks boolean not null default false;
create index on mails (id) where wants_looks;

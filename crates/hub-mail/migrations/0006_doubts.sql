-- Mail from people who pretend to be somebody else.

-- Whether the service of the mailbox could prove that a mail came from where it says. Null if it did not say.
alter table mails add column is_proven boolean;
-- Why somebody should look twice, and whether they said that it is fine.
alter table mails add column doubts jsonb not null default '[]';
alter table mails add column is_vouched boolean not null default false;
alter table threads add column is_doubtful boolean not null default false;

-- The addresses that somebody said are fine.
create table vouched (
    address         text primary key
);

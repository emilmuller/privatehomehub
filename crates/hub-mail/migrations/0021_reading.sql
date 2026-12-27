-- Mail that the assistant has marked as read.

alter table mails
    -- It was unread until the assistant marked it as read, and nobody has marked it as unread since.
    add column is_read_by_ai boolean not null default false,
    -- And somebody has opened it after that.
    add column is_looked_at boolean not null default false;
create index on mails (id) where is_read_by_ai;

-- There is such a mail in it that nobody has opened since.
alter table threads add column is_read_by_ai boolean not null default false;

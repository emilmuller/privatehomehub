-- A hub that was restored from a backup does not know the letters that came after it, but devices and other homes do.
-- So the number of a letter comes from the clock, and no number is given out twice. Each letter says which one came
-- before it, which shows whoever has read another one last that something is missing on one side.
alter table letters add column previous bigint not null default 0;
update letters set previous = number - 1;
alter table letters alter column previous drop default;
-- The number and the time it had before, if it was sent to a hub that has lost it since.
alter table letters add column first bigint, add column first_at timestamptz;

-- What letters have to be sealed for: the number of the newest change of the group instead of how many there were.
update chats set epoch = coalesce((select max(number) from letters where chat = chats.id and kind = 'change'), 0);
-- In a copy: the era of the hub that keeps the chat, as it said it last.
alter table chats add column era jsonb;

-- The last era of this hub in which something was written here.
create table eras (
    id    uuid primary key,
    since timestamptz not null default now()
);

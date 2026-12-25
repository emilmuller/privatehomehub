-- People whom somebody trusts with a copy of what is private to them, if nobody denies it in time.
create table emergency_contacts (
    -- Whose things they are.
    user_id uuid not null references users on delete cascade,
    contact uuid not null references users on delete cascade,
    days smallint not null check (days between 1 and 365),
    -- How many hours a request has waited, or nothing if there is none. It counts the hours in which the hub was on, and
    -- not the time that went by. So nobody gets access by switching it off, by setting its clock or with an old backup.
    waited_hours integer,
    primary key (user_id, contact),
    check (user_id <> contact)
);

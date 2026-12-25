-- What the other home can do with it: busy, read or edit.
alter table shares add column access text not null default 'read' check (access in ('busy', 'read', 'edit'));

-- What other homes share with this one. A copy of their lists, so that it is still known while they are away.
create table received (
    -- Also what it is called wherever this hub keeps something of it, such as a calendar.
    id     uuid primary key,
    home   uuid not null references homes on delete cascade,
    area   text not null,
    -- What it is there.
    item   text not null,
    name   text not null,
    icon   text,
    access text not null check (access in ('busy', 'read', 'edit')),
    -- Who shared it, as their home knows them.
    by     uuid,
    since  timestamptz not null,
    -- Somebody here does not want to see it.
    hidden boolean not null default false,
    unique (home, area, item)
);

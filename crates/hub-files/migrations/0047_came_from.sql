-- Where something was before other people could see it, or before fewer could: its folder, and its albums, which belong to
-- those who see them. If they choose the same people again, it goes back there.
alter table items add column came_from uuid;

create table left_albums (
    item     uuid not null references items on delete cascade,
    album    uuid not null references albums on delete cascade,
    added_at timestamptz not null,
    primary key (item, album)
);
create index on left_albums (album);

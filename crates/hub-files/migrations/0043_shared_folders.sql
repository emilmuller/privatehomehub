-- Homes share folders and single files with each other too, not only albums, and can let another one change them.

-- What the other home calls something never says whether it can be changed from here. The list of what homes share does.
alter table albums_elsewhere add column can_edit boolean not null default false;

-- A shared folder or file is a row of its own with the id of the share. What is in it is written down when somebody
-- looks, so that there is something to see while the other home is away.
alter table items_elsewhere add column parent uuid references items_elsewhere on delete cascade;
create index on items_elsewhere (parent, place);

-- Photos that people of other homes add to an album have to be somewhere. Each home gets a folder for them.
create table folders_from (
    home     uuid not null,
    audience uuid not null references audiences on delete cascade,
    folder   uuid not null references items on delete cascade,
    primary key (home, audience)
);

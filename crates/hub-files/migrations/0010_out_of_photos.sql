-- A folder whose photos are kept for other reasons than to look at them, such as letters. It counts for everything in it.
alter table items add column out_of_photos boolean not null default false check (kind = 'folder' or not out_of_photos);
create index on items (id) where out_of_photos;

-- Every folder that this concerns.
create view out_of_photos as
    with recursive tree as (
        select id from items where out_of_photos
        union select c.id from items c join tree on c.parent = tree.id where c.kind = 'folder'
    ) select id from tree;

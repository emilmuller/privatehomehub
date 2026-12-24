-- The AI may have made tables with these names, so every column is added on its own.
create table if not exists packing_lists (
    id uuid primary key references entities on delete cascade
);
alter table packing_lists add column if not exists event uuid;
alter table packing_lists add column if not exists starts date;
alter table packing_lists add column if not exists ends date;

create table if not exists packing_items (
    id uuid primary key default uuidv7()
);
alter table packing_items add column if not exists list uuid references packing_lists on delete cascade;
alter table packing_items add column if not exists name text not null default '';
alter table packing_items add column if not exists who uuid references people on delete set null;
alter table packing_items add column if not exists packed_at timestamptz;
alter table packing_items add column if not exists created_at timestamptz not null default now();
create index if not exists packing_items_list_idx on packing_items (list);

comment on table packing_lists is
    'What to take along on a trip, one list for each trip of any kind. The name is in entities, which has a row with the same id and the kind packing list. Delete that one to delete a list. The lists in home are for everybody, those in private only for one person, also when they are about the same trip.';
comment on column packing_lists.event is
    'The trip in the calendar, if it is there: an event of this database, or for a list in private also one of home. When and where the trip is comes from it.';
comment on column packing_lists.starts is 'The day they leave, for a trip that is not in the calendar.';
comment on column packing_lists.ends is 'The day they come back.';
comment on table packing_items is
    'The things on the packing lists, one row for each. What was on earlier lists shows what this family takes along.';
comment on column packing_items.name is 'As short as people write it, with the number if it matters, such as 5 T-shirts.';
comment on column packing_items.who is 'Whose thing it is. Null for what is for everybody.';
comment on column packing_items.packed_at is 'When it was packed. Null as long as it is not.';

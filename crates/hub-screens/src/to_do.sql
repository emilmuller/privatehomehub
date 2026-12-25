-- The AI may have made tables with these names, so every column is added on its own.
create table if not exists to_do_lists (
    id uuid primary key references entities on delete cascade
);
alter table to_do_lists add column if not exists kind text not null default 'tasks';
alter table to_do_lists add column if not exists event uuid;
alter table to_do_lists add column if not exists starts date;
alter table to_do_lists add column if not exists ends date;

create table if not exists to_dos (
    id uuid primary key default uuidv7()
);
alter table to_dos add column if not exists list uuid references to_do_lists on delete cascade;
alter table to_dos add column if not exists name text not null default '';
alter table to_dos add column if not exists who uuid references people on delete set null;
alter table to_dos add column if not exists due date;
alter table to_dos add column if not exists every interval check (every > interval '0');
alter table to_dos add column if not exists first_due date;
alter table to_dos add column if not exists repeat_of uuid references to_dos on delete set null;
alter table to_dos add column if not exists done_at timestamptz;
alter table to_dos add column if not exists created_at timestamptz not null default now();
create index if not exists to_dos_list_idx on to_dos (list);
create index if not exists to_dos_due_idx on to_dos (due);
create index if not exists to_dos_repeat_of_idx on to_dos (repeat_of);

comment on table to_do_lists is
    'Lists of what to do, buy or pack. They are all on the page To-do. The name is in entities, which has a row with the same id and the kind list. Delete that one to delete a list with everything on it. The lists in home are for everybody, those in private only for one person. Whatever is a name to tick off, such as gift ideas or books to read, is another list here and needs no screen of its own.';
comment on column to_do_lists.kind is 'tasks, shopping or packing. A packing list is for one trip of any kind.';
comment on column to_do_lists.event is
    'For a packing list: the trip in the calendar, if it is there. That is an event of this database, or for a list in private also one of home. When and where the trip is comes from it.';
comment on column to_do_lists.starts is 'The day they leave, for a trip that is not in the calendar.';
comment on column to_do_lists.ends is 'The day they come back.';
comment on table to_dos is
    'What is on the lists, one row for each thing. Everything with a day in due is in the calendar too. What was on earlier packing lists shows what this family takes along.';
comment on column to_dos.name is 'As short as people write it, with the number if it matters, such as 5 T-shirts.';
comment on column to_dos.who is 'Who does it, or whose thing it is. Null if that is open or it is for everybody.';
comment on column to_dos.due is 'The day it should be done by. For what repeats, the next one.';
comment on column to_dos.every is
    'How often it repeats, such as 7 days or 1 mon. Needs a day in due. Ticking it off moves due on and leaves a row that is done.';
comment on column to_dos.first_due is 'The day that the repeats are counted from. The page sets it.';
comment on column to_dos.repeat_of is 'For the done row of something that repeats: the one that goes on. The page sets it.';
comment on column to_dos.done_at is 'When it was done, bought or packed. Null as long as it is not.';

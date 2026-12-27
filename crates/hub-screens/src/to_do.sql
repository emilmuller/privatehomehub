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
alter table to_dos add column if not exists time time;
alter table to_dos add column if not exists notes text not null default '';
alter table to_dos add column if not exists people uuid[];
alter table to_dos add column if not exists repeat jsonb;
alter table to_dos add column if not exists first_due date;
alter table to_dos add column if not exists moved_from date;
alter table to_dos add column if not exists repeat_of uuid;
-- Deleting the one that goes on can be undone, and its history has to know it again then.
alter table to_dos drop constraint if exists to_dos_repeat_of_fkey;
alter table to_dos add column if not exists done_at timestamptz;
alter table to_dos add column if not exists done_by uuid references people on delete set null;
alter table to_dos add column if not exists created_at timestamptz not null default now();
alter table to_dos add column if not exists turns text not null default 'fair';
alter table to_dos add column if not exists turn_of uuid;
alter table to_dos add column if not exists away jsonb;
alter table to_dos add column if not exists by_hand boolean not null default false;
alter table to_dos add column if not exists when_away text;
create index if not exists to_dos_list_idx on to_dos (list);
create index if not exists to_dos_due_idx on to_dos (due);
create index if not exists to_dos_repeat_of_idx on to_dos (repeat_of);

-- The trips for which there already was a task to find someone, so that whoever deletes it does not get it again.
create table if not exists to_do_trips (trip text primary key);

-- They once repeated after an interval, and now like the events of the calendar.
do $$
begin
    if exists (select from information_schema.columns
        where table_schema = 'public' and table_name = 'to_dos' and column_name = 'every') then
        update to_dos t set repeat = jsonb_build_object('type', 'rule', 'rule', case
                when months > 0 and months % 12 = 0 then 'FREQ=YEARLY;INTERVAL=' || months / 12
                when months > 0 then 'FREQ=MONTHLY;INTERVAL=' || months
                when days % 7 = 0 then 'FREQ=WEEKLY;INTERVAL=' || days / 7
                else 'FREQ=DAILY;INTERVAL=' || days
            end)
        from (
            select id, (extract(year from every) * 12 + extract(month from every))::int as months,
                   greatest(extract(day from every), 1)::int as days
            from to_dos where every is not null
        ) known where known.id = t.id;
        alter table to_dos drop column every;
    end if;
end
$$;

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
comment on column to_dos.notes is 'What else matters for it, such as the account and the reference of a bill. Often empty.';
comment on column to_dos.who is
    'Who does it, or whose thing it is. If several people take turns, the one whose turn it is. Null if that is open or it is for everybody.';
comment on column to_dos.people is
    'Only if it is for more than one person. If it repeats, they take turns in this order unless turns is together, and the page moves who on to the next one. Otherwise they do it together, and who is null.';
comment on column to_dos.turns is
    'How the people share what repeats. fair: whoever did it the longest ago is next, so it evens out after someone has stepped in. fixed: always in the same order, such as exactly every other week, whoever has stepped in. together: all of them each time, and who is null.';
comment on column to_dos.turn_of is 'Whose turn it really is, while someone else does it this time. The page sets it.';
comment on column to_dos.time is
    'When on that day, such as 09:00, for something that has to be done then. Whoever does it is reminded at that time. Null if any time will do, which is so for most.';
comment on column to_dos.when_away is
    'What becomes of it while those who do it are away. waits: due again when they are back, such as cleaning. before: due before they leave, such as emptying the bins. someone: the same, and on a long trip there is a task to find somebody for it, such as watering plants. anywhere: nothing changes, such as paying a bill or taking medicine. Null as long as nobody chose, and then the page decides by its name. What does not repeat stays on its day if its name says nothing. Set it when the name does not tell.';
comment on column to_dos.away is
    'Why due or who are not as planned at the moment: someone is away or ill, see absences. The page sets it, and puts everything back by itself. To have one task as planned, set due and who yourself. To have all of them as planned during a trip, set counts in absences to false.';
comment on column to_dos.by_hand is 'Whether somebody chose the day or the person themselves for this time, so that a trip does not change it. The page sets it.';
comment on table to_do_trips is 'The trips for which the page already added a task to find someone. The page needs it.';
comment on column to_dos.due is 'The day it should be done by. For what repeats, the next one.';
comment on column to_dos.repeat is
    'How it repeats, like events.repeat, such as {"type": "rule", "rule": "FREQ=WEEKLY;BYDAY=SA"} for what has its days, such as the bins. With "after_done": true it is due again some time after it was done, such as {"type": "rule", "rule": "FREQ=WEEKLY;INTERVAL=2", "after_done": true} for cleaning or watering. Needs a day in due. Ticking it off on the page moves due on and leaves a row that is done. If one with its days is missed, due moves to the newest of them, so it is never there twice.';
comment on column to_dos.first_due is 'The day that the repeats are counted from. The page sets it.';
comment on column to_dos.moved_from is 'The day it was due by its repeat, if it was moved only this time. The page sets it.';
comment on column to_dos.repeat_of is 'For the done row of something that repeats: the one that goes on. The page sets it.';
comment on column to_dos.done_at is 'When it was done, bought or packed. Null as long as it is not.';
comment on column to_dos.done_by is 'Who did it. The rows that are done are the history of what repeats.';

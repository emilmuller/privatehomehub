-- Calendar programs of other makers decide what the events they add are called.
alter table events add column if not exists file text;
create index if not exists events_file on events (calendar_id, file) where file is not null;

comment on column events.file is
    'What a calendar program that added this calls it in its address. Null for everything else, which goes by its id.';

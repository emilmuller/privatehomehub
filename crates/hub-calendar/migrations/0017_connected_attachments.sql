-- The next look at a connected calendar attaches what the events that are already here have in their files.
alter table connected_events add column if not exists attached boolean not null default false;

comment on column connected_events.attached is
    'Whether the events have what is attached to them in the file. False for those from before the hub read that.';

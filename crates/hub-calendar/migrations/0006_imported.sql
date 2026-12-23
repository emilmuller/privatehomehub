-- What the files said that people imported, so that a newer file can be told apart from what was changed here.
create table if not exists imported_events (
    calendar_id uuid not null references calendars on delete cascade,
    uid         text not null,
    mark        text not null,
    primary key (calendar_id, uid)
);
create index if not exists imported_events_uid on imported_events (uid);

comment on table imported_events is
    'Which events of calendar files were imported, and a fingerprint of what the file said. An event that is listed here but not in events was deleted or moved on purpose, so importing the file again does not bring it back.';

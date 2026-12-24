-- The AI may have made a table with this name, so the column is added on its own.
create table if not exists dock (
    only_one boolean primary key default true check (only_one)
);
alter table dock add column if not exists places text[] not null default '{}';

comment on table dock is
    'What this person pinned to their Home, in one row. Without the row they have not chosen, and the app shows its own choice.';
comment on column dock.places is
    'In their order: messages, calendar, photos, files, posts, assistant, mail, map, weather, house, workshop, people, settings, or screen: and the id of a screen.';

-- Where tasks came from. The tasks themselves are in to_dos, which belongs to the page To-do and can look different by now.
--
-- Nothing refers to the task on purpose. When a list is shown to others, its tasks move to their database and this stays,
-- because they may not see the email it came from. And when somebody removes a task, the hub has to know that it was there.
create table to_do_sources (
    id       uuid primary key,
    kind     text not null,
    source   text not null,
    title    text not null default '',
    name     text,
    due      date,
    is_wrong boolean not null default false,
    found_at timestamptz not null default now()
);
create index to_do_sources_source on to_do_sources (kind, source);

comment on table to_do_sources is
    'Where a task came from, if there is something to open: an email, a chat, a letter, a file. The page To-do shows it at the task. When you add a task because of one of these, add its row here too.';
comment on column to_do_sources.id is 'The same as in to_dos. That row is gone if somebody removed the task.';
comment on column to_do_sources.kind is
    'mail for a conversation by email, conversation for a chat between people, chat for one with you, paper for a letter, file, event or person.';
comment on column to_do_sources.source is 'The id of that.';
comment on column to_do_sources.title is 'What people know it by, as short as possible: who sent the email, or the name of the file.';
comment on column to_do_sources.name is
    'What the hub had called the task when it found it by itself. It only changes a task that still says the same. Leave it empty for what you add.';
comment on column to_do_sources.due is 'The same for the day it is due.';
comment on column to_do_sources.is_wrong is 'Someone said that this was nothing to do. The hub shows these to the model that looks for tasks, so that it learns from them.';

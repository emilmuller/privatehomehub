-- The AI may have made a table with this name, so every column is added on its own.
create table if not exists chores (
    id uuid primary key references entities on delete cascade
);
alter table chores add column if not exists who uuid references people on delete set null;
alter table chores add column if not exists due date;
alter table chores add column if not exists done_at timestamptz;

comment on table chores is
    'What has to be done at home. The name is in entities, which has a row with the same id and the kind chore. Delete that one to delete a chore.';
comment on column chores.who is 'Who does it, if that is settled.';
comment on column chores.due is 'The day it should be done by.';

-- How to reach people and businesses. The AI may have made a table with this name, so every column is added on its own.
create table if not exists contacts (
    id uuid primary key references entities on delete cascade
);
alter table contacts add column if not exists about text not null default '';
alter table contacts add column if not exists birthday date;
alter table contacts add column if not exists phones jsonb not null default '[]';
alter table contacts add column if not exists emails jsonb not null default '[]';
alter table contacts add column if not exists addresses jsonb not null default '[]';
alter table contacts add column if not exists links jsonb not null default '[]';

comment on table contacts is
    'How to reach people and businesses outside the home, such as a doctor, a school, a friend or a plumber. They are on the page People under Contacts. The name is in entities, which has a row with the same id and the kind contact. Delete that one to delete a contact. Whoever lives here is in people, and has a row here too, with the id of the person, for their phone number and the like. The contacts in home are for everybody, those in private only for one person.';
comment on column contacts.about is
    'What the family has to do with them, such as Leo''s dentist, and what else is good to know, such as when they are open.';
comment on column contacts.birthday is 'It is in the calendar with the other birthdays. For whoever lives here it is in people instead.';
comment on column contacts.phones is
    'A list such as [{"label": "Work", "value": "+47 22 33 44 55"}], with the best one first. The label can be empty. emails, addresses and links look the same.';
comment on column contacts.addresses is 'Each on one line, the way people write it there.';

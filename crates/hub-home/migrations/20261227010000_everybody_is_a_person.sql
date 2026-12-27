-- Whoever people know is a person, wherever they live, and what differs is only whether they belong to this home. Whatever
-- is no person but can be reached, such as a dentist or a school, is an organization. The AI may have made a table or a
-- column with one of these names, so every column is added on its own.
alter table people add column if not exists at_home boolean not null default false;
alter table people add column if not exists stands_in boolean not null default false;
alter table people add column if not exists about text not null default '';
alter table people add column if not exists phones jsonb not null default '[]';
alter table people add column if not exists emails jsonb not null default '[]';
alter table people add column if not exists addresses jsonb not null default '[]';
alter table people add column if not exists links jsonb not null default '[]';
-- Until now, nobody else was in here.
update people set at_home = true;

create table if not exists organizations (
    id uuid primary key references entities on delete cascade
);
alter table organizations add column if not exists stands_in boolean not null default false;
alter table organizations add column if not exists about text not null default '';
alter table organizations add column if not exists hours text not null default '';
alter table organizations add column if not exists phones jsonb not null default '[]';
alter table organizations add column if not exists emails jsonb not null default '[]';
alter table organizations add column if not exists addresses jsonb not null default '[]';
alter table organizations add column if not exists links jsonb not null default '[]';

comment on table people is
    'Everybody people know: those at home, and everyone else, such as a friend, a colleague or a teacher. The name is in entities, which has a row with the same id and the kind person. Whoever is at home (at_home) is in the database home. Everybody else is in the database of those who can see them: in private until whoever added them shares them. Do not copy one into another database: use contacts.change in use_people, which moves them. For someone''s next birthday or phone number, look here in all databases that you can read. Any other detail about them, such as a shoe size, is a field that save_field adds, so do not add columns here.';
comment on column people.at_home is
    'Whether they belong to this home, with or without an account. Everyone at home sees them. For a list of the family, use where at_home. people.at_home in use_people changes it.';
comment on column people.stands_in is
    'Whether only the name is here, because something in this database is about them. Everything else about them is in the database home, or that of a group. Leave these rows out of lists with where not stands_in.';
comment on column people.birthday is 'It is in the calendar with the other birthdays.';
comment on column people.about is
    'Who they are to the family, such as Leo''s teacher.';
comment on column people.phones is
    'A list such as [{"label": "Mobile", "value": "+47 900 00 000"}], with the best one first. The label can be empty. emails, addresses and links look the same.';
comment on column people.addresses is 'Each on one line, the way people write it there.';

comment on table organizations is
    'Whatever is no person but can be reached: a doctor''s office, a school, a club, a plumber, a shop, an insurance company or an authority. The name is in entities, which has a row with the same id and the kind organization. They are in the database of those who can see them, like people. contacts.add in use_people adds one, and save_field any other detail about it, such as a customer number.';
comment on column organizations.stands_in is
    'Whether only the name is here, because something in this database is about it. Everything else is in the database home, or that of a group.';
comment on column organizations.about is 'What the family has to do with it, such as Leo''s dentist.';
comment on column organizations.hours is
    'When it is open, on lines such as Mon–Fri 08:00–16:00, the way people write it there.';
comment on column organizations.phones is
    'A list such as [{"label": "Emergencies", "value": "+47 22 33 44 55"}], with the best one first. The label can be empty. emails, addresses and links look the same.';
comment on column organizations.addresses is 'Each on one line, the way people write it there.';

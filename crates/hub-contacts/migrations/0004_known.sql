-- What people are to somebody, and the addresses that only this person knows them by.
create table if not exists known_people (
    id uuid primary key
);
alter table known_people add column if not exists relation text not null default '';
alter table known_people add column if not exists emails jsonb not null default '[]';

comment on table known_people is
    'What people and contacts are to the person whose private database this is, such as their mother. The id is that of a person or a contact, here or in the database home. In home nobody is known to anybody in particular, so this table stays empty there. Nobody else may learn what stands here.';
comment on column known_people.relation is 'As a word for them, such as mother, dentist or neighbor.';
comment on column known_people.emails is
    'Email addresses that this person said are theirs and that are not with the contact itself. A list such as in contacts.';

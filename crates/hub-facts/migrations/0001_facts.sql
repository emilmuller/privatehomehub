-- What is good to know about each person. The AI may have made a table with this name, so every column is added on its own.
create table if not exists facts (
    id uuid primary key references entities on delete cascade
);
alter table facts add column if not exists about uuid references entities on delete cascade;
alter table facts add column if not exists value text not null default '';
alter table facts add column if not exists category text not null default '';
create index if not exists facts_about on facts (about);

comment on table facts is
    'What is good to know about a person and is looked up again later: a personal number, a blood type, an allergy, a shoe size, an insurance. One row for each. It is on the page of that person in the app. What it is called, such as Personal number, is the name in entities, which has a row with the same id and the kind fact. Delete that one to delete a fact. Those in home are for everyone there, those in private or in the database of a group only for whoever has that one. The action facts.save writes them.';
comment on column facts.about is 'The person it is about.';
comment on column facts.value is 'What it is, the way people write it, such as 010120-1234 or Peanuts, has a pen in the blue bag.';
comment on column facts.category is 'What it belongs to, such as Health, School or Sizes. Can be empty.';

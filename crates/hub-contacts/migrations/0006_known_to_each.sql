-- Everybody says for themselves what the same person is to them.
alter table known_people add column if not exists seen_by uuid not null default hub.writes();
alter table known_people drop constraint known_people_pkey, add primary key (seen_by, id);

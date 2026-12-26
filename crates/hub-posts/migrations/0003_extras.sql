-- What is in a post of another home that this version does not know, with words for people.
alter table posts_elsewhere add column extras jsonb not null default '[]';

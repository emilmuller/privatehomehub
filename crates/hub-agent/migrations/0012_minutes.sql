-- What people say in a chat is looked at once to see whether something in it is worth keeping.
alter table heard add column looked_over boolean not null default false;

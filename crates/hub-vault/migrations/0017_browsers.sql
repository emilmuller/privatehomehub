-- What somebody is signed in with. A browser may be on a computer that is not theirs, so it does not stay signed in.
alter table devices add column kind text not null default 'app' check (kind in ('app', 'helper', 'browser'));
update devices set kind = 'helper' where is_helper;
alter table devices drop column is_helper;

-- Whether people of the home may sign in with a browser that nobody here knows.
alter table hub add column browsers boolean not null default false;

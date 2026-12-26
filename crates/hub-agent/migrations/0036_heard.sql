-- What somebody at home has written that an idea is about, such as a note on the wall. It is shown there, too.
alter table ideas add about jsonb;
create index on ideas ((about->>'id')) where about is not null;

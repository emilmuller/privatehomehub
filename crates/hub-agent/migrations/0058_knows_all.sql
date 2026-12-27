-- A helper can begin with everything that the conversation knows until this entry.
alter table conversations add knows_until uuid;

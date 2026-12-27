-- The conversation in which the assistant wrote this. Empty for what a person or the hub wrote.
alter table inbox add written_by uuid;
-- To find out whom a conversation wrote to.
create index entries_written_by on entries ((body->>'written_by')) where kind = 'notice';

-- Since when a call waits for a person, and for how many milliseconds it did before.
alter table calls add waits_since timestamptz;
alter table calls add waited bigint not null default 0;

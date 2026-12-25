-- In a chat between homes there can be AIs of other homes. What they say is no word of a person: it allows nothing, and
-- nothing is kept because of it.
alter table heard add column by_ai boolean not null default false;

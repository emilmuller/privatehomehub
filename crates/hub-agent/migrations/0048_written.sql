-- The AI of the household also hears what people write for everyone at home. This is the post that it is about, also for the
-- post itself. Empty for what is said in a chat.
alter table heard add column place uuid;
create unique index heard_message on heard (message) where place is not null;
create index heard_place on heard (place) where place is not null;

-- Some notifications only say that there is something new in a conversation.
alter table notifications add column repeats boolean not null default false;

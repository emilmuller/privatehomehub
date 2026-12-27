-- What the assistant changed after the message that this one replaces is undone.
alter table inbox add undo boolean not null default false;

-- A person has written an earlier message again, so this is no longer a part of the conversation. Nothing is learned from it.
alter table entries add replaced boolean not null default false;

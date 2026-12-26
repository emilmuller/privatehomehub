-- Where the AI learned it, so that people can look at what led to it.
alter table skills add column learned_in uuid references conversations on delete set null;

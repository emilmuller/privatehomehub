-- Pictures and changes to files that came with a result.
alter table calls add extras json;

-- Something the AI should know when it goes on, but no reason to begin.
alter table inbox add quiet boolean not null default false;

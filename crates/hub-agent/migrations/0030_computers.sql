-- What the person's computers have said about themselves. Each is one of their devices, which the vault knows.
create table computers (
    device_id uuid primary key,
    about jsonb not null
);

-- Where a conversation works that has no folder from its project, and the device that somebody last wrote on.
alter table conversations add column workspace jsonb, add column written_on uuid;

-- What the person's computers have said about themselves. Each is one of their devices, which the vault knows.
create table computers (
    device_id uuid primary key,
    about jsonb not null
);

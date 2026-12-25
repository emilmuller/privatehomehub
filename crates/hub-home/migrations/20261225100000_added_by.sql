-- Filled in from who uses the connection, so that nothing has to think of it. See `changes.rs`.
alter table entities add column if not exists added_by uuid default
    nullif(nullif(split_part(coalesce(current_setting('hub.doer', true), ''), ' ', 2), 'nobody'), '')::uuid;

comment on column entities.added_by is
    'The person who added it, or for whom the AI did. Filled in automatically. Only they can hide it from others who see it.';

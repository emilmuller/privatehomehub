-- Since when a device doesn't answer, so that somebody can hear of it after a while.
alter table house_devices add column silent_since timestamptz;

update house_devices set silent_since = now() where not reachable;

comment on column house_devices.silent_since is 'When it stopped answering. Null while it answers.';

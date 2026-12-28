-- Several people can know where the same task came from, each from something of their own.
alter table to_do_sources add column if not exists seen_by uuid not null default hub.writes();
alter table to_do_sources drop constraint to_do_sources_pkey, add primary key (seen_by, id);

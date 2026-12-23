-- When a schedule last woke up the AI. Looking without finding a change does not count.
alter table schedules add column woke_at timestamptz;

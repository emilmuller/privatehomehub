-- Since when the task that made a rule is gone. Whoever restores the task gets the rule back with it.
alter table rules add column lost_at timestamptz;

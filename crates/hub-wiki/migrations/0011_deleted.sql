-- Since when a memo is deleted. For some time, somebody can restore it, and until then what rests on it is hidden.
alter table sources add column deleted_at timestamptz;
alter table kept add column deleted_at timestamptz;

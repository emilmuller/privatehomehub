-- A draft that somebody deleted stays for a day, so that they can take that back.
alter table drafts add column gone_at timestamptz;

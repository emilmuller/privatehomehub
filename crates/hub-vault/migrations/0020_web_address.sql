-- The address that leads to the hub from the internet. `web_from` is where it comes from, `web_known` is the last one
-- that there was, and `web_before` the one before that, until `web_changed_at`.
alter table hub
    add column web_from       jsonb,
    add column web_known      text,
    add column web_before     text,
    add column web_changed_at timestamptz;

-- How much the AI does by itself where that is another level than in everything else, by topic, such as `files` or
-- `mail/<id of a mailbox>`.
alter table settings add levels jsonb not null default '{}';
update settings set levels = (select coalesce(jsonb_object_agg(area, 'suggests'), '{}') from unnest(asks_first) area);
-- What was handled automatically before is where the AI works freely.
update settings set levels = levels
    || (select coalesce(jsonb_object_agg(source #>> '{}', 'works_freely'), '{}') from schedules where source is not null and enabled);
alter table settings drop asks_first;

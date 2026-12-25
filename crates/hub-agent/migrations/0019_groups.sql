alter table conversations add column groups uuid[] not null default '{}';
alter table schedules add column groups uuid[] not null default '{}';
alter table happenings add column groups uuid[] not null default '{}';
comment on column conversations.groups is
    'If it is private only because of what belongs to these groups at home, so that these may hear of it. Empty if something in it is only for the person.';

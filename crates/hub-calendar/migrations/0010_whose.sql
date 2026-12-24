alter table calendars add column if not exists people uuid[] not null default '{}';

comment on column calendars.people is
    'Whose time the events in it take when an event does not name anybody, such as Alice for a calendar called Alice''s work. The hub needs it to see who is free. Empty when it is about nobody in particular. In a private database it is the owner.';

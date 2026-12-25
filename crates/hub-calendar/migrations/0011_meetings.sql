alter table events add column if not exists meeting uuid;

comment on column events.meeting is
    'The chat in which people have a video meeting about this event. Null for none. Only the app can start such a chat, so copy it together with the event and do not make one up.';

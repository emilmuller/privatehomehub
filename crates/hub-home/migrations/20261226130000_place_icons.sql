alter table places add column if not exists icon text;
comment on column places.icon is
    'One emoji for the map and for lists. Null for the one that fits the name best, which the app finds by itself.';

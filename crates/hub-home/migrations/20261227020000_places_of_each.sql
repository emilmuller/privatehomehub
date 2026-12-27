-- The same place can be next to the hours in several calendars.
alter table place_uses add column if not exists seen_by uuid not null default hub.writes();
alter table place_uses drop constraint place_uses_pkey, add primary key (seen_by, place);

comment on table place_uses is
    'Where somebody wants to see a saved place besides the map. The place can be one that others see too, such as one that everyone at home shares. The hub reads it.';
comment on column place_uses.place is 'places.id. The place can be in another database.';

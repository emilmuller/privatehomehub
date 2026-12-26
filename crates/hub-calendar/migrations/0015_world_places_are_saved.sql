-- The world clock has no list of its own any more: it shows saved places, see place_uses.
insert into entities (id, kind, name) select id, 'place', name from world_places on conflict do nothing;
insert into places (id, address, latitude, longitude, country)
    select id, address, latitude, longitude, country from world_places on conflict do nothing;
insert into place_uses (place, clock, time_zone) select id, true, time_zone from world_places on conflict do nothing;
drop table world_places;

-- The town, region and country a photo was taken in, such as "Edinburgh, Scotland, United Kingdom". Empty in the middle of
-- the sea, and null until the hub has looked.
alter table items add column location text;
create index on items (id) where location is null and latitude is not null;
create index on items (audience, location) where location <> '';

create function forget_location() returns trigger language plpgsql as $$
begin
    new.location := null;
    return new;
end $$;
create trigger forget_location before update of latitude, longitude on items for each row
    when ((old.latitude, old.longitude) is distinct from (new.latitude, new.longitude))
    execute function forget_location();

-- Whoever likes the scene of their theme more than photos has that on Home.
alter table home_photos add column theme boolean not null default false,
    add check (not theme or (album is null and item is null));

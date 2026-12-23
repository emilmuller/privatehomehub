-- What people look like in the apps. Here and not with the family's data, because everybody chooses their own picture:
-- the AI cannot change it, and going back to a restore point does not bring back an old one.
create table pictures (
    person_id uuid primary key,
    -- A square JPEG made by the hub.
    image     bytea not null,
    -- Apps keep pictures, and only ask for one again when this is different.
    version   text not null generated always as (encode(sha256(image), 'hex')) stored
);

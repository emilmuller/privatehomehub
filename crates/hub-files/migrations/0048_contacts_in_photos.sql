-- Contacts in photos. Each contact is for the people who can see it, who may be fewer than those who can see the photo. So
-- there is no name here, and nothing that reads `tags` finds them by accident: see `contacts.rs`.
create table contact_tags (
    id         uuid primary key default uuidv7(),
    item       uuid not null references items on delete cascade,
    -- An entity in the database of those who can see it.
    contact    uuid not null,
    face_x     real,
    face_y     real,
    face_w     real,
    face_h     real,
    tagged_by  uuid not null,
    created_at timestamptz not null default now(),
    unique (item, contact)
);
create index on contact_tags (contact);

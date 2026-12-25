-- Some of the people at home, who can see things that the others do not know of. This is not in the home database, so the AI
-- cannot put anybody in, and going back to a restore point does not either.
create table circles (
    id uuid primary key,
    -- Null if somebody only chose these people for something.
    name text,
    created_at timestamptz not null default now()
);

create table circle_people (
    circle_id uuid not null references circles on delete cascade,
    -- From the home database. Not the account, because children can be in a circle before they have one.
    person_id uuid not null,
    primary key (circle_id, person_id)
);

create index on circle_people (person_id);

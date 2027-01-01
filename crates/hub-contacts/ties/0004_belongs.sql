-- Who belongs to which organization: a teacher to the school, and Leo as well. One of them can be known to everyone at home
-- and the other only to one person, so this is not in the database of either. Whoever asks has to see both.
create table belongs (
    -- Somebody at home, or anybody else.
    person uuid not null,
    organization uuid not null,
    -- What they do there, such as teacher.
    role text not null default '',
    -- The person who said so.
    added_by uuid not null,
    created_at timestamptz not null default clock_timestamp(),
    primary key (organization, person)
);
create index belongs_of_person on belongs (person);

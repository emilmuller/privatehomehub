-- Which contacts belong to something that is not in the same database, such as an event that everyone at home sees and
-- that a contact comes to whom only one person knows. Nothing here says who may know it: whoever asks has to see both.
-- That is why this is not in the database of the home or of a person, and why there are no names.
create table ties (
    contact uuid not null,
    -- Such as an event.
    thing uuid not null,
    -- The person.
    added_by uuid not null,
    created_at timestamptz not null default clock_timestamp(),
    primary key (thing, contact)
);
create index ties_of_contact on ties (contact);

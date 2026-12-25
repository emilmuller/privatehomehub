-- What this person has of a project that nobody else has. The project itself is in the database of the home or in their
-- private one, which the AI may change as it likes. It must not be able to choose where it works on somebody's computer and
-- how freely, so that is here.
create table projects (
    id         uuid primary key,
    computer   json,
    archived   boolean not null default false,
    -- For a private project: its name and its text, as they were when nothing private can have got into them. If they are
    -- different by now, a conversation that gets them is private.
    open_words text not null default ''
);

-- Not a reference, because most projects of the family have no row above.
alter table conversations add column project_id uuid;
create index on conversations (project_id);
-- The folder belongs to the project now.
alter table conversations drop column computer;

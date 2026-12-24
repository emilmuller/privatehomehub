-- What people work on for longer. The AI may have been here first, so nothing is assumed to be missing.

create table if not exists projects (
    id uuid primary key references entities on delete cascade
);
alter table projects add column if not exists icon text not null default '';
alter table projects add column if not exists about text not null default '';
alter table projects add column if not exists made_by uuid;

comment on table projects is
    'What people work on for longer, such as a trip, a move or a website. Conversations with the AI can belong to one, and so can anything else, see project_things. The name is in entities, where the kind is project.';
comment on column projects.icon is 'One of the icons of the hub.';
comment on column projects.about is
    'What the AI has to know in every conversation of the project: what it is about, what is decided, and how people want things done.';
comment on column projects.made_by is 'The person who made it. Nobody else can delete it or take it back from the others.';

-- Without references, because a private database can say that something belongs to a project of the family, and because
-- a file moves to another database when somebody shares it.
create table if not exists project_things (
    project  uuid not null,
    thing    uuid not null,
    added_at timestamptz not null default now(),
    primary key (project, thing)
);

comment on table project_things is
    'What belongs to a project. Both are ids of entities, and a thing can be anything: a file, a photo, an event, a person, a list.';

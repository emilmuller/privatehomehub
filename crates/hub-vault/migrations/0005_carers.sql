-- Who looks after people that have no account, such as small children. Here and not with the family's data, because it
-- says who may decide for somebody, and the AI cannot change that. Once people have an account they decide themselves.
create table carers (
    person_id uuid not null,
    user_id   uuid not null references users on delete cascade,
    primary key (person_id, user_id)
);
create index on carers (user_id);

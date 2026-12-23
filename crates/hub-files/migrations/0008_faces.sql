-- Recognising people in photos. It only ever looks for those who said yes, and keeps nothing about anybody else.

-- Who said yes. An entity in the home database.
create table recognised (
    person uuid primary key,
    -- The user who said it: themselves, or the owner for somebody without an account.
    said_by uuid not null,
    at      timestamptz not null default now()
);

-- What the face of such a person looks like, one for each photo in which somebody said so. Gone with the photo, the tag
-- or the yes. Empty if there was no face to be found.
create table known_faces (
    tag    uuid primary key references tags on delete cascade,
    person uuid not null references recognised on delete cascade,
    model  text not null,
    vector bytea not null
);
create index on known_faces (person);

-- Whoever is not in a photo after all. It is not guessed again.
create table not_them (
    item   uuid not null references items on delete cascade,
    person uuid not null,
    primary key (item, person)
);

-- Photos are looked at again in every round. A new one begins when there is more to recognise than before.
-- This table has a single row.
create table face_rounds (round bigint not null);
insert into face_rounds values (1);
create table looked_for_faces (
    source bytea primary key references blobs on delete cascade,
    round  bigint not null
);

create function note_known_face() returns trigger language plpgsql as $$
begin
    -- The first photos of somebody teach the most.
    if length(new.vector) > 0
        and (select count(*) from known_faces where person = new.person and length(vector) > 0) in (1, 3, 10, 30)
    then
        update face_rounds set round = round + 1;
    end if;
    return null;
end
$$;
create trigger note_known_face after insert on known_faces for each row execute function note_known_face();

create function forget_face() returns trigger language plpgsql as $$
begin
    delete from tags where person = old.person and home is null and not confirmed;
    return null;
end
$$;
create trigger forget_face after delete on recognised for each row execute function forget_face();

create function tell_recognised() returns trigger language plpgsql as $$
begin
    perform pg_notify('files', 'tags');
    return null;
end
$$;
create trigger tell after insert or delete on recognised for each statement execute function tell_recognised();

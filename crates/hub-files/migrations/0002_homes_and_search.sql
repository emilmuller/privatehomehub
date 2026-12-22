-- Files and albums also have a row in `entities` of a home database, so that people and the AI can link anything to
-- them: household ones in the shared database, private ones in the private database of their owner.
--
-- A home database can go back to an earlier version, be reshaped by the AI or be closed for a moment. This table says
-- what should be in there, so the hub can bring it up to date at any time. Triggers write it, so nothing is forgotten.
create table home_rows (
    id       uuid not null,
    audience uuid not null references audiences,
    kind     text not null,
    name     text not null,
    -- False for something that is gone or has moved to another audience. Kept, because a restore point can bring the
    -- row in the home database back.
    present  boolean not null,
    version  bigint not null default 1,
    -- The version the home database has.
    settled  bigint not null default 0,
    primary key (id, audience)
);
create index on home_rows (audience) where settled < version;

-- Which copy of the home database was brought up to date. Going back to a restore point replaces it with another one.
alter table audiences add column home_copy bigint;

create function note_home_row() returns trigger language plpgsql as $$
declare
    kind text;
begin
    if tg_op = 'DELETE' or (tg_op = 'UPDATE' and old.audience <> new.audience) then
        update home_rows set present = false, version = version + 1 where id = old.id and audience = old.audience;
    end if;
    if tg_op = 'DELETE' then
        return null;
    end if;
    kind := case tg_table_name when 'albums' then 'album' else to_jsonb(new) ->> 'kind' end;
    insert into home_rows (id, audience, kind, name, present) values (new.id, new.audience, kind, new.name, true)
    on conflict (id, audience) do update
        set kind = excluded.kind, name = excluded.name, present = true, version = home_rows.version + 1
        where (home_rows.kind, home_rows.name, home_rows.present) is distinct from (excluded.kind, excluded.name, true);
    return null;
end $$;
create trigger note_home_row after insert or delete or update of name, audience on items
    for each row execute function note_home_row();
create trigger note_home_row after insert or delete or update of name, audience on albums
    for each row execute function note_home_row();

insert into home_rows (id, audience, kind, name, present) select id, audience, kind, name, true from items;
insert into home_rows (id, audience, kind, name, present) select id, audience, 'album', name, true from albums;

-- What pictures show, as numbers that can be compared with those of a text. See the crate `hub-vision`.
create table meanings (
    source bytea not null references blobs on delete cascade,
    -- Only vectors of the same model can be compared.
    model  text not null,
    -- Empty if the model could make nothing of it.
    vector bytea not null,
    primary key (source, model)
);

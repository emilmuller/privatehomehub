-- What a picture is like, measured on its large preview.
create table looks (
    source bytea primary key references blobs on delete cascade,
    -- The strongest edges, from 0 for a blur to 1.
    sharp  real not null,
    -- How much goes on in the upper left, where Home writes, and how light it is there.
    unrest real not null,
    light  real not null
);

-- What the model makes of a few texts, so that it does not have to be loaded to tell a photo from a receipt.
create table notions (
    model  text not null,
    words  text not null,
    vector bytea not null,
    primary key (model, words)
);

-- What somebody wants to see on Home. Nothing here means a mix that changes every day. When the album or the photo is
-- gone, so is the wish.
create table home_photos (
    user_id uuid primary key,
    album   uuid references albums on delete cascade,
    item    uuid references items on delete cascade,
    changes text not null,
    check (album is null or item is null)
);
create table never_on_home (
    user_id uuid not null,
    item    uuid not null references items on delete cascade,
    primary key (user_id, item)
);

create function tell_user() returns trigger language plpgsql as $$
begin
    perform pg_notify('files', tg_argv[0] || ' ' || case when tg_op = 'DELETE' then old.user_id else new.user_id end);
    return null;
end
$$;
create trigger tell after insert or update or delete on home_photos for each row execute function tell_user('home_photos');
create trigger tell after insert or delete on never_on_home for each row execute function tell_user('home_photos');

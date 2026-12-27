-- What somebody sees behind Home, when they sign in, and on their desktop: a photo, a scene that the apps draw, or with
-- neither the photo of the day. Without a row they never chose.
create table backgrounds (
    user_id   uuid primary key,
    scene     text,
    item      uuid references items on delete cascade,
    chosen_at timestamptz not null default now(),
    check (scene is null or item is null)
);

create function tell_background() returns trigger language plpgsql as $$
declare who uuid := case when tg_op = 'DELETE' then old.user_id else new.user_id end;
begin
    perform pg_notify('files', 'background ' || who);
    return null;
end
$$;
create trigger tell after insert or update or delete on backgrounds for each row execute function tell_background();

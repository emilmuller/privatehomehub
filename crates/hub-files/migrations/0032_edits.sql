-- Photos that somebody turned or cropped. The photo as it was taken becomes a part of the edited one.
alter table items add column edit jsonb;
alter table items add column edited_from boolean not null default false check (kind = 'part' or not edited_from);

-- When a program saves something else in its place, it is no longer an edit of what was there.
create function forget_edit() returns trigger language plpgsql as $$
begin
    new.edit := null;
    return new;
end $$;
create trigger forget_edit before update of blob on items for each row
    when (old.blob is distinct from new.blob and old.audience = new.audience
          and old.edit is not null and old.edit is not distinct from new.edit)
    execute function forget_edit();

create function forget_what_was_edited() returns trigger language plpgsql as $$
begin
    delete from items where parent = new.id and edited_from;
    return null;
end $$;
create trigger forget_what_was_edited after update on items for each row
    when (old.edit is not null and new.edit is null) execute function forget_what_was_edited();
